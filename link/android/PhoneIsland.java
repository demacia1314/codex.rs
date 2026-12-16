package icu.demacia1314.codex;

import android.animation.Animator;
import android.animation.AnimatorListenerAdapter;
import android.animation.ValueAnimator;
import android.content.Context;
import android.content.res.ColorStateList;
import android.graphics.*;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.RippleDrawable;
import android.os.*;
import android.text.TextUtils;
import android.util.DisplayMetrics;
import android.view.*;
import android.view.animation.DecelerateInterpolator;
import android.view.animation.Interpolator;
import android.widget.*;
import java.util.List;
import java.util.Locale;

/**
 * Punch-hole-aware Dynamic Island overlay for Phone Use.
 * Anchors directly onto the display cutout (center, side, or floating fallback),
 * renders a split-wing live pill with zero text behind the camera lens, and
 * morphs with spring physics into an interactive Live Activity card on tap.
 */
final class PhoneIsland {
    interface Callbacks {
        String tr(String cn, String en);
        Typeface font();
        void openApp();
        void stopTask();
    }

    enum Tone { ACTIVE, WAIT, DONE, ERROR }
    private enum Mode { HIDDEN, COMPACT, EXPANDED, PULSE }
    private enum Anchor { CENTER_CUTOUT, LEFT_CUTOUT, RIGHT_CUTOUT, FLOATING }

    private static final int OLED_BG = 0xfc050608;
    private static final int MINT = 0xff35ed96;
    private static final int VIOLET = 0xffbeacff;
    private static final int AMBER = 0xffffc857;
    private static final int ROSE = 0xffff6b84;
    private static final int INK = 0xfff0f4f8;
    private static final int SUB = 0xff94a3b8;
    private static final int SLATE = 0xff161c26;
    private static final int BORDER = 0xff263142;

    private final Context context;
    private final WindowManager wm;
    private final Callbacks callbacks;
    private final Handler handler = new Handler(Looper.getMainLooper());

    private WindowManager.LayoutParams lp;
    private IslandView root;
    private LinearLayout cardContent;
    private TextView cardTitle, cardSubtitle, cardTimer, btnReturn, btnStop, btnCollapse;
    private ProgressRail progressRail;

    private boolean attached;
    private boolean enabled = true;
    private Mode mode = Mode.HIDDEN;
    private Tone tone = Tone.ACTIVE;
    private boolean live;
    private boolean minimized;
    private long startedAt;
    private int stepCount;
    private String appLabel = "";
    private String actionShort = "";
    private String actionDetail = "";
    private String pulseText = "";

    // Display and cutout geometry in physical screen coordinates.
    private int screenW = 1080, screenH = 2400;
    private final Rect cutout = new Rect();
    private Anchor anchor = Anchor.FLOATING;
    private final Rect compactRect = new Rect();
    private final Rect expandedRect = new Rect();
    private int compactBridgeStart, compactBridgeEnd;
    private int cutoutClearance;

    // Spring animation state (0f = compact pill, 1f = expanded card).
    private float morph = 0f;
    private float appear = 0f;
    private ValueAnimator morphAnim;
    private ValueAnimator appearAnim;

    private final Runnable autoCollapse = () -> {
        if (mode == Mode.EXPANDED) collapse();
    };
    private final Runnable hidePulse = () -> {
        if (mode == Mode.PULSE) animateOut();
    };
    private final Runnable clockTick = new Runnable() {
        @Override public void run() {
            if (!attached || mode == Mode.HIDDEN) return;
            refreshTexts();
            if (root != null) root.invalidate();
            if (live || mode == Mode.EXPANDED) handler.postDelayed(this, 1000);
        }
    };

    private static final Interpolator SPRING_OUT = t -> {
        if (t <= 0f) return 0f;
        if (t >= 1f) return 1f;
        return (float) (1.0 - Math.exp(-6.2 * t) * Math.cos(8.5 * t));
    };

    PhoneIsland(Context context, WindowManager wm, Callbacks callbacks) {
        this.context = context;
        this.wm = wm;
        this.callbacks = callbacks;
    }

    private int dp(int v) {
        return Math.max(1, Math.round(context.getResources().getDisplayMetrics().density * v));
    }

    private float dpf(float v) {
        return context.getResources().getDisplayMetrics().density * v;
    }

    private static int clamp(int lo, int v, int hi) {
        return Math.max(lo, Math.min(v, hi));
    }

    private int accentColor() {
        switch (tone) {
            case WAIT: return AMBER;
            case ERROR: return ROSE;
            case DONE:
            case ACTIVE:
            default: return MINT;
        }
    }

    boolean attach() {
        if (attached) return true;
        buildView();
        measureGeometry(null);
        lp = new WindowManager.LayoutParams(
            Math.max(1, compactRect.width()),
            Math.max(1, compactRect.height()),
            WindowManager.LayoutParams.TYPE_ACCESSIBILITY_OVERLAY,
            WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE
                | WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL
                | WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN
                | WindowManager.LayoutParams.FLAG_LAYOUT_NO_LIMITS
                | WindowManager.LayoutParams.FLAG_WATCH_OUTSIDE_TOUCH,
            PixelFormat.TRANSLUCENT);
        lp.gravity = Gravity.TOP | Gravity.LEFT;
        lp.x = compactRect.left;
        lp.y = compactRect.top;
        lp.setTitle("Codex Dynamic Island");
        if (Build.VERSION.SDK_INT >= 30) {
            lp.layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS;
            lp.setFitInsetsTypes(0);
        } else if (Build.VERSION.SDK_INT >= 28) {
            lp.layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES;
        }
        try {
            root.setVisibility(View.GONE);
            wm.addView(root, lp);
            attached = true;
            return true;
        } catch (RuntimeException unavailable) {
            root = null;
            lp = null;
            attached = false;
            return false;
        }
    }

