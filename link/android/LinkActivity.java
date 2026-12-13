package icu.demacia1314.codex;
import android.app.NativeActivity;
import android.app.AlertDialog;
import android.widget.EditText;
import android.view.WindowManager;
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
        if (isFinishing() || isDestroyed()) { result.set("-"); return; }
        EditText input = new EditText(this);
        input.setTextColor(0xfff1f6ff);
        input.setHintTextColor(0xff98a4bc);
        input.setHint(args.optString(0));
        input.setPadding(42,30,42,30);
        input.setBackgroundColor(0xff0b101a);
        input.setTextSize(18);
        boolean secret = args.optBoolean(2);
        input.setInputType(InputType.TYPE_CLASS_TEXT | (secret ? InputType.TYPE_TEXT_VARIATION_PASSWORD : InputType.TYPE_TEXT_FLAG_MULTI_LINE));
        input.setMaxLines(8);
        input.setText(args.optString(1));
        input.setSelection(input.length());
        AlertDialog d = new AlertDialog.Builder(this,android.R.style.Theme_Material_Dialog_Alert)
            .setTitle(args.optString(0)).setView(input)
            .setPositiveButton(android.R.string.ok,(dialog,which)->result.set("+"+input.getText()))
            .setNegativeButton(android.R.string.cancel,(dialog,which)->result.set("-"))
            .setOnCancelListener(dialog->result.set("-")).create();
        d.getWindow().setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_STATE_ALWAYS_VISIBLE);
        if(secret)d.getWindow().addFlags(WindowManager.LayoutParams.FLAG_SECURE);
        input.requestFocus();
        d.show();
        d.getWindow().setBackgroundDrawable(new android.graphics.drawable.ColorDrawable(0xff141d2b));
        d.getButton(AlertDialog.BUTTON_POSITIVE).setTextColor(0xff55ecb7);
        d.getButton(AlertDialog.BUTTON_NEGATIVE).setTextColor(0xffacc0d8);
    }
    public String bridge(String op,String data){
        try {
            if(op.equals("locale")) return java.util.Locale.getDefault().getLanguage();
            if(op.equals("poll")) return result.getAndSet("");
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
