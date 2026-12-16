package icu.demacia1314.codex;

import android.accessibilityservice.AccessibilityService;
import android.animation.ValueAnimator;
import android.app.KeyguardManager;
import android.content.*;
import android.content.pm.ApplicationInfo;
import android.content.pm.PackageManager;
import android.content.pm.ResolveInfo;
import android.graphics.*;
import android.graphics.drawable.GradientDrawable;
import android.os.*;
import android.view.*;
import android.view.accessibility.*;
import android.view.animation.DecelerateInterpolator;
import android.widget.*;
import java.util.*;
import java.util.concurrent.*;
import java.util.function.LongConsumer;
import org.json.*;

/** Local, one-shot requests. No event logging, coordinates or remote IPC. */
public final class PhoneUse extends AccessibilityService {
    private static volatile PhoneUse service;
    private static java.lang.ref.WeakReference<CoreHost> pending = new java.lang.ref.WeakReference<>(null);

    static boolean bound() { return service != null; }
    static void observe(CoreHost host) { pending = new java.lang.ref.WeakReference<>(host); }
    static void forget(CoreHost host) { if (pending.get() == host) pending.clear(); }

    private volatile CoreHost owner;
    private WindowManager wm;
    private WindowManager.LayoutParams params;
    private OrbBar hud;
    private boolean orbEnabled = true;

    private CoreProcess target;
    private Object requestId;
    private String currentApp = "";
    private String activityShort = "";
    private String activityDetail = "";

    // Walking another process's accessibility tree can take several Binder
    // calls per control. Keep them off the main looper, with at most one
    // pending read, no polling and no worker thread kept alive when idle.
    private final ThreadPoolExecutor reader = new ThreadPoolExecutor(0, 1, 12, TimeUnit.SECONDS,
        new ArrayBlockingQueue<>(1), r -> new Thread(r, "Phone preview"));
    private volatile long inspection;

    private void inspectAsync(LongConsumer work) {
        long ticket = ++inspection;
        try {
            reader.execute(() -> {
                if (inspection != ticket) return;
                try { work.accept(ticket); }
                catch (RuntimeException changed) { complete(ticket, false, "Screen changed"); }
            });
        } catch (RejectedExecutionException closed) { finish(false, "Preview unavailable"); }
    }

    private void deliver(long ticket, Runnable action) {
        handler.post(() -> {
            if (inspection == ticket && target != null && owner != null) action.run();
        });
    }

    private void complete(long ticket, boolean ok, String result) {
        deliver(ticket, () -> finish(ok, result));
    }

    private String viewedApp;
    private boolean expanded;
    private ValueAnimator snapAnim;

    private final Handler handler = new Handler(Looper.getMainLooper());
    private final Runnable timeout = () -> finish(false, "[PHONE_TIMEOUT] Switch to the target app and try again.");
    private final Runnable dimOrb = () -> {
        if (hud != null && !expanded && owner != null && !owner.running() && target == null) {
            if (ValueAnimator.areAnimatorsEnabled()) hud.animate().alpha(0.56f).setDuration(260).start();
            else hud.setAlpha(0.56f);
        }
    };

    static JSONArray tools() throws JSONException { return PhoneAction.tools(); }

    @Override protected void onServiceConnected() {
        wm = getSystemService(WindowManager.class);
        service = this;
        CoreHost ready = pending.get();
        if (ready != null) ready.refreshPhone();
    }

    @Override public void onAccessibilityEvent(AccessibilityEvent event) {}

    @Override public void onInterrupt() {
        if (owner != null) owner.disablePhone(false);
    }

    private void unbindOwner() {
        if (owner != null) owner.disablePhone(false);
        if (service == this) service = null;
        CoreHost ready = pending.get();
        if (ready != null) ready.refreshPhone();
    }

    @Override public boolean onUnbind(Intent intent) {
        unbindOwner();
        return super.onUnbind(intent);
    }

    @Override public void onDestroy() {
        unbindOwner();
        reader.shutdownNow();
        super.onDestroy();
    }

    static boolean active(CoreHost a) {
        PhoneUse current = service;
        return current != null && current.owner == a;
    }

    static boolean attach(CoreHost a) {
        if (service == null) return false;
        if (active(a)) {
            service.applyOrbPref(a.phoneOrbEnabled());
            return true;
        }
        if (service.owner != null) service.owner.disablePhone(false);
        service.owner = a;
        service.orbEnabled = a.phoneOrbEnabled();
        service.loadOrbPosition(a);
        service.showOverlays();
        return active(a);
    }

    static void detach(CoreHost a) {
        if (!active(a)) return;
        PhoneUse s = service;
        s.finish(false, "Phone Use disabled");
        s.removeOverlays();
        s.owner = null;
        s.viewedApp = null;
        s.last = null;
        s.currentApp = "";
    }

    static void setOrb(CoreHost a, boolean orb) {
        if (!active(a)) return;
        service.applyOrbPref(orb);
    }

    static void cancel(CoreHost a) {
        if (active(a)) {
            service.finish(false, "Cancelled");
            service.viewedApp = null;
            service.last = null;
        }
    }

    static void busy(CoreHost a, boolean busy, boolean ok, String note) {
        if (!active(a)) return;
        PhoneUse s = service;
        if (!busy) {
            s.viewedApp = null;
            s.last = null;
            s.activityShort = "";
            s.activityDetail = "";
            s.currentApp = "";
        }
        if (s.target == null) s.drawOrb();
    }

    static void request(CoreHost a, CoreProcess core, Object id, JSONObject p) {
        if (!active(a) && a.phoneFullAccessEnabled() && bound()) {
            attach(a);
        }
        if (!active(a)) {
            core.reply(id, false, "[PHONE_DISABLED] Open Me > Settings > Phone Use and enable Full Access.");
            return;
        }
        if (service.target != null) {
            core.reply(id, false, "[PHONE_BUSY] Another phone action is in progress. Wait and retry.");
            return;
        }
        service.ask(core, id, p);
    }