    void detach() {
        cancelAnims();
        handler.removeCallbacks(autoCollapse);
        handler.removeCallbacks(hidePulse);
        handler.removeCallbacks(clockTick);
        if (root != null) {
            try {
                if (root.isAttachedToWindow()) wm.removeViewImmediate(root);
            } catch (RuntimeException ignored) {}
        }
        root = null;
        lp = null;
        attached = false;
        mode = Mode.HIDDEN;
        live = false;
        minimized = false;
        morph = 0f;
        appear = 0f;
    }

    void setEnabled(boolean on) {
        enabled = on;
        if (!on) {
            hideImmediate();
        } else if (live) {
            if (!attached) attach();
            showCompact();
        }
    }

    void preview() {
        if (!enabled) return;
        if (!attached && !attach()) return;
        if (live) return;
        showPulse(callbacks.tr("灵动岛就绪", "Island ready"), Tone.DONE, 1800);
    }

    void onConfigChanged() {
        if (!attached || root == null) return;
        measureGeometry(root.getRootWindowInsets());
        applyCardLayout();
        if (mode == Mode.EXPANDED) {
            setWindowRect(expandedRect);
        } else if (mode == Mode.COMPACT || mode == Mode.PULSE) {
            setWindowRect(compactRect);
        }
        root.invalidate();
    }

    void setLive(boolean active, String app, String shortLabel, String detail, Tone nextTone, boolean countStep) {
        if (active) {
            if (!live) {
                startedAt = SystemClock.elapsedRealtime();
                stepCount = 0;
                minimized = false;
            }
            if (countStep) stepCount++;
            live = true;
            if (app != null && !app.isEmpty()) appLabel = app;
            actionShort = shortLabel == null ? "" : shortLabel;
            actionDetail = detail == null ? "" : detail;
            tone = nextTone;
            if (!enabled) return;
            if (!attached && !attach()) return;
            handler.removeCallbacks(hidePulse);
            refreshTexts();
            if (mode == Mode.HIDDEN || mode == Mode.PULSE) {
                showCompact();
            } else {
                if (mode == Mode.COMPACT) setWindowRect(compactRect);
                root.invalidate();
            }
            handler.removeCallbacks(clockTick);
            handler.postDelayed(clockTick, 1000);
        } else {
            boolean wasLive = live;
            live = false;
            minimized = false;
            appLabel = "";
            actionShort = "";
            actionDetail = "";
            handler.removeCallbacks(clockTick);
            if (!wasLive || !enabled || !attached) {
                hideImmediate();
                return;
            }
            if (nextTone == Tone.ERROR) {
                showPulse(detail != null && !detail.isEmpty() ? detail : callbacks.tr("已停止", "Stopped"), Tone.ERROR, 2200);
            } else {
                showPulse(detail != null && !detail.isEmpty() ? detail : callbacks.tr("已完成", "Done"), Tone.DONE, 2000);
            }
        }
    }

    void flashNotice(String text, Tone nextTone) {
        if (!enabled) return;
        if (!attached && !attach()) return;
        if (live) {
            tone = nextTone;
            actionShort = text;
            actionDetail = text;
            refreshTexts();
            if (root != null) root.invalidate();
            return;
        }
        showPulse(text, nextTone, 2200);
    }

    void refreshTheme() {
        if (!attached || root == null) return;
        Typeface tf = callbacks.font();
        if (tf != null) {
            cardTitle.setTypeface(tf, Typeface.BOLD);
            cardSubtitle.setTypeface(tf);
            btnReturn.setTypeface(tf, Typeface.BOLD);
            btnStop.setTypeface(tf, Typeface.BOLD);
            btnCollapse.setTypeface(tf);
        }
        refreshTexts();
        root.invalidate();
    }

    private void showCompact() {
        if (!attached || root == null) return;
        measureGeometry(root.getRootWindowInsets());
        applyCardLayout();
        cancelAnims();
        handler.removeCallbacks(autoCollapse);
        boolean wasHidden = mode == Mode.HIDDEN;
        mode = Mode.COMPACT;
        morph = 0f;
        cardContent.setVisibility(View.GONE);
        cardContent.setAlpha(0f);
        setWindowRect(compactRect);
        root.setVisibility(View.VISIBLE);
        if (wasHidden && ValueAnimator.areAnimatorsEnabled()) {
            appear = 0f;
            appearAnim = ValueAnimator.ofFloat(0f, 1f);
            appearAnim.setDuration(260);
            appearAnim.setInterpolator(SPRING_OUT);
            appearAnim.addUpdateListener(a -> {
                appear = (float) a.getAnimatedValue();
                if (root != null) root.invalidate();
            });
            appearAnim.start();
        } else {
            appear = 1f;
            root.invalidate();
        }
    }

    private void showPulse(String text, Tone nextTone, long durationMs) {
        if (!attached || root == null) return;
        measureGeometry(root.getRootWindowInsets());
        pulseText = text;
        tone = nextTone;
        cancelAnims();
        handler.removeCallbacks(autoCollapse);
        handler.removeCallbacks(hidePulse);
        boolean wasHidden = mode == Mode.HIDDEN;
        mode = Mode.PULSE;
        morph = 0f;
        cardContent.setVisibility(View.GONE);
        cardContent.setAlpha(0f);
        setWindowRect(compactRect);
        root.setVisibility(View.VISIBLE);
        if (wasHidden && ValueAnimator.areAnimatorsEnabled()) {
            appear = 0f;
            appearAnim = ValueAnimator.ofFloat(0f, 1f);
            appearAnim.setDuration(240);
            appearAnim.setInterpolator(SPRING_OUT);
            appearAnim.addUpdateListener(a -> {
                appear = (float) a.getAnimatedValue();
                if (root != null) root.invalidate();
            });
            appearAnim.start();
        } else {
            appear = 1f;
            root.invalidate();
        }
        handler.postDelayed(hidePulse, durationMs);
    }

