package icu.demacia1314.codex;
import android.app.NativeActivity;
import android.app.AlertDialog;
import android.widget.EditText;
import android.view.WindowManager;
import android.view.KeyEvent;
import android.view.inputmethod.EditorInfo;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;
import android.util.Base64;
import android.text.InputType;
import java.security.KeyStore;
import javax.crypto.Cipher;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import javax.crypto.spec.GCMParameterSpec;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.atomic.AtomicReference;
import org.json.JSONArray;

// Platform bridge only. Rust owns the UI, network, state machine and authorization.
public final class LinkActivity extends NativeActivity {
    static { System.loadLibrary("codex_pocket"); }
    private static native void signal(int event);
    private static final int BACK = 1, RESUME = 2, EDIT_CLOSED = 4, INSETS = 8;
    private volatile String safeArea = "";
    private AlertDialog editor;

    @Override protected void onCreate(android.os.Bundle state) {
        super.onCreate(state);
        // NativeActivity surfaces extend behind the status bar on Android 15.
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_FULLSCREEN);
        if (android.os.Build.VERSION.SDK_INT >= 30) {
            android.view.WindowInsetsController c=getWindow().getInsetsController();
            if(c!=null){
                c.hide(android.view.WindowInsets.Type.statusBars());
                c.setSystemBarsBehavior(android.view.WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
            }
        }
        // In landscape the three-button navigation bar moves to a side.
        // Keep the stable bounds even when the system bars are transient.
        android.view.View decor = getWindow().getDecorView();
        decor.setOnApplyWindowInsetsListener((v, insets) -> {
            int left, top, right, bottom;
            if (android.os.Build.VERSION.SDK_INT >= 30) {
                android.graphics.Insets stable = insets.getInsetsIgnoringVisibility(
                    android.view.WindowInsets.Type.systemBars() | android.view.WindowInsets.Type.displayCutout());
                left = stable.left; top = stable.top; right = stable.right; bottom = stable.bottom;
            } else {
                left = insets.getStableInsetLeft(); top = insets.getStableInsetTop();
                right = insets.getStableInsetRight(); bottom = insets.getStableInsetBottom();
            }
            String next = "[" + left + "," + top + "," + right + "," + bottom + "]";
            if (!next.equals(safeArea)) {
                safeArea = next;
                signal(INSETS);
            }
            return v.onApplyWindowInsets(insets);
        });
        decor.requestApplyInsets();
        if (android.os.Build.VERSION.SDK_INT >= 33) {
            getOnBackInvokedDispatcher().registerOnBackInvokedCallback(
                android.window.OnBackInvokedDispatcher.PRIORITY_DEFAULT, this::goBack);
        }
    }
    private void goBack() {
        if (editor != null) editor.cancel();
        else signal(BACK);
    }
    @Override public void onBackPressed() { goBack(); }
    @Override public boolean dispatchKeyEvent(KeyEvent event) {
        if (event.getKeyCode() == KeyEvent.KEYCODE_BACK && android.os.Build.VERSION.SDK_INT < 33) {
            if (event.getAction() == KeyEvent.ACTION_UP && !event.isCanceled()) goBack();
            return true;
        }
        return super.dispatchKeyEvent(event);
    }
    @Override protected void onResume() {
        super.onResume();
        signal(RESUME);
    }
    @Override protected void onDestroy() {
        if (editor != null) editor.dismiss();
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
    private void edit(JSONArray args) {
        if (isFinishing() || isDestroyed() || editor != null) {
            result.set("-");
            signal(EDIT_CLOSED);
            return;
        }
        EditText input = new EditText(this);
        input.setTextColor(0xfff1f6ff);
        input.setHintTextColor(0xff98a4bc);
        input.setHint(args.optString(0));
        float density = getResources().getDisplayMetrics().density;
        int pad = Math.round(16 * density);
        android.graphics.drawable.GradientDrawable box = new android.graphics.drawable.GradientDrawable();
        box.setColor(0xff090b0c);
        box.setStroke(Math.max(1, Math.round(density)), 0xff36795f);
        input.setBackground(box);
        input.setPadding(pad, pad, pad, pad);
        input.setHighlightColor(0x604ceca7);
        input.setTextSize(18);
        boolean secret = args.optBoolean(2), multi = args.optBoolean(3);
        input.setSingleLine(!multi);
        int flags = secret ? InputType.TYPE_TEXT_VARIATION_PASSWORD :
            (multi ? InputType.TYPE_TEXT_FLAG_MULTI_LINE : InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
        input.setInputType(InputType.TYPE_CLASS_TEXT | flags);
        input.setMaxLines(multi ? 6 : 1);
        input.setImeOptions(EditorInfo.IME_FLAG_NO_EXTRACT_UI |
            (multi ? EditorInfo.IME_ACTION_NONE : EditorInfo.IME_ACTION_DONE) |
            (secret ? EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING : 0));
        input.setText(args.optString(1));
        input.setSelection(input.length());
        android.widget.TextView title = new android.widget.TextView(this);
        title.setText(">_  " + args.optString(0));
        title.setTypeface(android.graphics.Typeface.MONOSPACE, android.graphics.Typeface.BOLD);
        title.setTextSize(16);
        title.setTextColor(0xff55ecb7);
        title.setPadding(pad, pad, pad, pad);
        android.widget.FrameLayout frame = new android.widget.FrameLayout(this);
        frame.setPadding(pad, 0, pad, 0);
        frame.addView(input, new android.widget.FrameLayout.LayoutParams(
            android.view.ViewGroup.LayoutParams.MATCH_PARENT, android.view.ViewGroup.LayoutParams.WRAP_CONTENT));
        AlertDialog d = new AlertDialog.Builder(this,android.R.style.Theme_Material_Dialog_Alert)
            .setCustomTitle(title).setView(frame)
            .setPositiveButton(android.R.string.ok,(dialog,which)->result.set("+"+input.getText()))
            .setNegativeButton(android.R.string.cancel,null)
            .create();
        d.setOnDismissListener(dialog -> {
            if (editor == d) editor = null;
            result.compareAndSet("", "-");
            signal(EDIT_CLOSED);
        });
        d.getWindow().setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_STATE_ALWAYS_VISIBLE |
            WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE);
        if (secret) {
            d.getWindow().addFlags(WindowManager.LayoutParams.FLAG_SECURE);
            d.getWindow().setWindowAnimations(0);
        }
        if (!multi) {
            input.setOnEditorActionListener((v, action, key) -> {
                if (action != EditorInfo.IME_ACTION_DONE &&
                    (key == null || key.getKeyCode() != KeyEvent.KEYCODE_ENTER)) return false;
                if (key == null || key.getAction() == KeyEvent.ACTION_DOWN) {
                    d.getButton(AlertDialog.BUTTON_POSITIVE).performClick();
                }
                return true;
            });
        }
        input.requestFocus();
        editor = d;
        try {
            d.show();
        } catch (WindowManager.BadTokenException e) {
            editor = null;
            result.set("-");
            signal(EDIT_CLOSED);
            return;
        }
        d.getWindow().setBackgroundDrawable(new android.graphics.drawable.ColorDrawable(0xff141616));
        d.getButton(AlertDialog.BUTTON_POSITIVE).setTextColor(0xff55ecb7);
        d.getButton(AlertDialog.BUTTON_NEGATIVE).setTextColor(0xffb6bdbb);
    }
    public String bridge(String op,String data){
        try {
            if(op.equals("motion")) return android.animation.ValueAnimator.areAnimatorsEnabled()?"on":"off";
            if(op.equals("locale")) return java.util.Locale.getDefault().getLanguage();
            if(op.equals("copyUser")){
                android.content.ClipboardManager clipboard=getSystemService(android.content.ClipboardManager.class);
                clipboard.setPrimaryClip(android.content.ClipData.newPlainText("Link",data));
                if(android.os.Build.VERSION.SDK_INT<33){
                    runOnUiThread(()->android.widget.Toast.makeText(this,
                        java.util.Locale.getDefault().getLanguage().equals("zh")?"账号已复制":"Username copied",
                        android.widget.Toast.LENGTH_SHORT).show());
                }
                return "ok";
            }
            if(op.equals("insets")) return safeArea;
            if(op.equals("poll")) return result.getAndSet("");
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