    private int dp(int n) { return Math.max(1, Math.round(getResources().getDisplayMetrics().density * n)); }
    private String tr(String cn, String en) { return owner != null ? owner.tr(cn, en) : en; }

    // Floating ball dock side and vertical fraction in usable screen space.
    // Default to lower-middle right thumb zone (0.68), persisted per user drag.
    private boolean dockRight = true;
    private float dockY = 0.68f;
    private int keyboard;
    private int screenW, screenH, safeLeft, safeTop, safeRight, safeBottom;
    private int minX, maxX, minY, maxY;
    private boolean light;

    private void loadOrbPosition(CoreHost host) {
        try {
            SharedPreferences sp = host.getSharedPreferences("pocket", MODE_PRIVATE);
            dockRight = sp.getBoolean("phone_orb_right", true);
            float savedY = sp.getFloat("phone_orb_y", 0.68f);
            dockY = Float.isFinite(savedY) ? Math.max(0.05f, Math.min(0.95f, savedY)) : 0.68f;
        } catch (RuntimeException ignored) {
            dockRight = true;
            dockY = 0.68f;
        }
    }

    private void saveOrbPosition() {
        CoreHost host = owner;
        if (host == null) return;
        try {
            host.getSharedPreferences("pocket", MODE_PRIVATE).edit()
                .putBoolean("phone_orb_right", dockRight)
                .putFloat("phone_orb_y", dockY)
                .apply();
        } catch (RuntimeException ignored) {}
    }

    static void insets(CoreHost a, int height) {
        if (!active(a) || service.keyboard == height) return;
        service.keyboard = height;
        if (service.target == null) service.positionOrb(false);
    }

    static void theme(CoreHost a) {
        if (!active(a)) return;
        if (service.target == null) service.drawOrb();
    }

    @Override public void onConfigurationChanged(android.content.res.Configuration config) {
        super.onConfigurationChanged(config);
        if (owner == null) return;
        if (hud != null) {
            if (target != null) finish(false, "Display changed");
            else positionOrb(false);
        }
    }

    private void readBounds() {
        android.util.DisplayMetrics m = getResources().getDisplayMetrics();
        screenW = Math.max(1, m.widthPixels);
        screenH = Math.max(1, m.heightPixels);
        safeLeft = 0;
        safeTop = dp(28);
        safeRight = 0;
        safeBottom = dp(20);
        if (Build.VERSION.SDK_INT >= 30 && wm != null) {
            try {
                WindowMetrics metrics = wm.getCurrentWindowMetrics();
                Rect b = metrics.getBounds();
                screenW = Math.max(1, b.width());
                screenH = Math.max(1, b.height());
                Insets bars = metrics.getWindowInsets().getInsetsIgnoringVisibility(
                    WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout());
                safeLeft = bars.left;
                safeTop = bars.top;
                safeRight = bars.right;
                safeBottom = bars.bottom;
            } catch (RuntimeException unavailable) {}
        }
    }

    private static int bound(int lower, int n, int upper) {
        return Math.max(lower, Math.min(n, upper));
    }

    private void positionOrb(boolean animateSnap) {
        if (hud == null || params == null || owner == null || wm == null || !hud.isAttachedToWindow()) return;
        readBounds();
        int margin = dp(expanded ? 8 : 3);
        int usableW = Math.max(1, screenW - safeLeft - safeRight - 2 * margin);
        int usableH = Math.max(1, screenH - safeTop - safeBottom);
        hud.measure(View.MeasureSpec.makeMeasureSpec(usableW, View.MeasureSpec.AT_MOST),
            View.MeasureSpec.makeMeasureSpec(usableH, View.MeasureSpec.AT_MOST));
        int w = hud.getMeasuredWidth(), h = hud.getMeasuredHeight();
        minX = safeLeft + margin;
        maxX = Math.max(minX, screenW - safeRight - w - margin);
        minY = safeTop + dp(46);
        int bottomLimit = screenH - safeBottom - dp(76);
        if (keyboard > 0) bottomLimit = Math.min(bottomLimit, screenH - keyboard - dp(96));
        maxY = Math.max(minY, bottomLimit - h);

        int targetX = dockRight ? maxX : minX;
        int targetY = bound(minY, minY + Math.round(dockY * Math.max(1, maxY - minY)), maxY);
        params.y = targetY;

        if (animateSnap && ValueAnimator.areAnimatorsEnabled() && Math.abs(params.x - targetX) > dp(2)) {
            if (snapAnim != null) snapAnim.cancel();
            int startX = params.x;
            snapAnim = ValueAnimator.ofInt(startX, targetX);
            snapAnim.setDuration(230);
            snapAnim.setInterpolator(new DecelerateInterpolator(2.0f));
            snapAnim.addUpdateListener(a -> {
                if (hud == null || params == null || !hud.isAttachedToWindow()) return;
                params.x = (int) a.getAnimatedValue();
                try { wm.updateViewLayout(hud, params); } catch (RuntimeException ignored) {}
            });
            snapAnim.start();
        } else {
            params.x = targetX;
            try { wm.updateViewLayout(hud, params); } catch (RuntimeException ignored) {}
        }
    }

    private void surfaceOrb() {
        light = owner.lightMode();
        GradientDrawable surface = new GradientDrawable();
        surface.setColor(light ? 0xf5ffffff : 0xf20b0e14);
        surface.setCornerRadius(dp(expanded ? 16 : 24));
        surface.setStroke(dp(1), light ? 0xff00785a : 0xff35ed96);
        hud.setBackground(surface);
    }

