package icu.demacia1314.codex;

import android.animation.ValueAnimator;
import android.app.Dialog;
import android.app.NativeActivity;
import android.content.res.ColorStateList;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.ColorFilter;
import android.graphics.Paint;
import android.graphics.PixelFormat;
import android.graphics.Rect;
import android.graphics.Typeface;
import android.graphics.drawable.ColorDrawable;
import android.graphics.drawable.Drawable;
import android.graphics.drawable.RippleDrawable;
import android.os.Build;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;
import android.text.Editable;
import android.text.InputType;
import android.text.TextUtils;
import android.text.TextWatcher;
import android.text.method.PasswordTransformationMethod;
import android.util.Base64;
import android.view.Gravity;
import android.view.KeyEvent;
import android.view.View;
import android.view.Window;
import android.view.WindowInsets;
import android.view.WindowInsetsAnimation;
import android.view.WindowInsetsController;
import android.view.WindowManager;
import android.view.animation.DecelerateInterpolator;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputMethodManager;
import android.widget.Button;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.ImageButton;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.nio.charset.StandardCharsets;
import java.security.KeyStore;
import java.util.List;
import java.util.concurrent.atomic.AtomicReference;
import javax.crypto.Cipher;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import javax.crypto.spec.GCMParameterSpec;
import org.json.JSONArray;

import static android.view.ViewGroup.LayoutParams.MATCH_PARENT;
import static android.view.ViewGroup.LayoutParams.WRAP_CONTENT;

// Platform bridge only. Rust owns the screen, network, state machine and authorization.
public final class LinkActivity extends NativeActivity {
    static { System.loadLibrary("codex_pocket"); }
    static native void signal(int event);
    private static final int BACK = 1, RESUME = 2, EDIT_CLOSED = 4, INSETS = 8, INLINE_CHANGED = 32;
    private static final int BASE = 0xff090c10, PANEL = 0xff11171d, EDGE = 0xff2a393f,
        MINT = 0xff32e7a1, FOCUS = 0xff28a87d, TEXT = 0xffedf5f4, MUTED = 0xff9eafaf;
    private volatile String safeArea = "";
    private EditorDialog editor;
    private final Rect systemArea = new Rect();
    private int keyboardInset;
    private InlineEdit inline;
    private final CaptureBridge capture = new CaptureBridge(this);
    private final AtomicReference<String> inlineResult = new AtomicReference<>("");

    private static void styleBars(Window window, boolean isDialog) {
        window.clearFlags(WindowManager.LayoutParams.FLAG_FULLSCREEN);
        window.addFlags(WindowManager.LayoutParams.FLAG_DRAWS_SYSTEM_BAR_BACKGROUNDS);
        boolean edgeToEdge = !isDialog || Build.VERSION.SDK_INT >= 30;
        window.setStatusBarColor(edgeToEdge ? Color.TRANSPARENT : BASE);
        window.setNavigationBarColor(edgeToEdge ? Color.TRANSPARENT : BASE);
        if (Build.VERSION.SDK_INT >= 29) {
            window.setNavigationBarContrastEnforced(false);
            window.setStatusBarContrastEnforced(false);
        }
        if (Build.VERSION.SDK_INT >= 30) {
            window.setDecorFitsSystemWindows(false);
            WindowInsetsController c = window.getInsetsController();
            if (c != null) {
                c.setSystemBarsAppearance(0, WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS
                    | WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS);
            }
        } else if (!isDialog) {
            // Before API 30 let Android resize the dialog itself for the IME.
            window.getDecorView().setSystemUiVisibility(View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN
                | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION | View.SYSTEM_UI_FLAG_LAYOUT_STABLE);
        }
    }

    private static Rect safeBounds(WindowInsets insets) {
        if (Build.VERSION.SDK_INT >= 30) {
            android.graphics.Insets stable = insets.getInsetsIgnoringVisibility(
                WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout());
            return new Rect(stable.left, stable.top, stable.right, stable.bottom);
        }
        Rect stable = new Rect(insets.getStableInsetLeft(), insets.getStableInsetTop(),
            insets.getStableInsetRight(), insets.getStableInsetBottom());
        if (Build.VERSION.SDK_INT >= 28 && insets.getDisplayCutout() != null) {
            android.view.DisplayCutout cutout = insets.getDisplayCutout();
            stable.left = Math.max(stable.left, cutout.getSafeInsetLeft());
            stable.top = Math.max(stable.top, cutout.getSafeInsetTop());
            stable.right = Math.max(stable.right, cutout.getSafeInsetRight());
            stable.bottom = Math.max(stable.bottom, cutout.getSafeInsetBottom());
        }
        return stable;
    }