    private void expand() {
        if (!attached || root == null || mode == Mode.EXPANDED || !live) return;
        minimized = false;
        measureGeometry(root.getRootWindowInsets());
        applyCardLayout();
        refreshTexts();
        cancelAnims();
        handler.removeCallbacks(autoCollapse);
        mode = Mode.EXPANDED;
        appear = 1f;
        setWindowRect(expandedRect);
        root.setVisibility(View.VISIBLE);
        cardContent.setVisibility(View.VISIBLE);
        if (ValueAnimator.areAnimatorsEnabled()) {
            float start = morph;
            morphAnim = ValueAnimator.ofFloat(start, 1f);
            morphAnim.setDuration(320);
            morphAnim.setInterpolator(SPRING_OUT);
            morphAnim.addUpdateListener(a -> {
                morph = (float) a.getAnimatedValue();
                float contentAlpha = Math.max(0f, Math.min(1f, (morph - 0.35f) / 0.55f));
                cardContent.setAlpha(contentAlpha);
                if (root != null) root.invalidate();
            });
            morphAnim.start();
        } else {
            morph = 1f;
            cardContent.setAlpha(1f);
            root.invalidate();
        }
        handler.postDelayed(autoCollapse, 8000);
    }

    private void collapse() {
        if (!attached || root == null || mode != Mode.EXPANDED) return;
        handler.removeCallbacks(autoCollapse);
        if (!live) {
            animateOut();
            return;
        }
        cancelAnims();
        mode = Mode.COMPACT;
        if (ValueAnimator.areAnimatorsEnabled()) {
            float start = morph;
            morphAnim = ValueAnimator.ofFloat(start, 0f);
            morphAnim.setDuration(250);
            morphAnim.setInterpolator(new DecelerateInterpolator(1.8f));
            morphAnim.addUpdateListener(a -> {
                morph = (float) a.getAnimatedValue();
                float contentAlpha = Math.max(0f, Math.min(1f, (morph - 0.3f) / 0.5f));
                cardContent.setAlpha(contentAlpha);
                if (root != null) root.invalidate();
            });
            morphAnim.addListener(new AnimatorListenerAdapter() {
                @Override public void onAnimationEnd(Animator animation) {
                    if (mode == Mode.COMPACT && attached && root != null) {
                        morph = 0f;
                        cardContent.setVisibility(View.GONE);
                        cardContent.setAlpha(0f);
                        setWindowRect(compactRect);
                        root.invalidate();
                    }
                }
            });
            morphAnim.start();
        } else {
            morph = 0f;
            cardContent.setVisibility(View.GONE);
            cardContent.setAlpha(0f);
            setWindowRect(compactRect);
            root.invalidate();
        }
    }

    private void animateOut() {
        if (!attached || root == null || mode == Mode.HIDDEN) return;
        cancelAnims();
        handler.removeCallbacks(autoCollapse);
        handler.removeCallbacks(hidePulse);
        if (ValueAnimator.areAnimatorsEnabled()) {
            appearAnim = ValueAnimator.ofFloat(appear, 0f);
            appearAnim.setDuration(200);
            appearAnim.setInterpolator(new DecelerateInterpolator(1.6f));
            appearAnim.addUpdateListener(a -> {
                appear = (float) a.getAnimatedValue();
                if (root != null) root.invalidate();
            });
            appearAnim.addListener(new AnimatorListenerAdapter() {
                @Override public void onAnimationEnd(Animator animation) {
                    if (!live) hideImmediate();
                }
            });
            appearAnim.start();
        } else {
            hideImmediate();
        }
    }

    private void hideImmediate() {
        cancelAnims();
        handler.removeCallbacks(autoCollapse);
        handler.removeCallbacks(hidePulse);
        handler.removeCallbacks(clockTick);
        mode = Mode.HIDDEN;
        morph = 0f;
        appear = 0f;
        if (cardContent != null) {
            cardContent.setVisibility(View.GONE);
            cardContent.setAlpha(0f);
        }
        if (root != null) root.setVisibility(View.GONE);
    }

    private void cancelAnims() {
        if (morphAnim != null) {
            morphAnim.cancel();
            morphAnim = null;
        }
        if (appearAnim != null) {
            appearAnim.cancel();
            appearAnim = null;
        }
    }

    private void setWindowRect(Rect r) {
        if (!attached || root == null || lp == null) return;
        int w = Math.max(1, r.width());
        int h = Math.max(1, r.height());
        if (lp.x == r.left && lp.y == r.top && lp.width == w && lp.height == h) return;
        lp.x = r.left;
        lp.y = r.top;
        lp.width = w;
        lp.height = h;
        try {
            if (root.isAttachedToWindow()) wm.updateViewLayout(root, lp);
        } catch (RuntimeException ignored) {}
    }