    private void openCodexApp() {
        try {
            startActivity(new Intent(this, LinkActivity.class)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_REORDER_TO_FRONT));
        } catch (RuntimeException ignored) {}
    }

    private void applyOrbPref(boolean orb) {
        orbEnabled = orb;
        if (owner == null) return;
        if (orbEnabled) {
            if (hud == null) addOrbWindow();
            drawOrb();
        } else {
            removeOrbWindow();
        }
    }

    private void showOverlays() {
        keyboard = 0;
        expanded = false;
        boolean overlayWarning = false;
        if (orbEnabled && !addOrbWindow()) overlayWarning = true;
        if (orbEnabled) drawOrb();
        if (overlayWarning && owner != null) {
            // Never detach owner on overlay failure: accessibility tools remain usable.
            owner.phoneOverlayWarning();
        }
    }

    private boolean addOrbWindow() {
        if (hud != null) return true;
        if (wm == null) return false;
        hud = new OrbBar(this);
        hud.setGravity(Gravity.CENTER);
        hud.setElevation(dp(8));
        hud.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS);
        params = new WindowManager.LayoutParams(-2, -2,
            WindowManager.LayoutParams.TYPE_ACCESSIBILITY_OVERLAY,
            WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE
                | WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL
                | WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN
                | WindowManager.LayoutParams.FLAG_LAYOUT_NO_LIMITS
                | WindowManager.LayoutParams.FLAG_WATCH_OUTSIDE_TOUCH,
            PixelFormat.TRANSLUCENT);
        params.gravity = Gravity.TOP | Gravity.LEFT;
        params.softInputMode = WindowManager.LayoutParams.SOFT_INPUT_ADJUST_NOTHING;
        params.setTitle("Codex Floating Orb");
        if (Build.VERSION.SDK_INT >= 30) {
            params.layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS;
            params.setFitInsetsTypes(0);
        } else if (Build.VERSION.SDK_INT >= 28) {
            params.layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES;
        }
        try {
            wm.addView(hud, params);
            return true;
        } catch (RuntimeException unavailable) {
            hud = null;
            params = null;
            return false;
        }
    }

    private void removeOrbWindow() {
        handler.removeCallbacks(dimOrb);
        if (snapAnim != null) { snapAnim.cancel(); snapAnim = null; }
        expanded = false;
        if (hud != null) {
            hud.animate().cancel();
            try { if (hud.isAttachedToWindow()) wm.removeViewImmediate(hud); }
            catch (RuntimeException ignored) {}
            hud = null;
        }
        params = null;
    }

    private void removeOverlays() {
        handler.removeCallbacks(timeout);
        removeOrbWindow();
    }

    private final class OrbBar extends LinearLayout {
        OrbBar(Context c) { super(c); }
        @Override public boolean dispatchTouchEvent(MotionEvent ev) {
            if (ev.getActionMasked() == MotionEvent.ACTION_OUTSIDE && expanded) {
                expanded = false;
                drawOrb();
                return false;
            }
            return super.dispatchTouchEvent(ev);
        }
    }

    private TextView orbAction(String text, int color, Runnable choose) {
        TextView v = new TextView(this);
        v.setText(text);
        v.setTextSize(13);
        v.setTextColor(color);
        if (owner instanceof LinkActivity) v.setTypeface(((LinkActivity) owner).appFont());
        v.setMinHeight(dp(44));
        v.setMinWidth(dp(42));
        v.setGravity(Gravity.CENTER);
        v.setPadding(dp(9), dp(3), dp(9), dp(3));
        v.setFilterTouchesWhenObscured(true);
        v.setSingleLine();
        v.setBackground(new android.graphics.drawable.RippleDrawable(
            android.content.res.ColorStateList.valueOf((color & 0x00ffffff) | 0x27000000), null, null));
        v.setOnClickListener(button -> {
            if (owner != null && button.isAttachedToWindow()) choose.run();
        });
        hud.addView(v);
        return v;
    }

    private void wakeOrb() {
        handler.removeCallbacks(dimOrb);
        if (hud != null) {
            hud.animate().cancel();
            hud.setAlpha(1f);
            if (!expanded && owner != null && !owner.running() && target == null) {
                handler.postDelayed(dimOrb, 3200);
            }
        }
    }

    private void animateOrbIn() {
        hud.animate().cancel();
        hud.setScaleX(1f);
        hud.setScaleY(1f);
        if (!ValueAnimator.areAnimatorsEnabled()) return;
        hud.setScaleX(0.92f);
        hud.setScaleY(0.92f);
        hud.animate().scaleX(1f).scaleY(1f).setDuration(200)
            .setInterpolator(new android.view.animation.OvershootInterpolator(0.75f)).start();
    }

    // Draw the terminal mark on the pixel grid. An idle orb has no timer.
    private final class Orb extends View {
        final Paint paint = new Paint();
        private final boolean busy = owner != null && (owner.running() || target != null);
        private final boolean animate = busy && ValueAnimator.areAnimatorsEnabled();

        Orb() {
            super(PhoneUse.this);
            setContentDescription(tr("悬浮球", "Floating controls"));
            setFilterTouchesWhenObscured(true);
            setOnClickListener(v -> {
                expanded = !expanded;
                drawOrb();
            });
            setOnTouchListener(new Drag());
        }

        @Override protected void onDraw(Canvas c) {
            int unit = Math.max(1, Math.round(getWidth() / 19f));
            c.save();
            c.translate((getWidth() - 10 * unit) / 2f, (getHeight() - 9 * unit) / 2f);
            c.scale(unit, unit);
            paint.setColor(light ? 0xff00785a : 0xff35ed96);
            for (int i = 0; i < 7; i++) {
                int x = 4 - Math.abs(i - 3);
                c.drawRect(x, i + 1, x + 2, i + 2, paint);
            }
            paint.setColor(light ? 0xff5550ae : 0xffbeacff);
            if (!busy) c.drawRect(6, 7, 10, 8, paint);
            else {
                float t = animate ? SystemClock.uptimeMillis() * 0.008f : 0f;
                for (int i = 0; i < 3; i++) {
                    int top = 4 + Math.round(2 * (float) Math.sin(t + i * 2));
                    c.drawRect(6 + 2 * i, top, 7 + 2 * i, 8, paint);
                }
                if (animate) postInvalidateDelayed(50);
            }
            c.restore();
        }
    }

    private final class Drag implements View.OnTouchListener {
        float x, y;
        int startX, startY;
        boolean moved;

        @Override public boolean onTouch(View v, MotionEvent e) {
            if (hud == null || params == null) return false;
            switch (e.getActionMasked()) {
                case MotionEvent.ACTION_DOWN:
                    if (snapAnim != null) snapAnim.cancel();
                    wakeOrb();
                    x = e.getRawX();
                    y = e.getRawY();
                    startX = params.x;
                    startY = params.y;
                    moved = false;
                    return true;
                case MotionEvent.ACTION_MOVE: {
                    float dx = e.getRawX() - x, dy = e.getRawY() - y;
                    if (Math.abs(dx) + Math.abs(dy) > dp(6)) moved = true;
                    if (moved) {
                        int nx = bound(minX, startX + Math.round(dx), maxX);
                        int ny = bound(minY, startY + Math.round(dy), maxY);
                        if (nx != params.x || ny != params.y) {
                            params.x = nx;
                            params.y = ny;
                            try { wm.updateViewLayout(hud, params); } catch (RuntimeException ignored) {}
                        }
                    }
                    return true;
                }
                case MotionEvent.ACTION_UP:
                case MotionEvent.ACTION_CANCEL: {
                    if (moved) {
                        int center = params.x + hud.getWidth() / 2;
                        dockRight = center >= screenW / 2;
                        dockY = Math.max(0.05f, Math.min(0.95f, (params.y - minY) / (float) Math.max(1, maxY - minY)));
                        saveOrbPosition();
                        positionOrb(true);
                        wakeOrb();
                    } else if (e.getActionMasked() == MotionEvent.ACTION_UP) {
                        v.performClick();
                    }
                    return true;
                }
                default:
                    return true;
            }
        }
    }

    private void stopNow() {
        if (owner == null) return;
        owner.stopTask();
        cancel(owner);
    }

    private void syncIsland(boolean countStep, LiveIsland.Tone tone) {
        if (owner == null) return;
        boolean live = owner.running() || target != null;
        if (!live) return;
        LiveIsland.step(owner, currentApp,
            activityShort.isEmpty() ? tr("运行", "Run") : activityShort,
            activityDetail.isEmpty() ? tr("正在执行…", "Working…") : activityDetail,
            tone, countStep);
    }

    private void drawOrb() {
        if (hud == null || owner == null || !orbEnabled) return;
        hud.removeAllViews();
        params.flags &= ~WindowManager.LayoutParams.FLAG_SECURE;
        hud.setOrientation(LinearLayout.HORIZONTAL);
        surfaceOrb();
        if (!dockRight) hud.addView(new Orb(), dp(44), dp(44));
        if (expanded) {
            orbAction("Codex", light ? 0xff141926 : 0xfff0f4f8, () -> {
                expanded = false;
                drawOrb();
                openCodexApp();
            });
            if (owner.running() || target != null) {
                orbAction(tr("停止", "Stop"), light ? 0xffc42548 : 0xffff6b84, () -> {
                    expanded = false;
                    drawOrb();
                    stopNow();
                });
            }
            orbAction(tr("隐藏", "Hide"), light ? 0xff556178 : 0xff94a3b8, () -> {
                if (owner != null) owner.setPhoneOrbEnabled(false);
            });
            orbAction(tr("关闭", "Off"), light ? 0xff9a5800 : 0xffffc857, () -> {
                if (owner != null) owner.disablePhone(true);
            });
        }
        if (dockRight) hud.addView(new Orb(), dp(44), dp(44));
        positionOrb(false);
        animateOrbIn();
        wakeOrb();
    }

    // ---- Accessibility tree & active-window inspection ----

    private static boolean sensitive(AccessibilityNodeInfo node) {
        return node.isPassword() || (Build.VERSION.SDK_INT >= 34 && node.isAccessibilityDataSensitive());
    }

    private static String labelOf(AccessibilityNodeInfo node) {
        CharSequence label = node.getContentDescription();
        if (label == null || label.length() == 0) label = node.getText();
        return PhoneAction.label(label);
    }

    /**
     * Collect a concise readable label for clickable containers whose text lives
     * in child TextViews (standard in WeChat, Bilibili, Compose, RecyclerView).
     */
    private static String extractLabel(AccessibilityNodeInfo node) {
        String direct = labelOf(node);
        if (!direct.isEmpty()) return direct;
        if (!node.isClickable() && !node.isLongClickable()) return "";
        StringBuilder joined = new StringBuilder();
        ArrayDeque<AccessibilityNodeInfo> q = new ArrayDeque<>();
        ArrayDeque<Integer> depth = new ArrayDeque<>();
        int count = Math.min(node.getChildCount(), 12);
        for (int i = 0; i < count; i++) {
            AccessibilityNodeInfo c = node.getChild(i);
            if (c != null) { q.add(c); depth.add(1); }
        }
        int visited = 0;
        int parts = 0;
        while (!q.isEmpty() && visited < 24 && parts < 3) {
            AccessibilityNodeInfo c = q.removeFirst();
            int d = depth.removeFirst();
            visited++;
            if (!c.isVisibleToUser()) continue;
            if (sensitive(c)) return "";
            if (c.isEditable()) continue;
            String text = labelOf(c);
            if (!text.isEmpty() && !PhoneAction.privateLabel(text)) {
                if (joined.length() > 0) {
                    if (joined.indexOf(text) >= 0) continue;
                    joined.append(" · ");
                }
                joined.append(text);
                parts++;
                if (joined.length() >= 52) break;
            }
            if (d < 4 && !c.isClickable()) {
                int nc = Math.min(c.getChildCount(), 8);
                for (int i = 0; i < nc; i++) {
                    AccessibilityNodeInfo child = c.getChild(i);
                    if (child != null) { q.add(child); depth.add(d + 1); }
                }
            }
        }
        String result = PhoneAction.label(joined);
        if (result.length() > 55) result = result.substring(0, 55).trim();
        return result;
    }

    private static String emptySearch(AccessibilityNodeInfo node) {
        if (!node.isEditable() || !node.getActionList().contains(
                AccessibilityNodeInfo.AccessibilityAction.ACTION_SET_TEXT)) return "";
        CharSequence hint = node.getHintText();
        String name = PhoneAction.label(hint);
        if (!PhoneAction.searchField(name, node.getInputType())) return "";
        CharSequence text = node.getText();
        if (text != null && text.length() != 0 && (!node.isShowingHintText() ||
                !android.text.TextUtils.equals(hint, text))) return "";
        return name;
    }

    /**
     * Find the active application root reliably across HyperOS / ColorOS /
     * OriginOS / One UI / AOSP where getRootInActiveWindow() can return null
     * or focus our own TYPE_ACCESSIBILITY_OVERLAY window.
     */
    private AccessibilityNodeInfo findActiveAppRoot() {
        List<AccessibilityWindowInfo> windows = null;
        try { windows = getWindows(); } catch (RuntimeException ignored) {}
        if (windows != null && !windows.isEmpty()) {
            AccessibilityNodeInfo bestFocused = null;
            int bestFocusedLayer = Integer.MIN_VALUE;
            AccessibilityNodeInfo bestApp = null;
            int bestAppLayer = Integer.MIN_VALUE;
            for (AccessibilityWindowInfo w : windows) {
                if (w == null || w.getType() != AccessibilityWindowInfo.TYPE_APPLICATION) continue;
                AccessibilityNodeInfo r = w.getRoot();
                if (r == null || r.getPackageName() == null) continue;
                int layer = w.getLayer();
                if ((w.isFocused() || w.isActive()) && layer >= bestFocusedLayer) {
                    bestFocused = r;
                    bestFocusedLayer = layer;
                }
                if (layer >= bestAppLayer) {
                    bestApp = r;
                    bestAppLayer = layer;
                }
            }
            AccessibilityNodeInfo chosen = bestFocused != null ? bestFocused : bestApp;
            if (chosen != null && chosen.refresh() && chosen.getPackageName() != null) return chosen;
        }
        AccessibilityNodeInfo root = getRootInActiveWindow();
        if (root != null && root.refresh() && root.getPackageName() != null) return root;
        return null;
    }

    private String appNameFor(String pkg) {
        if (pkg == null || pkg.isEmpty()) return "";
        try {
            PackageManager pm = getPackageManager();
            ApplicationInfo ai = pm.getApplicationInfo(pkg, 0);
            String name = PhoneAction.label(pm.getApplicationLabel(ai));
            return name.isEmpty() ? pkg : name;
        } catch (RuntimeException | PackageManager.NameNotFoundException ignored) {
            return pkg;
        }
    }

    // Node identity alone is insufficient. Validate its actions and position again.
    private static final class Control {
        final AccessibilityNodeInfo node;
        final String name, kind;
        final Rect bounds = new Rect();
        final boolean checked;
        final int inputType;
        final EnumSet<PhoneAction> actions = EnumSet.noneOf(PhoneAction.class);

        Control(AccessibilityNodeInfo n, String text) {
            node = n;
            name = text;
            kind = String.valueOf(n.getClassName());
            inputType = n.getInputType();
            checked = n.isChecked();
            n.getBoundsInScreen(bounds);
            if (n.isEditable()) {
                if (!text.isEmpty()) actions.add(PhoneAction.SEARCH);
                return;
            }
            List<AccessibilityNodeInfo.AccessibilityAction> allowed = n.getActionList();
            if (!name.isEmpty() && n.isClickable() && allowed.contains(AccessibilityNodeInfo.AccessibilityAction.ACTION_CLICK))
                actions.add(PhoneAction.TAP);
            if (!name.isEmpty() && n.isLongClickable() && allowed.contains(AccessibilityNodeInfo.AccessibilityAction.ACTION_LONG_CLICK))
                actions.add(PhoneAction.HOLD);
            if (n.isScrollable()) {
                if (allowed.contains(AccessibilityNodeInfo.AccessibilityAction.ACTION_SCROLL_FORWARD))
                    actions.add(PhoneAction.FORWARD);
                if (allowed.contains(AccessibilityNodeInfo.AccessibilityAction.ACTION_SCROLL_BACKWARD))
                    actions.add(PhoneAction.BACKWARD);
            }
        }

        String summary(int index) {
            StringBuilder row = new StringBuilder().append(index).append(" [");
            for (PhoneAction action : actions) {
                if (row.charAt(row.length() - 1) != '[') row.append(',');
                row.append(action.name.substring("phone_".length()));
            }
            return row.append("] ").append(name).toString();
        }

        boolean same(Control next) {
            return node.equals(next.node) && name.equals(next.name) && kind.equals(next.kind)
                && bounds.equals(next.bounds) && actions.equals(next.actions)
                && inputType == next.inputType && checked == next.checked;
        }

        boolean ready(String pkg, int window, PhoneAction action) {
            if (!actions.contains(action) || !node.refresh() || !node.isEnabled()
                || !node.isVisibleToUser() || sensitive(node) || node.isEditable() != (action == PhoneAction.SEARCH)
                || !pkg.contentEquals(String.valueOf(node.getPackageName())) || node.getWindowId() != window) return false;
            return same(new Control(node, node.isEditable() ? emptySearch(node) : extractLabel(node)));
        }

        boolean perform(PhoneAction.Request request) {
            switch (request.op) {
                case TAP: return node.performAction(AccessibilityNodeInfo.ACTION_CLICK);
                case HOLD: return node.performAction(AccessibilityNodeInfo.ACTION_LONG_CLICK);
                case FORWARD: return node.performAction(AccessibilityNodeInfo.ACTION_SCROLL_FORWARD);
                case BACKWARD: return node.performAction(AccessibilityNodeInfo.ACTION_SCROLL_BACKWARD);
                case SEARCH:
                    Bundle args = new Bundle();
                    args.putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, request.query);
                    return node.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, args);
                default: return false;
            }
        }
    }

    private static class Screen {
        String pkg, description;
        int window;
        final ArrayList<Control> controls = new ArrayList<>();
    }

    private Screen last;
    private volatile String inspectionError;
    private Screen unavailable(String code) { inspectionError = code; return null; }

    private Screen screen(long ticket) {
        for (int attempt = 0; attempt < 3 && ticket == inspection; attempt++) {
            inspectionError = "[PHONE_STALE] Refresh the app preview.";
            if (attempt != 0) SystemClock.sleep(120);
            try {
                Screen s = inspect(ticket);
                if (s != null || !inspectionError.startsWith("[PHONE_STALE]")) return s;
            } catch (RuntimeException changed) { /* stale accessibility node */ }
        }
        return null;
    }

    private boolean unlocked() {
        return !getSystemService(KeyguardManager.class).isDeviceLocked()
            && getSystemService(PowerManager.class).isInteractive();
    }

    private Screen inspect(long ticket) {
        if (!unlocked()) return unavailable("[PHONE_LOCKED] Unlock the phone first.");
        boolean fresh = Build.VERSION.SDK_INT >= 34 && clearCache();
        AccessibilityNodeInfo root = findActiveAppRoot();
        if (root == null || root.getPackageName() == null) return null;
        Screen s = new Screen();
        s.pkg = root.getPackageName().toString();
        if (s.pkg.equals(getPackageName())) {
            return unavailable("[PHONE_FOREGROUND] Switch to the target app or call phone_apps / phone_open_app.");
        }
        if (PhoneAction.protectedPackage(s.pkg)) {
            return unavailable("[PHONE_PRIVATE] Protected app. Choose a different app.");
        }
        s.window = root.getWindowId();
        ArrayDeque<AccessibilityNodeInfo> nodes = new ArrayDeque<>();
        nodes.add(root);
        StringBuilder list = new StringBuilder();
        int seen = 0;
        final int maxNodes = 3000;
        while (!nodes.isEmpty()) {
            if (ticket != inspection) return null;
            if (++seen > maxNodes) return unavailable("[PHONE_COMPLEX] Too many controls. Open a simpler screen.");
            AccessibilityNodeInfo node = nodes.removeFirst();
            if (!node.isVisibleToUser()) continue;
            if (sensitive(node)) return unavailable("[PHONE_PRIVATE] Sensitive screen. Choose another screen.");
            if (node.isEnabled() && (node.isEditable() || node.isClickable()
                    || node.isLongClickable() || node.isScrollable()) && s.controls.size() < 20) {
                if (!fresh && (!node.refresh() || !node.isEnabled()
                        || sensitive(node) || !node.isVisibleToUser())) return null;
                String name = node.isEditable() ? emptySearch(node) : extractLabel(node);
                if (PhoneAction.privateLabel(name)) return unavailable("[PHONE_PRIVATE] Sensitive controls cannot be shared.");
                if (name.length() <= 55) {
                    Control control = new Control(node, name);
                    if (!control.actions.isEmpty()) {
                        list.append(control.summary(s.controls.size())).append('\n');
                        s.controls.add(control);
                    }
                }
            }
            if (node.isEditable()) continue;
            int childCount = node.getChildCount();
            if (childCount > maxNodes - seen - nodes.size()) {
                return unavailable("[PHONE_COMPLEX] Too many controls. Open a simpler screen.");
            }
            for (int i = 0; i < childCount; i++) {
                if (ticket != inspection) return null;
                AccessibilityNodeInfo c = node.getChild(i);
                if (c != null) nodes.add(c);
            }
        }
        s.description = list.toString();
        return s;
    }

    private void finish(boolean ok, String result) {
        if (target == null) return;
        inspection++;
        reader.getQueue().clear();
        if (!ok) { last = null; viewedApp = null; }
        handler.removeCallbacks(timeout);
        CoreProcess c = target;
        target = null;
        if (!ok && owner != null && result.startsWith("[PHONE_")) {
            String code = result.split(" ", 2)[0];
            String hint;
            switch (code) {
                case "[PHONE_FOREGROUND]": hint = "请先切到目标应用，或让模型直接打开应用"; break;
                case "[PHONE_LOCKED]": hint = "请先解锁手机"; break;
                case "[PHONE_PRIVATE]": hint = "当前页面涉及隐私，无法操作"; break;
                case "[PHONE_COMPLEX]": hint = "当前页面控件过多"; break;
                default: hint = "请重新预览并选择可用操作";
            }
            owner.toast(tr(code + " " + hint, result));
            LiveIsland.step(owner, currentApp, tr("提示", "Notice"), tr(hint, code), LiveIsland.Tone.ERROR, false);
        }
        c.reply(requestId, ok, result);
        requestId = null;
        activityShort = "";
        activityDetail = "";
        if (ok) syncIsland(false, LiveIsland.Tone.ACTIVE);
        drawOrb();
    }

    private void ask(CoreProcess core, Object id, JSONObject p) {
        target = core;
        requestId = id;
        handler.postDelayed(timeout, 60000);
        PhoneAction.Request request = PhoneAction.parse(p.optString("tool"), p.opt("arguments"));
        if (request == null) { finish(false, "[PHONE_ACTION] Unsupported phone action."); return; }
        if (request.op == PhoneAction.VIEW) last = null;
        activityShort = shortTitle(request.op);
        activityDetail = detailTitle(request.op);
        syncIsland(true, LiveIsland.Tone.ACTIVE);
        drawOrb();

        if (request.op == PhoneAction.APPS) {
            inspectAsync(ticket -> listApps(ticket, request.query));
            return;
        }
        if (request.op == PhoneAction.OPEN_APP) {
            inspectAsync(ticket -> openApp(ticket, request.query));
            return;
        }
        if (request.op == PhoneAction.HOME) {
            inspectAsync(this::goHome);
            return;
        }
        preview(request);
    }

    private String shortTitle(PhoneAction op) {
        switch (op) {
            case VIEW: return tr("识屏", "View");
            case TAP: return tr("点击", "Tap");
            case HOLD: return tr("长按", "Hold");
            case SEARCH: return tr("搜索", "Search");
            case FORWARD:
            case BACKWARD: return tr("滚动", "Scroll");
            case BACK: return tr("返回", "Back");
            case HOME: return tr("桌面", "Home");
            case APPS: return tr("应用", "Apps");
            case OPEN_APP: return tr("打开", "Open");
            default: return tr("执行", "Run");
        }
    }

    private String detailTitle(PhoneAction op) {
        switch (op) {
            case VIEW: return tr("正在读取当前屏幕控件", "Inspecting visible controls");
            case TAP: return tr("正在点击目标控件", "Tapping control");
            case HOLD: return tr("正在长按目标控件", "Long pressing control");
            case SEARCH: return tr("正在填入搜索框", "Filling search field");
            case FORWARD: return tr("正在向前滚动页面", "Scrolling forward");
            case BACKWARD: return tr("正在反向滚动页面", "Scrolling backward");
            case BACK: return tr("正在执行返回", "Navigating back");
            case HOME: return tr("正在返回桌面", "Returning to home screen");
            case APPS: return tr("正在查找已安装应用", "Listing installed apps");
            case OPEN_APP: return tr("正在打开目标应用", "Launching app");
            default: return tr("正在执行操作", "Running action");
        }
    }

    private void listApps(long ticket, String query) {
        if (!unlocked()) { complete(ticket, false, "[PHONE_LOCKED] Unlock the phone first."); return; }
        PackageManager pm = getPackageManager();
        Intent main = new Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER);
        List<ResolveInfo> resolved = pm.queryIntentActivities(main, 0);
        String needle = query == null ? "" : query.toLowerCase(Locale.ROOT);
        TreeMap<String, String> unique = new TreeMap<>(String.CASE_INSENSITIVE_ORDER);
        String selfPkg = getPackageName();
        for (ResolveInfo ri : resolved) {
            if (ticket != inspection) return;
            if (ri == null || ri.activityInfo == null) continue;
            String pkg = ri.activityInfo.packageName;
            if (pkg == null || pkg.equals(selfPkg) || PhoneAction.protectedPackage(pkg)) continue;
            String name = PhoneAction.label(ri.loadLabel(pm));
            if (name.isEmpty() || PhoneAction.privateLabel(name)) continue;
            if (!needle.isEmpty()
                    && !name.toLowerCase(Locale.ROOT).contains(needle)
                    && !pkg.toLowerCase(Locale.ROOT).contains(needle)) continue;
            unique.putIfAbsent(name + "\u0000" + pkg, name + " (" + pkg + ")");
        }
        StringBuilder out = new StringBuilder();
        int count = 0;
        for (String line : unique.values()) {
            if (count++ >= 80) break;
            out.append(line).append('\n');
        }
        if (count == 0) {
            complete(ticket, true, needle.isEmpty()
                ? "No launchable non-sensitive apps found."
                : "No launchable non-sensitive apps matched '" + query + "'.");
            return;
        }
        complete(ticket, true, out.toString());
    }

    private void openApp(long ticket, String pkg) {
        if (!unlocked()) { complete(ticket, false, "[PHONE_LOCKED] Unlock the phone first."); return; }
        if (pkg.equals(getPackageName()) || PhoneAction.protectedPackage(pkg)) {
            complete(ticket, false, "[PHONE_PRIVATE] Protected app. Choose a different app.");
            return;
        }
        PackageManager pm = getPackageManager();
        Intent launch = pm.getLaunchIntentForPackage(pkg);
        if (launch == null) {
            complete(ticket, false, "[PHONE_ACTION] App not found or not launchable: " + pkg);
            return;
        }
        String label = appNameFor(pkg);
        launch.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_RESET_TASK_IF_NEEDED);
        boolean launched = launchIntent(launch);
        if (!launched) {
            complete(ticket, false, "[PHONE_ACTION] Could not launch " + pkg);
            return;
        }
        // Wait briefly until the launched app takes the foreground so the next phone_view succeeds immediately.
        String selfPkg = getPackageName();
        for (int wait = 0; wait < 10 && ticket == inspection; wait++) {
            SystemClock.sleep(150);
            AccessibilityNodeInfo root = findActiveAppRoot();
            if (root != null && root.getPackageName() != null && !selfPkg.equals(root.getPackageName().toString())) {
                break;
            }
        }
        if (ticket != inspection) return;
        deliver(ticket, () -> {
            last = null;
            viewedApp = null;
            currentApp = label;
            finish(true, "[PHONE_ACTION] Opened " + label + " (" + pkg + "). Call phone_view to inspect its screen.");
        });
    }

    private boolean launchIntent(Intent launch) {
        CoreHost host = owner;
        if (host != null && host.canAdvance()) {
            java.util.concurrent.atomic.AtomicBoolean ok = new java.util.concurrent.atomic.AtomicBoolean(false);
            CountDownLatch latch = new CountDownLatch(1);
            handler.post(() -> {
                try {
                    if (host.canAdvance()) {
                        host.startActivity(launch);
                        ok.set(true);
                    }
                } catch (RuntimeException ignored) {
                } finally {
                    latch.countDown();
                }
            });
            try { latch.await(1500, TimeUnit.MILLISECONDS); } catch (InterruptedException ignored) {}
            if (ok.get()) return true;
        }
        try {
            if (Build.VERSION.SDK_INT >= 34) {
                android.app.ActivityOptions opts = android.app.ActivityOptions.makeBasic();
                opts.setPendingIntentBackgroundActivityStartMode(
                    android.app.ActivityOptions.MODE_BACKGROUND_ACTIVITY_START_ALLOWED);
                android.app.PendingIntent pi = android.app.PendingIntent.getActivity(
                    this, 4711, launch,
                    android.app.PendingIntent.FLAG_UPDATE_CURRENT | android.app.PendingIntent.FLAG_IMMUTABLE);
                pi.send(this, 0, null, null, null, null, opts.toBundle());
                return true;
            }
        } catch (Exception ignored) { /* fall back to direct service startActivity */ }
        try {
            startActivity(launch);
            return true;
        } catch (RuntimeException failed) {
            return false;
        }
    }

    private void goHome(long ticket) {
        if (!unlocked()) { complete(ticket, false, "[PHONE_LOCKED] Unlock the phone first."); return; }
        boolean ok = performGlobalAction(GLOBAL_ACTION_HOME);
        if (ok) SystemClock.sleep(350);
        if (ticket != inspection) return;
        deliver(ticket, () -> {
            last = null;
            viewedApp = null;
            currentApp = tr("桌面", "Home");
            finish(ok, "[PHONE_ACTION] " + (ok
                ? "Returned to home screen. Call phone_view or phone_apps."
                : "Home action unavailable."));
        });
    }

    private void preview(PhoneAction.Request request) {
        inspectAsync(ticket -> {
            Screen s = screen(ticket);
            deliver(ticket, () -> present(request, s));
        });
    }

    private void present(PhoneAction.Request request, Screen s) {
        PhoneAction op = request.op;
        int index = request.index;
        boolean view = op == PhoneAction.VIEW;
        if (s == null && view && inspectionError.startsWith("[PHONE_FOREGROUND]")) {
            activityShort = tr("切应用", "Switch");
            activityDetail = tr("请切到目标应用", "Switch to target app");
            syncIsland(false, LiveIsland.Tone.WAIT);
            long ticket = inspection;
            handler.postDelayed(() -> { if (ticket == inspection && target != null) preview(request); }, 450);
            return;
        }
        if (s == null) { finish(false, inspectionError); return; }
        currentApp = appNameFor(s.pkg);
        if (view) {
            last = s;
            viewedApp = s.pkg;
            finish(true, s.pkg + " (" + currentApp + ")\n" + s.description);
            return;
        }
        if (op.indexed()) {
            if (last == null || !s.pkg.equals(viewedApp) || !s.pkg.equals(last.pkg) || s.window != last.window) {
                finish(false, "[PHONE_STALE] Request phone_view again before this action.");
                return;
            }
            if (index < 0 || index >= last.controls.size() || !last.controls.get(index).actions.contains(op)) {
                finish(false, "[PHONE_ACTION] Use a supported action and index from phone_view.");
                return;
            }
        }
        activityShort = shortTitle(op);
        activityDetail = detailTitle(op);
        syncIsland(false, LiveIsland.Tone.ACTIVE);
        inspectAsync(ticket -> perform(ticket, request, s));
    }

    // Refresh and dispatch can also block on the foreground app. Do not
    // hold the service looper while it responds. A stop, screen rotation,
    // task change or timeout invalidates both the operation and its reply.
    private void perform(long ticket, PhoneAction.Request request, Screen reviewed) {
        PhoneAction op = request.op;
        if (op == PhoneAction.VIEW) {
            Screen now = screen(ticket);
            if (inspection != ticket) return;
            if (now == null) { complete(ticket, false, inspectionError); return; }
            String label = appNameFor(now.pkg);
            deliver(ticket, () -> {
                last = now;
                viewedApp = now.pkg;
                currentApp = label;
                finish(true, now.pkg + " (" + label + ")\n" + now.description);
            });
            return;
        }

        if (!unlocked()) { complete(ticket, false, "[PHONE_LOCKED] Unlock the phone first."); return; }
        AccessibilityNodeInfo root = findActiveAppRoot();
        if (root == null || root.getPackageName() == null) {
            complete(ticket, false, "Screen changed");
            return;
        }
        String livePkg = root.getPackageName().toString();
        if (livePkg.equals(getPackageName()) || PhoneAction.protectedPackage(livePkg)) {
            complete(ticket, false, "[PHONE_PRIVATE] Protected app. Choose a different app.");
            return;
        }

        if (op == PhoneAction.BACK) {
            if (inspection != ticket) return;
            boolean ok = performGlobalAction(GLOBAL_ACTION_BACK);
            deliver(ticket, () -> {
                last = null;
                viewedApp = null;
                finish(ok, "[PHONE_ACTION] " + (ok
                    ? "Done. Request phone_view before another action."
                    : "Action unavailable. Request phone_view to refresh."));
            });
            return;
        }

        Screen snapshot = last;
        if (snapshot == null || !livePkg.equals(snapshot.pkg) || root.getWindowId() != snapshot.window
                || request.index < 0 || request.index >= snapshot.controls.size()) {
            complete(ticket, false, "[PHONE_STALE] Request phone_view again before this action.");
            return;
        }
        Control control = snapshot.controls.get(request.index);
        if (!control.ready(livePkg, root.getWindowId(), op)) {
            complete(ticket, false, "Control changed. Request phone_view to refresh.");
            return;
        }
        if (inspection != ticket) return;
        boolean ok = control.perform(request);
        deliver(ticket, () -> {
            last = null;
            viewedApp = null;
            finish(ok, "[PHONE_ACTION] " + (ok
                ? "Done. Request phone_view before another action."
                : "Action unavailable. Request phone_view to refresh."));
        });
    }
}