    @Override protected void onCreate(android.os.Bundle state) {
        super.onCreate(state);
        // Rust keeps the conversation above the IME. Letting Android also pan
        // or resize the native surface would apply the same insets twice.
        Window window = getWindow();
        styleBars(window, false);
        window.setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_NOTHING);
        View decor = window.getDecorView();
        decor.setOnApplyWindowInsetsListener((v, insets) -> {
            systemArea.set(safeBounds(insets));
            if (inline != null) inline.readKeyboard();
            reportInsets();
            return v.onApplyWindowInsets(insets);
        });
        decor.requestApplyInsets();
        if (Build.VERSION.SDK_INT >= 33) {
            getOnBackInvokedDispatcher().registerOnBackInvokedCallback(
                android.window.OnBackInvokedDispatcher.PRIORITY_DEFAULT, this::goBack);
        }
    }
    private void goBack() {
        if (editor != null) editor.cancel();
        else if (inline != null) closeInline(true);
        else signal(BACK);
    }
    @Override public void onBackPressed() { goBack(); }
    @Override public boolean dispatchKeyEvent(KeyEvent event) {
        if (event.getKeyCode() == KeyEvent.KEYCODE_BACK && Build.VERSION.SDK_INT < 33) {
            if (event.getAction() == KeyEvent.ACTION_UP && !event.isCanceled()) goBack();
            return true;
        }
        return super.dispatchKeyEvent(event);
    }
    private static final int INSTALL_ACCESS = 484;
    private String requestedVersion;
    void requestInstallAccess(String version) {
        runOnUiThread(() -> {
            requestedVersion = version;
            try {
                startActivityForResult(new android.content.Intent(
                        android.provider.Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
                        android.net.Uri.parse("package:" + getPackageName())), INSTALL_ACCESS);
            } catch (RuntimeException ex) {
                requestedVersion = null;
                UpdateInstaller.denied(this);
            }
        });
    }
    @Override protected void onActivityResult(int code, int resultCode, android.content.Intent data) {
        super.onActivityResult(code, resultCode, data);
        if (capture.result(code, resultCode, data)) return;
        if (code != INSTALL_ACCESS || requestedVersion == null) return;
        String version = requestedVersion;
        requestedVersion = null;
        if (getPackageManager().canRequestPackageInstalls()) UpdateInstaller.start(this, version);
        else UpdateInstaller.denied(this);
    }
    @Override public void onRequestPermissionsResult(int code, String[] permissions, int[] results) {
        super.onRequestPermissionsResult(code, permissions, results);
        capture.permission(code, results);
    }
    @Override protected void onResume() {
        super.onResume();
        capture.resume();
        signal(RESUME);
    }
    @Override protected void onPause() {
        if (editor != null) editor.hideSecret();
        closeInline(true);
        capture.pause();
        super.onPause();
    }
    @Override protected void onDestroy() {
        if (editor != null) editor.dismiss();
        closeInline(false);
        capture.destroy();
        super.onDestroy();
    }
    private static final String ALIAS = "codex.link.1";
    private final AtomicReference<String> result = new AtomicReference<>("");
    private SecretKey key() throws Exception {
        KeyStore store = KeyStore.getInstance("AndroidKeyStore");
        store.load(null);
        if (store.containsAlias(ALIAS)) return (SecretKey)store.getKey(ALIAS,null);
        KeyGenerator g = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore");
        g.init(new KeyGenParameterSpec.Builder(ALIAS,KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT)
            .setKeySize(256).setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE).build());
        return g.generateKey();
    }

    private int dp(int value) {
        return Math.round(value * getResources().getDisplayMetrics().density);
    }

    private static boolean chinese() {
        return java.util.Locale.getDefault().getLanguage().equals("zh");
    }

    // Draw the corners on whole physical pixels, even at fractional screen density.
    private final class Surface extends Drawable {
        private final Paint paint = new Paint();
        private final int fill, border;
        private final int step = Math.max(1, dp(2)), stroke = Math.max(1, dp(1));
        Surface(int fill, int border) {
            this.fill = fill;
            this.border = border;
        }
        private void layer(Canvas canvas, int inset, int color) {
            Rect b = getBounds();
            int l = b.left + inset, t = b.top + inset, r = b.right - inset, end = b.bottom - inset;
            paint.setColor(color);
            canvas.drawRect(l + 2 * step, t, r - 2 * step, end, paint);
            canvas.drawRect(l + step, t + step, r - step, end - step, paint);
            canvas.drawRect(l, t + 2 * step, r, end - 2 * step, paint);
        }
        @Override public void draw(Canvas canvas) {
            layer(canvas, 0, border);
            layer(canvas, stroke, fill);
        }
        @Override public void setAlpha(int alpha) { paint.setAlpha(alpha); }
        @Override public void setColorFilter(ColorFilter filter) { paint.setColorFilter(filter); }
        @Override public int getOpacity() { return PixelFormat.TRANSLUCENT; }
    }

    private Drawable pressable(int fill, int border) {
        return new RippleDrawable(ColorStateList.valueOf(0x4028a87d),
            new Surface(fill, border), new Surface(Color.WHITE, Color.WHITE));
    }

    // Ten-column sprites for the platform controls. Field order matches Link::field.
    private static final int[][] ICONS = {
        {120,132,132,132,120,0,252,258,513,513},       // profile
        {120,132,132,132,510,258,306,306,258,510},     // lock
        {0,1023,513,585,258,258,585,513,1023,0},        // invite
        {252,132,180,132,132,132,132,180,132,252},     // phone
        {224,272,272,224,0,484,532,543,516,4},        // friend
        {6,13,26,52,104,208,416,448,0,1023},           // message
        {0,0,120,396,561,561,396,120,0,0},             // reveal
        {768,384,216,358,561,537,396,102,3,0}         // conceal
    };

    private final class Glyph extends Drawable {
        private final Paint paint = new Paint();
        private final int[] rows;
        Glyph(int icon, int color) {
            rows = ICONS[icon];
            paint.setColor(color);
        }
        @Override public void draw(Canvas canvas) {
            Rect b = getBounds();
            int p = Math.max(1, Math.round(Math.min(b.width(), b.height()) / 10f));
            int x = b.centerX() - p * 5, y = b.centerY() - p * 5;
            for (int bits : rows) {
                for (int i = 0; i < 10; i++) {
                    if ((bits & (512 >> i)) != 0) {
                        canvas.drawRect(x + i * p, y, x + (i + 1) * p, y + p, paint);
                    }
                }
                y += p;
            }
        }
        @Override public int getIntrinsicHeight() { return dp(20); }
        @Override public int getIntrinsicWidth() { return dp(20); }
        @Override public void setAlpha(int alpha) { paint.setAlpha(alpha); }
        @Override public void setColorFilter(ColorFilter filter) { paint.setColorFilter(filter); }
        @Override public int getOpacity() { return PixelFormat.TRANSLUCENT; }
    }

    private void reportInsets() {
        String next = "[" + systemArea.left + "," + systemArea.top + "," + systemArea.right
            + "," + systemArea.bottom + "," + keyboardInset + "]";
        if (!next.equals(safeArea)) {
            safeArea = next;
            signal(INSETS);
        }
    }

    // NativeActivity consumes MotionEvents in its input queue before a normal
    // child View could receive cursor drags. An attached, non-modal text view
    // has its own input channel covering just the Rust composer rectangle.
    // The send button, history and navigation remain on the native surface.
    private final class InlineEdit extends EditText {
        final long generation;
        final WindowManager.LayoutParams frame;
        private boolean requested;
        private int reportedHeight = -1;
        private int outline;
        private final Runnable onHidden = () -> {
            if (this == inline && keyboardInset == 0) closeInline(true);
        };
        private final android.view.ViewTreeObserver.OnGlobalLayoutListener layout = this::readKeyboard;

        InlineEdit(long id, JSONArray bounds, String text, String hint) {
            super(LinkActivity.this);
            generation = id;
            frame = new WindowManager.LayoutParams(
                WindowManager.LayoutParams.TYPE_APPLICATION_PANEL,
                WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL
                    | WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN
                    | WindowManager.LayoutParams.FLAG_SPLIT_TOUCH,
                PixelFormat.TRANSLUCENT);
            frame.token = getWindow().getDecorView().getWindowToken();
            frame.gravity = Gravity.TOP | Gravity.LEFT;
            frame.softInputMode = WindowManager.LayoutParams.SOFT_INPUT_ADJUST_NOTHING;
            frame.setTitle("Link message");
            if (Build.VERSION.SDK_INT >= 30) {
                frame.setFitInsetsTypes(0);
                frame.layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS;
            }
            move(bounds);
            setPadding(dp(12), dp(9), dp(12), dp(9));
            setTextSize(16);
            setTextColor(TEXT);
            setHintTextColor(MUTED);
            setHint(hint);
            setSingleLine(false);
            setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_MULTI_LINE);
            setImeOptions(EditorInfo.IME_FLAG_NO_EXTRACT_UI | EditorInfo.IME_FLAG_NO_FULLSCREEN
                | EditorInfo.IME_FLAG_NO_ENTER_ACTION | EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING);
            setGravity(Gravity.START | Gravity.CENTER_VERTICAL);
            setHorizontallyScrolling(false);
            setVerticalScrollBarEnabled(true);
            setSaveEnabled(false);
            setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_NO_EXCLUDE_DESCENDANTS);
            setText(text);
            setSelection(length());
            addTextChangedListener(new TextWatcher() {
                @Override public void beforeTextChanged(CharSequence s, int start, int count, int after) {}
                @Override public void onTextChanged(CharSequence s, int start, int before, int count) {}
                @Override public void afterTextChanged(Editable text) { publish(false); }
            });
            setOnApplyWindowInsetsListener((v, insets) -> {
                readKeyboard();
                return v.onApplyWindowInsets(insets);
            });
        }
        void move(JSONArray bounds) {
            int color = bounds.optInt(4);
            if (color == 0) color = FOCUS;
            if (color != outline) {
                outline = color;
                setBackground(new Surface(PANEL, color));
                setHighlightColor(0x60000000 | (color & 0x00ffffff));
            }
            frame.x = bounds.optInt(0);
            frame.y = bounds.optInt(1);
            frame.width = bounds.optInt(2);
            frame.height = bounds.optInt(3);
            if (isAttachedToWindow()) getWindowManager().updateViewLayout(this, frame);
        }
        @Override public void onWindowFocusChanged(boolean focus) {
            super.onWindowFocusChanged(focus);
            if (focus && !requested) {
                requested = true;
                requestFocus();
                post(() -> {
                    if (inline == this && hasFocus()) {
                        getSystemService(InputMethodManager.class).showSoftInput(this, InputMethodManager.SHOW_IMPLICIT);
                    }
                });
            }
        }
        @Override public boolean dispatchKeyEventPreIme(KeyEvent event) {
            if (event.getKeyCode() == KeyEvent.KEYCODE_BACK || event.getKeyCode() == KeyEvent.KEYCODE_ESCAPE) {
                if (event.getAction() == KeyEvent.ACTION_UP && !event.isCanceled()) {
                    post(() -> { if (inline == this) closeInline(true); });
                }
                return true;
            }
            return super.dispatchKeyEventPreIme(event);
        }
        @Override protected void onAttachedToWindow() {
            super.onAttachedToWindow();
            getViewTreeObserver().addOnGlobalLayoutListener(layout);
            if (Build.VERSION.SDK_INT >= 33 && findOnBackInvokedDispatcher() != null) {
                findOnBackInvokedDispatcher().registerOnBackInvokedCallback(
                    android.window.OnBackInvokedDispatcher.PRIORITY_DEFAULT, LinkActivity.this::goBack);
            }
        }
        @Override protected void onDetachedFromWindow() {
            removeCallbacks(onHidden);
            getViewTreeObserver().removeOnGlobalLayoutListener(layout);
            super.onDetachedFromWindow();
        }
        void readKeyboard() {
            if (inline != this || !isAttachedToWindow()) return;
            int height;
            if (Build.VERSION.SDK_INT >= 30) {
                // Child WindowInsets are relative to the edit rectangle; use
                // the activity's window metrics to obtain the entire IME height.
                height = getWindowManager().getCurrentWindowMetrics().getWindowInsets()
                    .getInsets(WindowInsets.Type.ime()).bottom;
            } else {
                Rect frame = new Rect();
                getWindowVisibleDisplayFrame(frame);
                int bottom = getWindow().getDecorView().getHeight() - frame.bottom;
                height = bottom > systemArea.bottom + dp(56) ? bottom : 0;
            }
            if (height == keyboardInset) return;
            removeCallbacks(onHidden);
            if (height == 0) postDelayed(onHidden, 130);
            keyboardInset = height;
            reportInsets();
        }
        private int contentHeight() {
            int lines = getLayout() == null ? getLineHeight() : getLayout().getHeight();
            return Math.min(dp(150), lines + getCompoundPaddingTop() + getCompoundPaddingBottom());
        }
        @Override protected void onLayout(boolean changed, int x, int y, int w, int h) {
            super.onLayout(changed,x,y,w,h);
            if (reportedHeight != contentHeight()) publish(false);
        }
        void publish(boolean closed) {
            if (inline != this) return;
            reportedHeight = contentHeight();
            inlineResult.set(new JSONArray().put(generation).put(getText().toString())
                .put(reportedHeight).put(closed).toString());
            signal(INLINE_CHANGED);
        }
    }

    private void closeInline(boolean save) {
        InlineEdit field = inline;
        if (field == null) return;
        if (save) field.publish(true);
        inline = null;
        if (field.isAttachedToWindow()) {
            getSystemService(InputMethodManager.class).hideSoftInputFromWindow(field.getWindowToken(), 0);
            getWindowManager().removeViewImmediate(field);
        }
        keyboardInset = 0;
        reportInsets();
    }
    private void bindInline(JSONArray args, boolean opening) {
        long id = args.optLong(0);
        if (!opening) {
            if (inline != null && inline.generation == id) inline.move(args.optJSONArray(1));
            return;
        }
        closeInline(false);
        if (!isFinishing() && !isDestroyed()) {
            try {
                inline = new InlineEdit(id, args.optJSONArray(1), args.optString(2), args.optString(3));
                getWindowManager().addView(inline, inline.frame);
                inline.requestFocus();
                return;
            } catch (WindowManager.BadTokenException | IllegalStateException e) {
                inline = null;
            }
        }
        inlineResult.set(new JSONArray().put(id).put(args.optString(2)).put(0).put(true).toString());
        signal(INLINE_CHANGED);
    }

    private final class EditorDialog extends Dialog {
        private final boolean secret, multi;
        private final String initial;
        private final EditText input;
        private final ImageButton eye;
        private boolean revealed, keyboardRequested;
        private final FrameLayout backdrop;
        private final LinearLayout heading, field, actions;
        private final Sheet panel;

        EditorDialog(JSONArray args) {
            super(LinkActivity.this, android.R.style.Theme_Material_NoActionBar);
            String label = args.optString(0);
            initial = args.optString(1);
            secret = args.optBoolean(2);
            multi = args.optBoolean(3);
            int id = args.optInt(4, multi ? 5 : secret ? 1 : 0);
            boolean zh = chinese();

            Window window = getWindow();
            window.setBackgroundDrawable(new ColorDrawable(Color.TRANSPARENT));
            window.setWindowAnimations(0);
            window.addFlags(WindowManager.LayoutParams.FLAG_DIM_BEHIND);
            window.setDimAmount(.62f);
            if (secret) window.addFlags(WindowManager.LayoutParams.FLAG_SECURE);
            window.setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_STATE_ALWAYS_VISIBLE |
                (Build.VERSION.SDK_INT >= 30 ? WindowManager.LayoutParams.SOFT_INPUT_ADJUST_NOTHING
                                             : WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE));
            backdrop = new FrameLayout(getContext());
            backdrop.setClipToPadding(false);
            heading = new LinearLayout(getContext());
            heading.setGravity(Gravity.CENTER_VERTICAL);
            ImageView icon = new ImageView(getContext());
            icon.setScaleType(ImageView.ScaleType.CENTER);
            icon.setImageDrawable(new Glyph(id >= 0 && id <= 5 ? id : 5, id == 2 ? 0xffffca61 : MINT));
            heading.addView(icon, dp(22), dp(22));
            TextView caption = new TextView(getContext());
            caption.setTextColor(TEXT);
            caption.setTextSize(17);
            caption.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
            caption.setSingleLine(true);
            caption.setEllipsize(TextUtils.TruncateAt.END);
            caption.setPadding(dp(10), 0, dp(8), 0);
            String[] parts = label.split(" · ", 2);
            caption.setText(multi ? (zh ? "编辑消息" : "Message") : parts[0]);
            heading.addView(caption, new LinearLayout.LayoutParams(0, WRAP_CONTENT, 1));
            TextView counter = new TextView(getContext());
            counter.setTextSize(13);
            counter.setTextColor(MUTED);
            counter.setTypeface(Typeface.MONOSPACE);
            heading.addView(counter);

            field = new LinearLayout(getContext());
            field.setBackground(new Surface(BASE, FOCUS));
            field.setGravity(Gravity.CENTER_VERTICAL);
            input = new EditText(getContext());
            input.setBackground(null);
            input.setId(View.generateViewId());
            caption.setLabelFor(input.getId());
            input.setTextColor(TEXT);
            input.setHintTextColor(MUTED);
            input.setHighlightColor(0x604ceca7);
            input.setTextSize(17);
            input.setHint(parts.length == 2 ? parts[1] : label);
            input.setPadding(dp(13), dp(9), dp(10), dp(9));
            input.setMinHeight(dp(50));
            input.setSingleLine(!multi);
            input.setGravity(Gravity.CENTER_VERTICAL | Gravity.START);
            input.setVerticalScrollBarEnabled(multi);
            int flags = secret ? InputType.TYPE_TEXT_VARIATION_PASSWORD :
                (multi ? InputType.TYPE_TEXT_FLAG_MULTI_LINE : InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
            input.setInputType(InputType.TYPE_CLASS_TEXT | flags);
            input.setTypeface(Typeface.DEFAULT);
            input.setImeOptions(EditorInfo.IME_FLAG_NO_EXTRACT_UI | EditorInfo.IME_FLAG_NO_FULLSCREEN |
                (multi ? EditorInfo.IME_ACTION_NONE : EditorInfo.IME_ACTION_DONE) |
                (secret ? EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING : 0));
            input.setSaveEnabled(false);
            if (id == 0 || id == 1) input.setAutofillHints(id == 0 ? View.AUTOFILL_HINT_USERNAME : View.AUTOFILL_HINT_PASSWORD);
            else input.setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_NO);
            if (Build.VERSION.SDK_INT >= 29) {
                android.graphics.drawable.GradientDrawable cursor = new android.graphics.drawable.GradientDrawable();
                cursor.setColor(MINT);
                cursor.setSize(dp(2), dp(20));
                input.setTextCursorDrawable(cursor);
            }
            if (multi || id == 0 || id == 4) {
                input.addTextChangedListener(new TextWatcher() {
                    @Override public void beforeTextChanged(CharSequence text, int start, int count, int after) {}
                    @Override public void onTextChanged(CharSequence text, int start, int before, int count) {}
                    @Override public void afterTextChanged(Editable text) {
                        int n = Character.codePointCount(text, 0, text.length());
                        counter.setText(multi ? n + (zh ? " 字" : n == 1 ? " char" : " chars") : n + "/32");
                        counter.setTextColor(!multi && n > 32 ? 0xffff7d93 : MUTED);
                    }
                });
            }
            input.setText(initial);
            input.setSelection(input.length());
            field.addView(input, new LinearLayout.LayoutParams(0, WRAP_CONTENT, 1));
            eye = new ImageButton(getContext());
            if (secret) {
                eye.setScaleType(ImageView.ScaleType.CENTER);
                eye.setBackground(pressable(BASE, BASE));
                eye.setPadding(0, 0, 0, 0);
                eye.setOnClickListener(v -> reveal(!revealed));
                reveal(false);
                LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(dp(48), dp(48));
                params.rightMargin = dp(2);
                field.addView(eye, params);
            }

            actions = new LinearLayout(getContext());
            Button cancel = action(zh ? "取消" : "Cancel", false);
            Button done = action(zh ? "完成" : "Done", true);
            cancel.setOnClickListener(v -> cancel());
            done.setOnClickListener(v -> accept());
            actions.addView(cancel, new LinearLayout.LayoutParams(0, dp(48), 1));
            LinearLayout.LayoutParams primary = new LinearLayout.LayoutParams(0, dp(48), 1);
            primary.leftMargin = dp(10);
            actions.addView(done, primary);
            panel = new Sheet();
            panel.setBackground(new Surface(PANEL, EDGE));
            panel.setClickable(true);
            panel.setGravity(Gravity.CENTER_VERTICAL);
            panel.addView(heading, MATCH_PARENT, WRAP_CONTENT);
            panel.addView(field);
            panel.addView(actions);
            backdrop.addView(panel, new FrameLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT,
                Gravity.BOTTOM | Gravity.CENTER_HORIZONTAL));
            backdrop.setOnClickListener(v -> {
                if (TextUtils.equals(input.getText(), initial)) cancel();
                else getSystemService(InputMethodManager.class).hideSoftInputFromWindow(input.getWindowToken(), 0);
            });
            setContentView(backdrop);
            window.setLayout(MATCH_PARENT, MATCH_PARENT);
            styleBars(window, true);
            if (Build.VERSION.SDK_INT >= 30) followIme();
            if (multi) {
                input.setOnKeyListener((view, code, key) -> {
                    if (!key.isCtrlPressed() || (code != KeyEvent.KEYCODE_ENTER &&
                        code != KeyEvent.KEYCODE_NUMPAD_ENTER)) return false;
                    if (key.getAction() == KeyEvent.ACTION_DOWN && key.getRepeatCount() == 0) accept();
                    return true;
                });
            }
            input.setOnEditorActionListener((view, action, key) -> {
                if (multi) return false;
                if (key == null) {
                    if (action != EditorInfo.IME_ACTION_DONE) return false;
                } else {
                    if (key.getKeyCode() != KeyEvent.KEYCODE_ENTER &&
                        key.getKeyCode() != KeyEvent.KEYCODE_NUMPAD_ENTER) return false;
                    if (key.getAction() != KeyEvent.ACTION_DOWN || key.getRepeatCount() != 0) return true;
                }
                accept();
                return true;
            });
            input.requestFocus();
        }

        private Button action(String text, boolean primary) {
            Button button = new Button(getContext());
            button.setAllCaps(false);
            button.setText(text);
            button.setTextSize(15);
            button.setSingleLine(true);
            button.setAutoSizeTextTypeUniformWithConfiguration(11, 15, 1, android.util.TypedValue.COMPLEX_UNIT_SP);
            button.setTextColor(primary ? BASE : TEXT);
            button.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
            button.setStateListAnimator(null);
            button.setPadding(dp(4), 0, dp(4), 0);
            button.setBackground(primary ? pressable(MINT, MINT) : pressable(0xff192229, EDGE));
            return button;
        }

        // Change layout without detaching the EditText. Selection, composing text
        // and the IME connection survive rotation and compact landscape layouts.
        private final class Sheet extends LinearLayout {
            Sheet() { super(EditorDialog.this.getContext()); }
            @Override protected void onMeasure(int w, int h) {
                int width = Math.min(MeasureSpec.getSize(w), dp(524));
                int height = MeasureSpec.getSize(h);
                boolean compact = height < dp(202);
                boolean inline = compact && (width >= dp(340) || height < dp(126));
                int pad = dp(compact ? 8 : 16);
                setOrientation(inline ? HORIZONTAL : VERTICAL);
                setPadding(pad, pad, pad, pad);
                heading.setVisibility(compact ? GONE : VISIBLE);
                LinearLayout.LayoutParams box = (LinearLayout.LayoutParams) field.getLayoutParams();
                box.width = inline ? 0 : MATCH_PARENT;
                box.weight = inline ? 1 : 0;
                box.height = WRAP_CONTENT;
                box.topMargin = compact ? 0 : dp(13);
                LinearLayout.LayoutParams buttons = (LinearLayout.LayoutParams) actions.getLayoutParams();
                buttons.width = inline ? dp(width >= dp(340) ? 148 : 124) : MATCH_PARENT;
                buttons.height = WRAP_CONTENT;
                buttons.leftMargin = inline ? dp(8) : 0;
                buttons.topMargin = inline ? 0 : dp(compact ? 8 : 13);
                int fieldSpace = height - 2 * pad - (inline ? 0 : dp(48) + buttons.topMargin)
                    - (compact ? 0 : dp(40));
                int lines = multi ? Math.max(1, Math.min(6, (fieldSpace - dp(24)) / input.getLineHeight())) : 1;
                if (input.getMaxLines() != lines) input.setMaxLines(lines);
                int minLines = Math.min(2, lines);
                if (multi && input.getMinLines() != minLines) input.setMinLines(minLines);
                super.onMeasure(MeasureSpec.makeMeasureSpec(width, MeasureSpec.EXACTLY), h);
            }
        }

        private void reveal(boolean visible) {
            int start = input.getSelectionStart(), end = input.getSelectionEnd();
            input.setTransformationMethod(visible ? null : PasswordTransformationMethod.getInstance());
            if (start >= 0 && end >= 0) input.setSelection(start, end);
            eye.setImageDrawable(new Glyph(visible ? 7 : 6, visible ? MINT : MUTED));
            eye.setContentDescription(chinese() ? (visible ? "隐藏内容" : "显示内容")
                : (visible ? "Hide text" : "Show text"));
            revealed = visible;
        }
        void hideSecret() {
            if (revealed) reveal(false);
        }

        private void accept() {
            if (!isShowing()) return;
            result.compareAndSet("", "+" + input.getText());
            dismiss();
        }

        // Layout once at the IME's final bounds and translate during the transition.
        private void followIme() {
            backdrop.setOnApplyWindowInsetsListener((view, insets) -> {
                Rect safe = safeBounds(insets);
                int bottom = Math.max(safe.bottom, insets.getInsets(WindowInsets.Type.ime()).bottom);
                view.setPadding(safe.left + dp(12), safe.top + dp(6), safe.right + dp(12), bottom + dp(8));
                return insets;
            });
            backdrop.setWindowInsetsAnimationCallback(new WindowInsetsAnimation.Callback(
                WindowInsetsAnimation.Callback.DISPATCH_MODE_STOP) {
                @Override public WindowInsets onProgress(WindowInsets insets, List<WindowInsetsAnimation> running) {
                    int bottom = Math.max(safeBounds(insets).bottom, insets.getInsets(WindowInsets.Type.ime()).bottom);
                    panel.setTranslationY(backdrop.getPaddingBottom() - dp(8) - bottom);
                    return insets;
                }
                @Override public void onEnd(WindowInsetsAnimation animation) {
                    panel.setTranslationY(0);
                }
            });
        }

        @Override protected void onStart() {
            super.onStart();
            if (Build.VERSION.SDK_INT < 30) backdrop.setPadding(dp(12), dp(6), dp(12), dp(8));
            if (ValueAnimator.areAnimatorsEnabled()) {
                backdrop.setAlpha(0f);
                backdrop.setTranslationY(dp(14));
                backdrop.animate().alpha(1f).translationY(0).setDuration(185)
                    .setInterpolator(new DecelerateInterpolator(1.6f)).start();
            }
        }

        @Override public void onWindowFocusChanged(boolean focused) {
            super.onWindowFocusChanged(focused);
            if (!focused || keyboardRequested) return;
            keyboardRequested = true;
            input.post(() -> {
                if (isShowing() && input.hasFocus()) {
                    getSystemService(InputMethodManager.class).showSoftInput(input, InputMethodManager.SHOW_IMPLICIT);
                }
            });
        }
    }

    private void edit(JSONArray args) {
        if (editor != null) return;
        if (!isFinishing() && !isDestroyed()) {
            try {
                EditorDialog d = new EditorDialog(args);
                editor = d;
                d.setOnDismissListener(dialog -> {
                    if (editor != d) return;
                    editor = null;
                    result.compareAndSet("", "-");
                    signal(EDIT_CLOSED);
                });
                d.show();
                return;
            } catch (WindowManager.BadTokenException ex) {
                editor = null;
            }
        }
        result.set("-");
        signal(EDIT_CLOSED);
    }

    public String bridge(String op,String data){
        try {
            if (op.equals("updateCache")) return getCacheDir().getAbsolutePath();
            if (op.equals("capturePoll")) return capture.poll();
            if (op.equals("capture")) {
                JSONArray request = new JSONArray(data);
                runOnUiThread(() -> capture.command(request));
                return "ok";
            }
            if (op.equals("checkNow")) return UpdateInstaller.checkNow(this) ? "yes" : "no";
            if (op.equals("installUpdate")) return UpdateInstaller.start(this, data);
            if (op.equals("installResult")) return UpdateInstaller.status.getAndSet("");
            if(op.equals("motion")) return android.animation.ValueAnimator.areAnimatorsEnabled()?"on":"off";
            if(op.equals("locale")) return java.util.Locale.getDefault().getLanguage();
            if (op.equals("copyUser") || op.equals("copyText")) {
                boolean account = op.equals("copyUser");
                android.content.ClipboardManager clipboard = getSystemService(android.content.ClipboardManager.class);
                android.content.ClipData clip = android.content.ClipData.newPlainText("Link", data);
                if (!account && Build.VERSION.SDK_INT >= 33) {
                    // Avoid exposing command arguments in Android's clipboard preview.
                    android.os.PersistableBundle flags = new android.os.PersistableBundle();
                    flags.putBoolean(android.content.ClipDescription.EXTRA_IS_SENSITIVE, true);
                    clip.getDescription().setExtras(flags);
                }
                clipboard.setPrimaryClip(clip);
                if (Build.VERSION.SDK_INT < 33) {
                    boolean zh = java.util.Locale.getDefault().getLanguage().equals("zh");
                    String message = account ? (zh ? "账号已复制" : "Username copied")
                            : (zh ? "文本已复制" : "Text copied");
                    runOnUiThread(() -> android.widget.Toast.makeText(this, message,
                            android.widget.Toast.LENGTH_SHORT).show());
                }
                return "ok";
            }
            if(op.equals("insets")) return safeArea;
            if(op.equals("poll")) return result.getAndSet("");
            if(op.equals("inlinePoll")) return inlineResult.getAndSet("");
            if(op.equals("inlineStart") || op.equals("inlineMove")){
                JSONArray args = new JSONArray(data);
                runOnUiThread(() -> bindInline(args, op.equals("inlineStart")));
                return "ok";
            }
            if(op.equals("inlineClose")){
                long id = Long.parseLong(data);
                runOnUiThread(() -> {
                    if (inline != null && inline.generation == id) closeInline(false);
                });
                return "ok";
            }
            if(op.equals("background")){
                runOnUiThread(()->moveTaskToBack(true));
                return "ok";
            }
            if(op.equals("edit")){
                JSONArray args=new JSONArray(data);
                result.set("");
                runOnUiThread(()->edit(args));
                return "ok";
            }
            android.content.SharedPreferences p=getSharedPreferences("link",MODE_PRIVATE);
            if(op.equals("read")&&!p.contains("token"))return "";
            if(op.equals("save")&&data.equals("null"))return p.edit().clear().commit()?"ok":"";
            Cipher cipher=Cipher.getInstance("AES/GCM/NoPadding");
            if(op.equals("save")){
                cipher.init(Cipher.ENCRYPT_MODE,key());
                String encrypted=Base64.encodeToString(cipher.doFinal(data.getBytes(StandardCharsets.UTF_8)),Base64.NO_WRAP);
                return p.edit().putString("iv",Base64.encodeToString(cipher.getIV(),Base64.NO_WRAP)).putString("token",encrypted).commit()?"ok":"";
            }
            if(op.equals("read")){
                cipher.init(Cipher.DECRYPT_MODE,key(),new GCMParameterSpec(128,Base64.decode(p.getString("iv",""),Base64.DEFAULT)));
                return new String(cipher.doFinal(Base64.decode(p.getString("token",""),Base64.DEFAULT)),StandardCharsets.UTF_8);
            }
        }catch(Exception ignored){return "";}
        return "";
    }
}