    private void measureGeometry(WindowInsets viewInsets) {
        DisplayMetrics dm = context.getResources().getDisplayMetrics();
        screenW = Math.max(1, dm.widthPixels);
        screenH = Math.max(1, dm.heightPixels);
        int statusTop = dp(28);
        DisplayCutout dc = null;
        if (Build.VERSION.SDK_INT >= 30) {
            try {
                WindowMetrics metrics = wm.getCurrentWindowMetrics();
                Rect b = metrics.getBounds();
                screenW = Math.max(1, b.width());
                screenH = Math.max(1, b.height());
                WindowInsets wi = metrics.getWindowInsets();
                statusTop = Math.max(statusTop, wi.getInsetsIgnoringVisibility(WindowInsets.Type.statusBars()).top);
                dc = wi.getDisplayCutout();
            } catch (RuntimeException ignored) {}
        } else if (Build.VERSION.SDK_INT >= 28 && viewInsets != null) {
            dc = viewInsets.getDisplayCutout();
        }

        cutout.setEmpty();
        if (Build.VERSION.SDK_INT >= 28 && dc != null) {
            List<Rect> rects = dc.getBoundingRects();
            Rect best = null;
            int topLimit = Math.max(statusTop + dp(16), screenH / 7);
            for (Rect r : rects) {
                if (r == null || r.width() <= 0 || r.height() <= 0) continue;
                if (r.top <= topLimit && r.bottom <= topLimit + dp(24) && r.width() < screenW * 0.62f) {
                    if (best == null || r.width() * r.height() > best.width() * best.height()) best = r;
                }
            }
            if (best != null) cutout.set(best);
        }

        boolean hasCutout = !cutout.isEmpty();
        boolean landscape = screenW > screenH;
        int pillH = hasCutout ? clamp(dp(34), cutout.height() + dp(8), dp(42)) : dp(34);
        int pillY = hasCutout
            ? clamp(dp(3), cutout.centerY() - pillH / 2, Math.max(dp(4), statusTop))
            : dp(landscape ? 4 : 6);

        if (hasCutout) {
            int centerDist = Math.abs(cutout.centerX() - screenW / 2);
            if (centerDist <= dp(44)) {
                anchor = Anchor.CENTER_CUTOUT;
                int bridgeW = cutout.width() + dp(14);
                int maxWing = Math.max(dp(44), (screenW - bridgeW - dp(84)) / 2);
                int wingW = Math.min(minimized ? dp(24) : dp(68), maxWing);
                int pillW = wingW * 2 + bridgeW;
                int left = clamp(dp(8), cutout.centerX() - pillW / 2, screenW - pillW - dp(8));
                compactRect.set(left, pillY, left + pillW, pillY + pillH);
                compactBridgeStart = Math.max(0, cutout.left - dp(7) - left);
                compactBridgeEnd = Math.min(pillW, cutout.right + dp(7) - left);
            } else if (cutout.centerX() < screenW / 2) {
                anchor = Anchor.LEFT_CUTOUT;
                int bridgeW = cutout.width() + dp(10);
                int contentW = minimized ? dp(40) : dp(136);
                int left = Math.max(dp(4), cutout.left - dp(4));
                int pillW = Math.min(screenW - left - dp(12), bridgeW + contentW);
                compactRect.set(left, pillY, left + pillW, pillY + pillH);
                compactBridgeStart = 0;
                compactBridgeEnd = Math.min(pillW, cutout.right + dp(6) - left);
            } else {
                anchor = Anchor.RIGHT_CUTOUT;
                int bridgeW = cutout.width() + dp(10);
                int contentW = minimized ? dp(40) : dp(136);
                int right = Math.min(screenW - dp(4), cutout.right + dp(4));
                int pillW = Math.min(right - dp(12), bridgeW + contentW);
                int left = right - pillW;
                compactRect.set(left, pillY, right, pillY + pillH);
                compactBridgeStart = Math.max(0, cutout.left - dp(6) - left);
                compactBridgeEnd = pillW;
            }
        } else {
            anchor = Anchor.FLOATING;
            int pillW = Math.min(screenW - dp(32), minimized ? dp(96) : dp(196));
            int left = (screenW - pillW) / 2;
            compactRect.set(left, pillY, left + pillW, pillY + pillH);
            compactBridgeStart = 0;
            compactBridgeEnd = 0;
        }

        int expW = Math.min(screenW - dp(24), dp(352));
        int expX = (screenW - expW) / 2;
        int expY = hasCutout ? Math.max(dp(4), Math.min(cutout.top - dp(4), dp(10))) : dp(landscape ? 6 : 10);
        cutoutClearance = hasCutout ? Math.max(dp(12), (cutout.bottom - expY) + dp(8)) : dp(12);
        int expH = cutoutClearance + dp(116);
        expandedRect.set(expX, expY, expX + expW, expY + expH);
    }

    private void buildView() {
        root = new IslandView(context);
        root.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS);
        root.setFilterTouchesWhenObscured(true);
        root.setOnApplyWindowInsetsListener((v, insets) -> {
            if (Build.VERSION.SDK_INT < 30 && Build.VERSION.SDK_INT >= 28 && cutout.isEmpty()) {
                measureGeometry(insets);
                applyCardLayout();
                if (mode == Mode.COMPACT || mode == Mode.PULSE) setWindowRect(compactRect);
                else if (mode == Mode.EXPANDED) setWindowRect(expandedRect);
            }
            return insets;
        });

        cardContent = new LinearLayout(context);
        cardContent.setOrientation(LinearLayout.VERTICAL);
        cardContent.setVisibility(View.GONE);
        cardContent.setAlpha(0f);

        // Header row: emblem + title/subtitle + monospace timer badge
        LinearLayout header = new LinearLayout(context);
        header.setOrientation(LinearLayout.HORIZONTAL);
        header.setGravity(Gravity.CENTER_VERTICAL);

        EmblemView emblem = new EmblemView(context);
        LinearLayout.LayoutParams embLp = new LinearLayout.LayoutParams(dp(34), dp(34));
        embLp.rightMargin = dp(11);
        header.addView(emblem, embLp);

        LinearLayout titles = new LinearLayout(context);
        titles.setOrientation(LinearLayout.VERTICAL);
        cardTitle = new TextView(context);
        cardTitle.setTextColor(INK);
        cardTitle.setTextSize(14);
        cardTitle.setSingleLine(true);
        cardTitle.setEllipsize(TextUtils.TruncateAt.END);
        cardSubtitle = new TextView(context);
        cardSubtitle.setTextColor(SUB);
        cardSubtitle.setTextSize(12);
        cardSubtitle.setSingleLine(true);
        cardSubtitle.setEllipsize(TextUtils.TruncateAt.END);
        titles.addView(cardTitle);
        titles.addView(cardSubtitle);
        header.addView(titles, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));

        cardTimer = new TextView(context);
        cardTimer.setTextColor(MINT);
        cardTimer.setTextSize(12);
        cardTimer.setTypeface(Typeface.MONOSPACE, Typeface.BOLD);
        cardTimer.setPadding(dp(8), dp(4), dp(8), dp(4));
        GradientDrawable timerBg = new GradientDrawable();
        timerBg.setColor(0x1f35ed96);
        timerBg.setCornerRadius(dp(99));
        timerBg.setStroke(dp(1), 0x4435ed96);
        cardTimer.setBackground(timerBg);
        header.addView(cardTimer);
        cardContent.addView(header, new LinearLayout.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        // Cyber progress rail
        progressRail = new ProgressRail(context);
        LinearLayout.LayoutParams railLp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dp(3));
        railLp.topMargin = dp(10);
        railLp.bottomMargin = dp(10);
        cardContent.addView(progressRail, railLp);

        // Action pills row
        LinearLayout actions = new LinearLayout(context);
        actions.setOrientation(LinearLayout.HORIZONTAL);
        actions.setGravity(Gravity.CENTER_VERTICAL);

        btnReturn = pillButton(MINT, 0x2435ed96, 0x6635ed96, () -> {
            collapse();
            callbacks.openApp();
        });
        btnStop = pillButton(ROSE, 0x28ff6b84, 0x77ff6b84, () -> {
            collapse();
            callbacks.stopTask();
        });
        btnCollapse = pillButton(SUB, SLATE, BORDER, this::collapse);

        LinearLayout.LayoutParams b1 = new LinearLayout.LayoutParams(0, dp(38), 1.25f);
        b1.rightMargin = dp(8);
        LinearLayout.LayoutParams b2 = new LinearLayout.LayoutParams(0, dp(38), 1f);
        b2.rightMargin = dp(8);
        LinearLayout.LayoutParams b3 = new LinearLayout.LayoutParams(0, dp(38), 0.85f);
        actions.addView(btnReturn, b1);
        actions.addView(btnStop, b2);
        actions.addView(btnCollapse, b3);
        cardContent.addView(actions, new LinearLayout.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        root.addView(cardContent, new FrameLayout.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

        applyCardLayout();
        refreshTheme();
    }

    private void applyCardLayout() {
        if (cardContent == null) return;
        cardContent.setPadding(dp(16), cutoutClearance, dp(16), dp(14));
    }

    private TextView pillButton(int ink, int fill, int stroke, Runnable onClick) {
        TextView btn = new TextView(context);
        btn.setGravity(Gravity.CENTER);
        btn.setTextSize(13);
        btn.setTextColor(ink);
        btn.setSingleLine(true);
        btn.setFilterTouchesWhenObscured(true);
        GradientDrawable shape = new GradientDrawable();
        shape.setColor(fill);
        shape.setCornerRadius(dp(12));
        shape.setStroke(dp(1), stroke);
        btn.setBackground(new RippleDrawable(
            ColorStateList.valueOf((ink & 0x00ffffff) | 0x33000000), shape, shape));
        btn.setOnClickListener(v -> {
            handler.removeCallbacks(autoCollapse);
            onClick.run();
        });
        return btn;
    }

    private String elapsedText() {
        long sec = Math.max(0L, (SystemClock.elapsedRealtime() - startedAt) / 1000L);
        return String.format(Locale.US, "%d:%02d", sec / 60L, sec % 60L);
    }

    private void refreshTexts() {
        if (cardTitle == null) return;
        String heading = appLabel.isEmpty() ? "Codex Phone Use" : "Codex · " + appLabel;
        cardTitle.setText(heading);
        String step = stepCount > 0 ? callbacks.tr(" · 第 " + stepCount + " 步", " · Step " + stepCount) : "";
        String sub = (actionDetail.isEmpty() ? callbacks.tr("运行中", "Working") : actionDetail) + step;
        cardSubtitle.setText(sub);
        cardTimer.setText(elapsedText());
        int accent = accentColor();
        cardTimer.setTextColor(accent);
        GradientDrawable timerBg = new GradientDrawable();
        timerBg.setColor((accent & 0x00ffffff) | 0x1f000000);
        timerBg.setCornerRadius(dp(99));
        timerBg.setStroke(dp(1), (accent & 0x00ffffff) | 0x55000000);
        cardTimer.setBackground(timerBg);
        btnReturn.setText(callbacks.tr("返回 Codex", "Return"));
        btnStop.setText(callbacks.tr("停止", "Stop"));
        btnCollapse.setText(callbacks.tr("收起", "Hide"));
    }

    private final class EmblemView extends View {
        private final Paint paint = new Paint();
        EmblemView(Context c) { super(c); }
        @Override protected void onDraw(Canvas canvas) {
            int w = getWidth(), h = getHeight();
            int accent = accentColor();
            paint.setAntiAlias(true);
            paint.setStyle(Paint.Style.FILL);
            paint.setColor((accent & 0x00ffffff) | 0x1f000000);
            float r = dp(10);
            canvas.drawRoundRect(0, 0, w, h, r, r, paint);
            paint.setStyle(Paint.Style.STROKE);
            paint.setStrokeWidth(dpf(1f));
            paint.setColor((accent & 0x00ffffff) | 0x66000000);
            canvas.drawRoundRect(dpf(.5f), dpf(.5f), w - dpf(.5f), h - dpf(.5f), r, r, paint);

            paint.setAntiAlias(false);
            paint.setStyle(Paint.Style.FILL);
            int unit = Math.max(1, Math.round(w / 14f));
            canvas.save();
            canvas.translate((w - 8 * unit) / 2f, (h - 7 * unit) / 2f);
            canvas.scale(unit, unit);
            paint.setColor(accent);
            for (int i = 0; i < 7; i++) {
                int x = 3 - Math.abs(i - 3);
                canvas.drawRect(x, i, x + 2, i + 1, paint);
            }
            paint.setColor(VIOLET);
            canvas.drawRect(5, 6, 8, 7, paint);
            canvas.restore();
        }
    }

    private final class ProgressRail extends View {
        private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
        ProgressRail(Context c) { super(c); }
        @Override protected void onDraw(Canvas canvas) {
            int w = getWidth(), h = getHeight();
            if (w <= 0 || h <= 0) return;
            float r = h / 2f;
            paint.setColor(0xff1a2230);
            canvas.drawRoundRect(0, 0, w, h, r, r, paint);
            int accent = accentColor();
            boolean anim = live && ValueAnimator.areAnimatorsEnabled();
            float segW = w * 0.34f;
            float phase = anim ? ((SystemClock.uptimeMillis() % 1400L) / 1400f) : 0.33f;
            float x = -segW + phase * (w + segW);
            paint.setColor(accent);
            canvas.save();
            canvas.clipRect(0, 0, w, h);
            canvas.drawRoundRect(x, 0, x + segW, h, r, r, paint);
            canvas.restore();
            if (anim && mode == Mode.EXPANDED) postInvalidateDelayed(33);
        }
    }

    private final class IslandView extends FrameLayout {
        private final Paint fillPaint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint strokePaint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint textPaint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint monoPaint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint pixelPaint = new Paint();
        private final RectF pill = new RectF();

        private float downX, downY;
        private boolean consumedSwipe;
        private boolean longPressed;
        private final Runnable triggerLongPress = () -> {
            if (mode == Mode.COMPACT && !consumedSwipe) {
                longPressed = true;
                performHapticFeedback(HapticFeedbackConstants.LONG_PRESS);
                callbacks.openApp();
            }
        };

        IslandView(Context c) {
            super(c);
            setWillNotDraw(false);
            fillPaint.setStyle(Paint.Style.FILL);
            fillPaint.setColor(OLED_BG);
            strokePaint.setStyle(Paint.Style.STROKE);
            strokePaint.setStrokeWidth(dpf(1f));
            textPaint.setColor(INK);
            textPaint.setTextSize(dpf(11.5f));
            monoPaint.setColor(INK);
            monoPaint.setTextSize(dpf(11f));
            monoPaint.setTypeface(Typeface.MONOSPACE);
        }

        @Override public boolean dispatchTouchEvent(MotionEvent ev) {
            if (ev.getActionMasked() == MotionEvent.ACTION_OUTSIDE) {
                if (mode == Mode.EXPANDED) collapse();
                return false;
            }
            return super.dispatchTouchEvent(ev);
        }

        @Override public boolean onInterceptTouchEvent(MotionEvent ev) {
            if (mode != Mode.EXPANDED) return false;
            switch (ev.getActionMasked()) {
                case MotionEvent.ACTION_DOWN:
                    downX = ev.getRawX();
                    downY = ev.getRawY();
                    consumedSwipe = false;
                    return false;
                case MotionEvent.ACTION_MOVE:
                    if (!consumedSwipe && ev.getRawY() - downY < -dp(24)
                            && Math.abs(ev.getRawY() - downY) > Math.abs(ev.getRawX() - downX)) {
                        consumedSwipe = true;
                        collapse();
                        return true;
                    }
                    return false;
                default:
                    return false;
            }
        }

        @Override public boolean onTouchEvent(MotionEvent ev) {
            switch (ev.getActionMasked()) {
                case MotionEvent.ACTION_DOWN:
                    downX = ev.getRawX();
                    downY = ev.getRawY();
                    consumedSwipe = false;
                    longPressed = false;
                    if (mode == Mode.COMPACT) handler.postDelayed(triggerLongPress, 420);
                    return true;
                case MotionEvent.ACTION_MOVE:
                    float dy = ev.getRawY() - downY;
                    float dx = Math.abs(ev.getRawX() - downX);
                    if (Math.abs(dy) > dp(10) || dx > dp(10)) {
                        handler.removeCallbacks(triggerLongPress);
                    }
                    if (!consumedSwipe && dy < -dp(24)) {
                        consumedSwipe = true;
                        if (mode == Mode.EXPANDED) {
                            collapse();
                        } else if (mode == Mode.COMPACT && !minimized) {
                            minimized = true;
                            measureGeometry(getRootWindowInsets());
                            setWindowRect(compactRect);
                            invalidate();
                        }
                    }
                    return true;
                case MotionEvent.ACTION_UP:
                    handler.removeCallbacks(triggerLongPress);
                    if (!consumedSwipe && !longPressed) {
                        if (mode == Mode.COMPACT) {
                            if (minimized) {
                                minimized = false;
                                measureGeometry(getRootWindowInsets());
                                setWindowRect(compactRect);
                            }
                            expand();
                        } else if (mode == Mode.PULSE) {
                            animateOut();
                        }
                    }
                    return true;
                case MotionEvent.ACTION_CANCEL:
                    handler.removeCallbacks(triggerLongPress);
                    return true;
                default:
                    return false;
            }
        }

        @Override protected void onDraw(Canvas canvas) {
            super.onDraw(canvas);
            if (mode == Mode.HIDDEN || appear <= 0.01f) return;

            int vw = getWidth(), vh = getHeight();
            if (vw <= 0 || vh <= 0) return;

            // Interpolate pill bounds inside current window coordinate space.
            float cLeft, cTop, cRight, cBottom;
            if (lp != null && lp.width == expandedRect.width() && lp.height == expandedRect.height()) {
                cLeft = compactRect.left - expandedRect.left;
                cTop = compactRect.top - expandedRect.top;
                cRight = compactRect.right - expandedRect.left;
                cBottom = compactRect.bottom - expandedRect.top;
            } else {
                cLeft = 0f;
                cTop = 0f;
                cRight = vw;
                cBottom = vh;
            }

            float m = Math.max(0f, morph);
            float left = cLeft + (0f - cLeft) * m;
            float top = cTop + (0f - cTop) * m;
            float right = cRight + (vw - cRight) * m;
            float bottom = cBottom + (vh - cBottom) * m;

            // Apply appear scale around pill center.
            float cx = (left + right) * 0.5f;
            float cy = (top + bottom) * 0.5f;
            float scaleX = 0.55f + 0.45f * appear;
            float scaleY = 0.72f + 0.28f * appear;
            float halfW = (right - left) * 0.5f * scaleX;
            float halfH = (bottom - top) * 0.5f * scaleY;
            pill.set(cx - halfW, cy - halfH, cx + halfW, cy + halfH);

            float compactRadius = Math.min(compactRect.height(), compactRect.width()) * 0.5f;
            float radius = compactRadius + (dpf(26f) - compactRadius) * Math.min(1f, m);

            int alpha = clamp(0, Math.round(255f * Math.min(1f, appear)), 255);
            fillPaint.setAlpha(Math.min(alpha, 252));
            canvas.drawRoundRect(pill, radius, radius, fillPaint);

            int accent = accentColor();
            strokePaint.setColor((accent & 0x00ffffff) | (Math.round(alpha * 0.44f) << 24));
            float inset = dpf(0.6f);
            canvas.drawRoundRect(pill.left + inset, pill.top + inset, pill.right - inset, pill.bottom - inset, radius, radius, strokePaint);

            // Draw compact / pulse wing content while morph is near 0.
            float compactAlpha = Math.max(0f, Math.min(1f, (1f - m * 2.6f) * appear));
            if (compactAlpha > 0.02f) {
                drawCompactContent(canvas, pill, Math.round(compactAlpha * 255f), accent);
            }

            // Animate waveform only while visible, compact, and live.
            if (live && mode == Mode.COMPACT && ValueAnimator.areAnimatorsEnabled()) {
                postInvalidateDelayed(50);
            }
        }

        private void drawCompactContent(Canvas canvas, RectF box, int alpha, int accent) {
            float cy = box.centerY();
            Typeface tf = callbacks.font();
            if (tf != null) textPaint.setTypeface(tf);

            if (anchor == Anchor.CENTER_CUTOUT) {
                float bridgeL = box.left + compactBridgeStart;
                float bridgeR = box.left + compactBridgeEnd;
                // Left wing: pixel mark + short phase tag (or status glyph on pulse)
                float leftCenterX = (box.left + bridgeL) * 0.5f;
                if (minimized) {
                    drawPixelChevron(canvas, leftCenterX, cy, dp(10), accent, alpha);
                    float rightCenterX = (bridgeR + box.right) * 0.5f;
                    drawWaveform(canvas, rightCenterX, cy, dp(12), accent, alpha);
                    return;
                }
                if (mode == Mode.PULSE) {
                    drawStatusGlyph(canvas, box.left + dp(18), cy, accent, alpha);
                    textPaint.setColor(INK);
                    textPaint.setAlpha(alpha);
                    String rightText = ellipsize(pulseText, textPaint, Math.max(dp(24), (box.right - bridgeR) - dp(12)));
                    float tw = textPaint.measureText(rightText);
                    float tx = bridgeR + Math.max(dp(4), ((box.right - bridgeR) - tw) * 0.5f);
                    canvas.drawText(rightText, tx, cy - (textPaint.descent() + textPaint.ascent()) * 0.5f, textPaint);
                } else {
                    drawPixelChevron(canvas, box.left + dp(15), cy, dp(11), accent, alpha);
                    textPaint.setColor(INK);
                    textPaint.setAlpha(alpha);
                    String tag = actionShort.isEmpty() ? callbacks.tr("运行", "Run") : actionShort;
                    float availL = Math.max(dp(18), bridgeL - (box.left + dp(26)));
                    tag = ellipsize(tag, textPaint, availL);
                    canvas.drawText(tag, box.left + dp(24), cy - (textPaint.descent() + textPaint.ascent()) * 0.5f, textPaint);

                    // Right wing: 3-bar waveform + elapsed timer
                    drawWaveform(canvas, bridgeR + dp(12), cy, dp(11), accent, alpha);
                    monoPaint.setColor(accent);
                    monoPaint.setAlpha(alpha);
                    String t = elapsedText();
                    float tw = monoPaint.measureText(t);
                    float tx = Math.max(bridgeR + dp(22), box.right - dp(10) - tw);
                    canvas.drawText(t, tx, cy - (monoPaint.descent() + monoPaint.ascent()) * 0.5f, monoPaint);
                }
            } else {
                // LEFT_CUTOUT, RIGHT_CUTOUT, or FLOATING: keep content strictly outside bridge zone.
                float contentL = anchor == Anchor.LEFT_CUTOUT ? (box.left + compactBridgeEnd + dp(4)) : (box.left + dp(12));
                float contentR = anchor == Anchor.RIGHT_CUTOUT ? (box.left + compactBridgeStart - dp(4)) : (box.right - dp(12));
                if (contentR <= contentL + dp(16)) return;

                if (mode == Mode.PULSE) {
                    drawStatusGlyph(canvas, contentL + dp(6), cy, accent, alpha);
                    textPaint.setColor(INK);
                    textPaint.setAlpha(alpha);
                    String label = ellipsize(pulseText, textPaint, Math.max(dp(24), contentR - (contentL + dp(18))));
                    canvas.drawText(label, contentL + dp(16), cy - (textPaint.descent() + textPaint.ascent()) * 0.5f, textPaint);
                    return;
                }

                drawPixelChevron(canvas, contentL + dp(6), cy, dp(11), accent, alpha);
                if (minimized) {
                    drawWaveform(canvas, contentR - dp(10), cy, dp(11), accent, alpha);
                    return;
                }
                String timer = elapsedText();
                monoPaint.setColor(accent);
                monoPaint.setAlpha(alpha);
                float timerW = monoPaint.measureText(timer);
                float waveX = contentR - timerW - dp(16);
                canvas.drawText(timer, contentR - timerW, cy - (monoPaint.descent() + monoPaint.ascent()) * 0.5f, monoPaint);
                drawWaveform(canvas, waveX, cy, dp(10), accent, alpha);

                textPaint.setColor(INK);
                textPaint.setAlpha(alpha);
                String label = actionShort.isEmpty() ? "Codex" : "Codex · " + actionShort;
                float textAvail = Math.max(dp(16), (waveX - dp(10)) - (contentL + dp(16)));
                label = ellipsize(label, textPaint, textAvail);
                canvas.drawText(label, contentL + dp(16), cy - (textPaint.descent() + textPaint.ascent()) * 0.5f, textPaint);
            }
        }

        private void drawPixelChevron(Canvas canvas, float cx, float cy, int size, int accent, int alpha) {
            float unit = Math.max(1f, size / 7f);
            pixelPaint.setColor(accent);
            pixelPaint.setAlpha(alpha);
            float startX = cx - unit * 2.5f;
            float startY = cy - unit * 3.5f;
            for (int i = 0; i < 7; i++) {
                int x = 3 - Math.abs(i - 3);
                canvas.drawRect(startX + x * unit, startY + i * unit,
                    startX + (x + 2) * unit, startY + (i + 1) * unit, pixelPaint);
            }
        }

        private void drawWaveform(Canvas canvas, float cx, float cy, int height, int accent, int alpha) {
            boolean anim = live && ValueAnimator.areAnimatorsEnabled();
            float t = anim ? SystemClock.uptimeMillis() * 0.0085f : 0.7f;
            float barW = dpf(2.2f);
            float gap = dpf(2.2f);
            float startX = cx - (barW * 3 + gap * 2) * 0.5f;
            for (int i = 0; i < 3; i++) {
                float norm = 0.32f + 0.68f * (0.5f + 0.5f * (float) Math.sin(t + i * 1.9f));
                float bh = Math.max(dpf(3f), height * norm);
                pixelPaint.setColor(i == 1 ? VIOLET : accent);
                pixelPaint.setAlpha(alpha);
                float bx = startX + i * (barW + gap);
                canvas.drawRoundRect(bx, cy - bh * 0.5f, bx + barW, cy + bh * 0.5f, barW * 0.5f, barW * 0.5f, pixelPaint);
            }
        }

        private void drawStatusGlyph(Canvas canvas, float cx, float cy, int accent, int alpha) {
            strokePaint.setColor(accent);
            strokePaint.setAlpha(alpha);
            float r = dpf(6f);
            float oldW = strokePaint.getStrokeWidth();
            strokePaint.setStrokeWidth(dpf(1.8f));
            strokePaint.setStrokeCap(Paint.Cap.ROUND);
            strokePaint.setStrokeJoin(Paint.Join.ROUND);
            if (tone == Tone.ERROR) {
                canvas.drawLine(cx, cy - r * 0.65f, cx, cy + r * 0.15f, strokePaint);
                canvas.drawPoint(cx, cy + r * 0.6f, strokePaint);
            } else {
                canvas.drawLine(cx - r * 0.55f, cy, cx - r * 0.12f, cy + r * 0.45f, strokePaint);
                canvas.drawLine(cx - r * 0.12f, cy + r * 0.45f, cx + r * 0.6f, cy - r * 0.4f, strokePaint);
            }
            strokePaint.setStrokeWidth(oldW);
        }

        private String ellipsize(String s, Paint p, float maxW) {
            if (s == null || s.isEmpty() || maxW <= 0) return "";
            if (p.measureText(s) <= maxW) return s;
            String dots = "…";
            float dotsW = p.measureText(dots);
            int end = s.length();
            while (end > 1 && p.measureText(s, 0, end) + dotsW > maxW) end--;
            return s.substring(0, Math.max(1, end)) + dots;
        }
    }
}
