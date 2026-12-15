package icu.demacia1314.codex;

import android.app.*;
import android.content.Intent;
import android.net.Uri;
import android.provider.Settings;
import android.text.InputType;
import android.view.*;
import android.widget.*;
import java.io.*;
import java.util.*;
import org.json.*;

// One NativeActivity, including on-device conversations. Only the Rust frontend
// issues commands. The Core reader can only publish events, never invoke the
// picker, profile editor, clipboard, terminal or other Activity methods by name.
abstract class CoreHost extends NativeActivity {
    private static final int CORE_EVENT=128;
    private volatile CoreProcess core;
    // Providers imported before entering the Chat tab have the same lifetime
    // as local Core. Never put them in restore bundles or Link snapshots.
    private ModelPool initialProviders=new ModelPool();
    private String providerReply="";
    String takeProviderReply(){
        synchronized(inbox){String data=providerReply;providerReply="";return data;}
    }
    void providerResult(JSONObject job,String status,String data,int count){
        try{
            String reply=CoreProcess.obj("id",job.getString("id"),"status",status,"document",data,"count",count).toString();
            synchronized(inbox){providerReply=reply;}
            LinkActivity.signal(1024);
        }catch(JSONException ignored){}
    }
    void providerJob(JSONObject job){
        if(!canAdvance() || enabled || busy || secureDialog!=null || PhoneUse.active(this)){
            providerResult(job,"busy",null,0);return;
        }
        CoreProcess current=core;
        if(current!=null){current.providers(job);return;}
        ProviderTransfer.Result result=ProviderTransfer.perform(initialProviders,job,"");
        providerResult(job,result.status,result.data,result.count);
    }
    final CaptureBridge capture = new CaptureBridge(this);
    private ProjectConsole console;
    private CoreInputs inputs;
    private FolderPicker folderPicker;
    boolean ownsFolderPicker(FolderPicker picker,CoreProcess source) {
        return source==core && folderPicker==picker && !isFinishing() && !isDestroyed();
    }
    private MarketPicker picker;
    private boolean busy, enabled;
    private volatile boolean paused;
    private Object transfer;
    volatile boolean zh=Locale.getDefault().getLanguage().equals("zh");
    String tr(String cn,String en) {return zh ? cn : en;}
    boolean lightMode() {return "light".equals(getSharedPreferences("pocket",MODE_PRIVATE).getString("theme","dark"));}
    private final ArrayDeque<String> inbox=new ArrayDeque<>();
    private String streamKey="";
    // File lifetime belongs to the native draft store. The host only accepts
    // picker capabilities minted for the current on-device session.
    private final LinkedHashMap<String,JSONArray> media=new LinkedHashMap<>();

    // The platform only forwards this object to a replacement in the same
    // process. No user input, media capability or session goes in a Bundle.
    private static final class Replacement {
        final String key = UUID.randomUUID().toString();
        final LinkedHashMap<String,JSONArray> media;
        Replacement(LinkedHashMap<String,JSONArray> files) { media = new LinkedHashMap<>(files); }
    }
    private volatile String previousInstance = "", nextInstance = "";
    String draftKey(boolean save) { return save ? nextInstance : previousInstance; }
    @Override public Object onRetainNonConfigurationInstance() {
        synchronized (media) {
            Replacement replacement = new Replacement(media);
            nextInstance = replacement.key;
            return replacement;
        }
    }
    @Override protected void onCreate(android.os.Bundle state) {
        Object previous = getLastNonConfigurationInstance();
        if (previous instanceof Replacement) {
            Replacement replacement = (Replacement)previous;
            previousInstance = replacement.key;
            media.putAll(replacement.media);
        }
        super.onCreate(state);
    }
    void registerMedia(JSONArray event) {
        if(core==null)return;
        JSONArray info=new JSONArray();
        for(int i=0;i<7;i++)info.put(event.opt(i));
        synchronized (media) {
            if (core == null || isDestroyed()) return;
            if(media.size()>=32)media.keySet().removeIf(path->!new File(path).isFile());
            if(media.size()<32)media.put(info.optString(2),info);
        }
    }
    private void publish(CoreProcess source,JSONObject event) {
        // Serialize while Core still owns the JSON. Coalesce consecutive
        // deltas on a sleeping device without dropping a turn boundary.
        String message=event.toString();
        String key="stream".equals(event.optString("type")) ? event.optString("thread")+":"+event.optInt("at"):"";
        synchronized(inbox) {
            if(source!=core)return;
            if(!key.isEmpty() && key.equals(streamKey) && !inbox.isEmpty())inbox.removeLast();
            inbox.addLast(message);
            streamKey=key;
        }
        LinkActivity.signal(CORE_EVENT);
    }
    String corePoll() {
        synchronized(inbox) {return inbox.isEmpty()?"":inbox.removeFirst();}
    }
    void emit(CoreProcess source,JSONObject message) {
        String kind=message.optString("type");
        if("files".equals(kind) || "projectError".equals(kind)) {
            String thread=message.optString("thread");
            runOnUiThread(()->{
                if(source==core && inputs!=null) inputs.complete(thread,"files".equals(kind));
            });
        }
        publish(source,message);
    }
    void refreshCoreRoute() {
        CoreProcess current=core;
        if(current!=null) current.refreshRoute(false);
    }
    void coreCommand(JSONObject request) {
        if(isFinishing() || isDestroyed())return;
        try {
            String op=request.getString("op");
            if("start".equals(op)) {
                if(core==null) {
                    synchronized(inbox) {inbox.clear();streamKey="";core=new CoreProcess(this,initialProviders);initialProviders=new ModelPool();}
                    capture.localCore(true);
                }
                return;
            }
            if("close".equals(op)) {closeCore();return;}
            if(core==null)return;
            switch(op) {
                case "steer":
                case "send":
                    JSONArray ready;
                    synchronized (media) { ready = media.get(request.optString("token")); }
                    LocalMedia attachment=ready==null?null:new LocalMedia(ready,request.getString("thread"),UUID.randomUUID().toString());
                    core.submit(request,attachment);
                    break;
                case "notifications": CoreTransfer.settings(this);break;
                case "key": core.profiles(); break;
                case "addService": if(!busy)service(core,request.getString("thread"));break;
                case "phone": if(devicePrompt==null)phoneDialog(); break;
                case "pickFolder":
                    if(!busy && (folderPicker==null || !folderPicker.active())) {
                        if(PhoneUse.active(this)){
                            toast(tr("请先暂停手机操作","Pause Phone Use first."));break;
                        }
                        folderPicker=new FolderPicker(this,core,request.getString("thread"));
                        folderPicker.open();
                    }
                    break;
                case "pickMarket":
                    if(!busy && (picker==null || !picker.active())){
                        if(PhoneUse.active(this)){
                            toast(tr("请先暂停手机操作","Pause Phone Use before opening a package."));break;
                        }
                        picker=new MarketPicker(this,core,request.getString("thread"),request.getString("key"));
                        if(request.optBoolean("github"))core.repository(request.getString("thread"),request.getString("key"),picker);
                        else picker.open();
                    }
                    break;
                case "input":
                    if(!busy){
                        if(inputs!=null)inputs.dismiss();
                        inputs=new CoreInputs(this,core,request);
                    }
                    break;
                default: core.input(request);
            }
        } catch(Exception error) {
            try {publish(core,CoreProcess.obj("type","error","message",tr("操作失败","Action failed")));}
            catch(JSONException ignored){}
        }
    }
    void terminal(CoreProcess source,File dir) {
        runOnUiThread(()->{
            if(core==source && !isFinishing() && !busy) {
                if(console!=null) console.dismiss();
                console=new ProjectConsole(this,dir,lightMode());
            }
        });
    }
    abstract void styleDialog(AlertDialog d);
    abstract void styleField(EditText field);
    abstract void styleSegment(RadioButton button,boolean checked);
    AlertDialog.Builder dialog() {
        int theme=lightMode()?android.R.style.Theme_Material_Light_Dialog_Alert:android.R.style.Theme_Material_Dialog_Alert;
        return new AlertDialog.Builder(this,theme){
            @Override public AlertDialog create() {
                AlertDialog d=super.create();
                styleDialog(d);
                return d;
            }
        };
    }
    private void form(LinearLayout box,EditText first,EditText second) {
        styleField(first);
        styleField(second);
        box.addView(first,-1,-2);
        LinearLayout.LayoutParams field=new LinearLayout.LayoutParams(-1,-2);
        field.topMargin=Math.round(8*getResources().getDisplayMetrics().density);
        box.addView(second,field);
    }
    private AlertDialog secureDialog;
    private void showSecure(AlertDialog.Builder builder) {
        if (secureDialog!=null && secureDialog.isShowing()) secureDialog.dismiss();
        secureDialog=builder.create();
        secureDialog.getWindow().addFlags(WindowManager.LayoutParams.FLAG_SECURE);
        // Drop listeners and their provider list when the form leaves the screen.
        secureDialog.setOnDismissListener(d->{if(d==secureDialog)secureDialog=null;});
        secureDialog.show();
    }
    private AlertDialog devicePrompt;
    private TextView loginCode;
    private String deviceAttempt="";
    private void dismissDeviceCode(){
        if(loginCode!=null)loginCode.setText("");
        if(devicePrompt!=null)devicePrompt.dismiss();
        devicePrompt=null;
        loginCode=null;
        deviceAttempt="";
    }
    // Model and Link messages cannot request a sign-in or open a browser.
    // Keep one secure window from the tap through device-code verification.
    void deviceCode(CoreProcess source,String attempt,String code){
        runOnUiThread(()->{
            if(source!=core || busy || isFinishing() || isDestroyed() || enabled || PhoneUse.active(this)){
                source.cancelDeviceCode(attempt);return;
            }
            if(!code.isEmpty()){
                if(!deviceAttempt.equals(attempt) || devicePrompt==null || !devicePrompt.isShowing()){
                    source.cancelDeviceCode(attempt);return;
                }
                loginCode.setText(code);
                loginCode.setTextSize(24);
                devicePrompt.getButton(AlertDialog.BUTTON_POSITIVE).setEnabled(true);
                return;
            }
            if(!hasWindowFocus() || devicePrompt!=null){source.cancelDeviceCode(attempt);return;}
            deviceAttempt=attempt;
            int pad=Math.round(22*getResources().getDisplayMetrics().density);
            LinearLayout box=new LinearLayout(this);
            box.setOrientation(LinearLayout.VERTICAL);
            box.setPadding(pad,pad,pad,pad/2);
            box.setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_NO_EXCLUDE_DESCENDANTS);
            TextView key=new TextView(this);
            key.setText(tr("正在请求登录码…","Requesting code…"));
            key.setTextColor(lightMode()?0xff00684f:0xff47eeb0);
            key.setGravity(Gravity.CENTER);
            key.setTypeface(android.graphics.Typeface.MONOSPACE,android.graphics.Typeface.BOLD);
            key.setTextSize(16);
            key.setMinHeight(2*pad);
            key.setTextIsSelectable(false);
            key.setSaveEnabled(false);
            box.addView(key,-1,-2);
            loginCode=key;
            TextView hint=new TextView(this);
            hint.setGravity(Gravity.CENTER);
            hint.setTextSize(14);
            hint.setTextColor(lightMode()?0xff32474b:0xffbbcbce);
            hint.setPadding(0,pad/2,0,0);
            hint.setText(tr("仅在 auth.openai.com 输入\n不要把登录码交给任何人",
                   "Enter only on auth.openai.com\nNever share this code."));
            box.addView(hint,-1,-2);
            AlertDialog d=dialog().setTitle("ChatGPT").setView(box)
                .setNegativeButton(android.R.string.cancel,null)
                .setPositiveButton(tr("打开浏览器","Open browser"),null).create();
            devicePrompt=d;
            d.getWindow().addFlags(WindowManager.LayoutParams.FLAG_SECURE);
            d.setCanceledOnTouchOutside(false);
            d.setOnCancelListener(v->source.cancelDeviceCode(attempt));
            d.show();
            d.getButton(AlertDialog.BUTTON_NEGATIVE).setOnClickListener(v->d.cancel());
            Button open=d.getButton(AlertDialog.BUTTON_POSITIVE);
            open.setEnabled(false);
            open.setFilterTouchesWhenObscured(true);
            open.setOnClickListener(v->{
                if(core!=source || devicePrompt!=d || !deviceAttempt.equals(attempt)
                        || enabled || PhoneUse.active(this))return;
                try{startActivity(new Intent(Intent.ACTION_VIEW,Uri.parse(CoreAccount.ADDRESS))
                        .addCategory(Intent.CATEGORY_BROWSABLE));}
                catch(RuntimeException unavailable){toast(tr("无法打开浏览器","Cannot open browser"));}
            });
        });
    }
    void accountResult(CoreProcess source,String status){
        runOnUiThread(()->{
            if(core!=source || isFinishing())return;
            dismissDeviceCode();
            switch(status){
                case "signedIn":toast(tr("ChatGPT 已登录","Signed in to ChatGPT"));break;
                case "signedOut":toast(tr("已退出 ChatGPT","Signed out of ChatGPT"));break;
                case "cancelled":break;
                case "lost":toast(tr("Core 登录已结束，请重新登录","Core session ended. Sign in again."));break;
                case "expired":toast(tr("登录码已过期","Code expired"));break;
                default:toast(tr("登录未完成，请检查网络与设备码授权","Sign-in failed. Check your connection and device code access."));
            }
        });
    }
    KeyboardDismiss protectForm(AlertDialog window) {
        KeyboardDismiss closing=new KeyboardDismiss(this,window);
        window.setCanceledOnTouchOutside(false);
        window.getButton(AlertDialog.BUTTON_NEGATIVE).setOnClickListener(v->closing.close(null));
        return closing;
    }
    void profiles(CoreProcess source,String thread,List<ModelPool.Profile> list,ModelPool.Profile active,boolean rotating) {
        runOnUiThread(()->{
            if (busy || core!=source || isFinishing()) return;
            if (enabled) {toast(tr("请先关闭手机操作","Turn off Phone Use first"));return;}
            if (list.isEmpty()) {addProfile(source,thread);return;}
            List<String> labels=new ArrayList<>();
            for (int i=0;i<list.size();i++) {
                ModelPool.Profile profile=list.get(i);
                labels.add((active==profile?"✓  ":"    ")+(i+1)+"   "+(profile.automatic()?"":tr("手动 · ","Manual · "))+profile.summary());
            }
            labels.add(tr("＋  添加服务","＋  Add provider"));
            if(list.stream().filter(ModelPool.Profile::automatic).limit(2).count()>1) labels.add((rotating?"✓  ":"    ")+tr("新对话轮换服务","Rotate on new chats"));
            showSecure(dialog().setTitle(tr("模型服务","Providers"))
                .setItems(labels.toArray(new String[0]),(d,i)->{
                    if (i<list.size()) approveProfile(source,thread,list.get(i),true);
                    else if(i==list.size()) addProfile(source,thread);
                    else if(rotating) source.configure(thread,null,"rotate");
                    else showSecure(dialog().setMessage(tr("每次新建对话轮换服务。已绑定的对话保持原服务，失败不会转发。","Use the next provider for each new chat. Existing chats stay bound. Failed requests are never forwarded."))
                        .setPositiveButton(android.R.string.ok,(w,k)->source.configure(thread,null,"rotate"))
                        .setNegativeButton(android.R.string.cancel,null));
                }).setNegativeButton(android.R.string.cancel,null)
                .setNeutralButton(tr("全部清除","Clear all"),(d,i)->showSecure(dialog()
                    .setMessage(tr("清除本机模式的所有密钥？","Clear all session keys?"))
                    .setPositiveButton(android.R.string.ok,(w,k)->source.configure(thread,null,"clear"))
                    .setNegativeButton(android.R.string.cancel,null))));
        });
    }
    private void approveProfile(CoreProcess source,String thread,ModelPool.Profile p,boolean saved) {
        AlertDialog.Builder confirm=dialog().setTitle(tr("确认服务","Confirm provider"))
            .setMessage(p.base+"\n"+(p.chat?"Chat Completions":"Responses")+
                (p.model.isEmpty()?"":"  ·  "+p.model)+"\n\n"+
                tr("后续请求可能包含本对话和附件。未开启轮换时，新对话也使用该服务。",
                    "Requests can include this chat and files. New chats use this provider unless rotation is on."))
            .setPositiveButton(tr("使用","Use"),(d,i)->source.configure(thread,p,"select"))
            .setNegativeButton(android.R.string.cancel,null);
        if(saved) confirm.setNeutralButton(tr("移除","Remove"),(d,i)->source.configure(thread,p,"remove"));
        showSecure(confirm);
    }
    void speechProfiles(CoreProcess source,String thread,String route,List<ModelPool.Profile> list,ModelPool.Profile active) {
        runOnUiThread(()->{
            if(busy || core!=source || isFinishing() || enabled || PhoneUse.active(this))return;
            if(list.isEmpty() && active==null){editProfile(source,thread,route);return;}
            List<String> labels=new ArrayList<>();
            if(active!=null && !list.contains(active))list.add(active);
            for(int i=0;i<list.size();i++) {
                ModelPool.Profile profile=list.get(i);
                labels.add((profile==active?"✓  ":"    ")+(i+1)+"   "+profile.summary());
            }
            labels.add(tr("＋  其他转写服务","＋  Other transcription service"));
            if(active!=null)labels.add(tr("关闭语音转写","Turn off transcription"));
            showSecure(dialog().setTitle(tr("语音转写 · 仅当前对话","Transcription · This chat only"))
                .setItems(labels.toArray(new String[0]),(d,i)->{
                    if(i==list.size())editProfile(source,thread,route);
                    else source.setSpeech(thread,route,i<list.size()?list.get(i):null);
                }).setNegativeButton(android.R.string.cancel,null));
        });
    }
    private void addProfile(CoreProcess source,String thread) {
        editProfile(source,thread,null);
    }
    private RadioButton protocol(RadioGroup options,String title){
        RadioButton button=new RadioButton(this);
        button.setId(View.generateViewId());
        button.setText(title);
        button.setButtonDrawable(null);
        button.setGravity(Gravity.CENTER);
        button.setMinHeight(dp(46));
        button.setOnCheckedChangeListener((v,on)->styleSegment(button,on));
        styleSegment(button,false);
        options.addView(button,new RadioGroup.LayoutParams(0,-2,1));
        return button;
    }
    private void editProfile(CoreProcess source,String thread,String speechRoute) {
        boolean speech=speechRoute!=null;
        AlertDialog.Builder builder=dialog();
        LinearLayout box=new LinearLayout(builder.getContext());
        box.setOrientation(LinearLayout.VERTICAL);
        int pad=(int)(20*getResources().getDisplayMetrics().density);
        box.setPadding(pad,pad/2,pad,0);
        EditText endpoint=new EditText(box.getContext());
        endpoint.setInputType(InputType.TYPE_CLASS_TEXT|InputType.TYPE_TEXT_VARIATION_URI);
        endpoint.setSingleLine(true);
        endpoint.setText(ModelPool.DEFAULT);
        endpoint.setSelectAllOnFocus(true);
        EditText field=new EditText(box.getContext());
        field.setHint("API key");
        // setSingleLine installs its own transformation. Apply password
        // semantics afterwards so both rendering and accessibility stay masked.
        field.setSingleLine(true);
        field.setInputType(InputType.TYPE_CLASS_TEXT|InputType.TYPE_TEXT_VARIATION_PASSWORD|
            InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
        field.setTransformationMethod(android.text.method.PasswordTransformationMethod.getInstance());
        field.setImeOptions(android.view.inputmethod.EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING|
            android.view.inputmethod.EditorInfo.IME_FLAG_NO_EXTRACT_UI|android.view.inputmethod.EditorInfo.IME_FLAG_NO_FULLSCREEN|
            (speech?android.view.inputmethod.EditorInfo.IME_ACTION_DONE:android.view.inputmethod.EditorInfo.IME_ACTION_NEXT));
        field.setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_NO);
        if(android.os.Build.VERSION.SDK_INT>=29)
            field.setImportantForContentCapture(View.IMPORTANT_FOR_CONTENT_CAPTURE_NO);
        if(android.os.Build.VERSION.SDK_INT>=34)
            field.setAccessibilityDataSensitive(View.ACCESSIBILITY_DATA_SENSITIVE_YES);
        box.setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_NO_EXCLUDE_DESCENDANTS);
        RadioGroup api=new RadioGroup(this);
        api.setOrientation(LinearLayout.HORIZONTAL);
        RadioButton responses=protocol(api,"Responses");
        RadioButton chat=protocol(api,"Chat Completions");
        responses.setChecked(true);
        if(!speech){
            box.addView(api,-1,-2);
            api.setPadding(0,0,0,dp(6));
        }
        form(box,endpoint,field);
        EditText model=new EditText(this);
        if(!speech){
            model.setHint(tr("指定模型 ID（可选）","Fixed model ID (optional)"));
            model.setSingleLine(true);
            model.setInputType(InputType.TYPE_CLASS_TEXT|InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
            styleField(model);
            LinearLayout.LayoutParams layout=new LinearLayout.LayoutParams(-1,-2);
            layout.topMargin=dp(8);box.addView(model,layout);
        }
        ScrollView scroll=new ScrollView(this);
        scroll.addView(box,-1,-2);
        showSecure(builder.setTitle(speech?tr("语音转写","Voice transcription"):tr("添加模型服务","Add provider"))
            .setMessage(speech
                ?tr("使用支持语音转写的 HTTPS 服务。切换对话即清除。每次录音单独确认，可能产生 API 费用。",
                    "Use an HTTPS transcription API. Cleared when you switch chats. Each clip needs confirmation. API fees may apply.")
                :tr("填写 HTTPS 基础地址。密钥仅本次使用。","HTTPS base URL. Keys last for this session."))
            .setView(scroll).setNegativeButton(android.R.string.cancel,null)
            .setPositiveButton(speech?tr("选择","Select"):tr("下一步","Next"),null));
        AlertDialog editor=secureDialog;
        editor.setOnDismissListener(d->{
            field.getText().clear();
            if(d==secureDialog)secureDialog=null;
        });
        KeyboardDismiss closing=protectForm(editor);
        editor.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener(v->{
            if(closing.closing())return;
            try {
                ModelPool.Profile profile=new ModelPool.Profile(endpoint.getText().toString(),
                    field.getText().toString().trim(),!speech && chat.isChecked(),model.getText().toString());
                field.setText("");
                closing.close(()->{
                    if(core!=source || editor!=secureDialog)return;
                    if(speech)source.setSpeech(thread,speechRoute,profile);
                    else approveProfile(source,thread,profile,false);
                });
            } catch(IllegalArgumentException invalid) {
                if(!ModelPool.validModel(model.getText().toString().trim())){
                    model.setError(tr("请检查模型 ID","Check the model ID"));
                }else field.setError(tr("请检查 HTTPS 基础地址和密钥","Check the HTTPS base URL and key"));
            }
        });
    }
    private void service(CoreProcess source,String thread) {
        LinearLayout inputs = new LinearLayout(this);
        inputs.setOrientation(LinearLayout.VERTICAL);
        int px=Math.round(22*getResources().getDisplayMetrics().density);
        inputs.setPadding(px,px/2,px,0);
        EditText name=new EditText(this), address=new EditText(this);
        name.setHint(tr("服务名  ·  字母、数字、- 或 _","Name  ·  letters, digits, - or _"));
        address.setHint("https://service.example/mcp");
        name.setSingleLine();address.setSingleLine();
        name.setInputType(InputType.TYPE_CLASS_TEXT|InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
        address.setInputType(InputType.TYPE_CLASS_TEXT|InputType.TYPE_TEXT_VARIATION_URI|InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
        name.setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_NO);
        address.setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_NO);
        form(inputs,name,address);
        showSecure(dialog().setTitle(tr("添加 MCP 服务","Add MCP service")).setView(inputs)
            .setNegativeButton(android.R.string.cancel,null).setPositiveButton(tr("继续","Continue"),null));
        AlertDialog editor=secureDialog;
        KeyboardDismiss closing=protectForm(editor);
        editor.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener((v)->{
            if(closing.closing())return;
            String id=name.getText().toString().trim(),url=address.getText().toString().trim();
            if(!ServiceAddress.name(id)){
                name.setError(tr("以字母开头，最多 48 个字符","Start with a letter. Up to 48 characters."));return;
            }
            if(ServiceAddress.authority(url).isEmpty()){
                address.setError(tr("仅限 HTTPS，勿粘贴密钥或查询参数","Use HTTPS without keys or query parameters"));return;
            }
            closing.close(()->{
                if(source!=core || editor!=secureDialog)return;
                showSecure(dialog().setTitle(id).setMessage(url+"\n\n"+tr(
                "连接后，此服务可向 Core 提供工具。只添加可信服务。工具请求需确认，登录凭据保存在应用私有目录。",
                "This service can offer tools to Core. Only add a trusted service. Tool requests need confirmation. Sign-in data stays in app-private storage."))
                .setNegativeButton(android.R.string.cancel,null)
                .setPositiveButton(tr("添加","Add"),(d,i)->{if(core==source)source.addService(thread,id,url);}));
            });
        });
    }
    void browser(CoreProcess source,String name,String host,String url,String loginId){
        runOnUiThread(()->{
            if(core!=source || isFinishing() || !hasWindowFocus() || host.isEmpty()){
                source.cancelLogin(loginId);return;
            }
            String target=ServiceAddress.parse(url,true).getRawAuthority();
            showSecure(dialog().setTitle(tr("授权服务","Authorize service"))
                .setMessage(name+"  ·  "+host+"\n\n"+tr("将在浏览器打开","Opens in your browser")+"\n"+target+
                    "\n\n"+tr("检查域名与授权范围后再继续。","Check the domain and requested access before continuing."))
                .setNegativeButton(android.R.string.cancel,(d,w)->source.cancelLogin(loginId))
                .setOnCancelListener(d->source.cancelLogin(loginId))
                .setPositiveButton(tr("打开浏览器","Open browser"),(d,w)->{
                    if(source!=core)return;
                    try {
                        startActivity(new Intent(Intent.ACTION_VIEW,Uri.parse(url)).addCategory(Intent.CATEGORY_BROWSABLE));
                    } catch(RuntimeException ignored) {
                        source.cancelLogin(loginId);
                        toast(tr("请先安装浏览器","No browser available"));
                    }
                }));
        });
    }
    private ProjectAction editingProject;
    private AlertDialog projectPrompt;
    private int dp(int value) {return Math.round(getResources().getDisplayMetrics().density*value);}
    private void projectLine(LinearLayout parent,String label,String value,int tint) {
        TextView heading=new TextView(this);
        heading.setText(label);
        heading.setTextColor(tint);
        heading.setTextSize(14);
        heading.setPadding(0,dp(8),0,dp(5));
        parent.addView(heading);
        TextView text=new TextView(this);
        text.setText(value);
        text.setTextSize(14);
        text.setTextColor(lightMode()?0xff172228:0xffedf5f4);
        text.setTypeface(android.graphics.Typeface.MONOSPACE);
        text.setPadding(dp(10),dp(8),dp(10),dp(8));
        text.setBackgroundColor(lightMode()?0xffe6edf1:0xff18212a);
        parent.addView(text,-1,-2);
    }
    void reviewProject(CoreProcess source,ProjectAction a) {
        runOnUiThread(()->{
            if(source!=core || !hasWindowFocus() || isFinishing() || projectPrompt!=null ||
                reviewPrompt!=null || PhoneUse.active(this)) {source.answer(a,false);return;}
            editingProject=a;
            int green=lightMode()?0xff006d4f:0xff55ecb7;
            ScrollView scroll=new ScrollView(this);
            LinearLayout body=new LinearLayout(this);
            body.setOrientation(LinearLayout.VERTICAL);
            body.setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_NO_EXCLUDE_DESCENDANTS);
            body.setPadding(dp(18),dp(4),dp(18),dp(8));
            scroll.addView(body);
            String path=a.workspace.getName()+(a.name.isEmpty()?"":"  /  "+a.name);
            projectLine(body,path,a.provider,green);
            if(a.editing()){
                if(!a.removed.isEmpty())projectLine(body,tr("− 原文","− Before"),a.removed,
                    lightMode()?0xffb52648:0xffff7d93);
                projectLine(body,a.removed.isEmpty()?tr("＋ 新文件","＋ New file"):tr("＋ 替换为","＋ After"),
                    a.added.isEmpty()?tr("移除所选片段","Remove this excerpt"):a.added,green);
            } else projectLine(body,tr("将发送给上方模型服务的内容","Content sent to the service above"),a.shared,green);
            projectPrompt=dialog().setTitle(a.editing()?tr("确认本次修改？","Apply this edit?"):tr("确认分享一次？","Share once?"))
                .setView(scroll)
                .setNegativeButton(tr("拒绝","Decline"),(d,w)->source.answer(a,false))
                .setOnCancelListener(d->source.answer(a,false))
                .setPositiveButton(a.editing()?tr("应用一次","Apply once"):tr("分享一次","Share once"),(d,w)->
                    source.answer(a,source==core && a==editingProject && !isFinishing() && !PhoneUse.active(this)))
                .create();
            projectPrompt.getWindow().addFlags(WindowManager.LayoutParams.FLAG_SECURE);
            projectPrompt.show();
            projectPrompt.getButton(AlertDialog.BUTTON_POSITIVE).setFilterTouchesWhenObscured(true);
        });
    }
    void dismissProject(ProjectAction a) {
        runOnUiThread(()->{
            if(a==editingProject){
                if(projectPrompt!=null)projectPrompt.dismiss();
                projectPrompt=null;editingProject=null;
            }
        });
    }
    private AlertDialog reviewPrompt;
    private McpApproval reviewing;
    void review(CoreProcess source,McpApproval request,String host) {
        runOnUiThread(()->{
            if(core!=source || isFinishing() || !hasWindowFocus() || reviewPrompt!=null || PhoneUse.active(this)) {
                source.answer(request,false);return;
            }
            reviewing=request;
            reviewPrompt=dialog().setTitle(tr("允许调用一次？","Allow this call once?"))
                .setMessage(host+"\n"+request.server+"  /  "+request.tool+"\n\n"+
                    ("{}".equals(request.arguments)?tr("无参数","No arguments"):request.arguments)+"\n\n"+
                    tr("该请求会发送给上方服务。确认所示参数及操作后再继续。",
                       "Check the action and arguments before sending this request to the service."))
                .setNegativeButton(tr("拒绝","Decline"),(d,w)->source.answer(request,false))
                .setOnCancelListener(d->source.answer(request,false))
                .setPositiveButton(tr("允许一次","Allow once"),(d,w)->source.answer(request,
                    core==source && reviewing==request && !isFinishing() && !PhoneUse.active(this))).create();
            reviewPrompt.getWindow().addFlags(WindowManager.LayoutParams.FLAG_SECURE);
            reviewPrompt.show();
            reviewPrompt.getButton(AlertDialog.BUTTON_POSITIVE).setFilterTouchesWhenObscured(true);
        });
    }
    void dismissReview(McpApproval request) {
        runOnUiThread(()->{
            if(reviewing==request) {
                if(reviewPrompt!=null)reviewPrompt.dismiss();
                reviewPrompt=null;reviewing=null;
            }
        });
    }
    private final android.os.Handler phoneHandler = new android.os.Handler(android.os.Looper.getMainLooper());
    private final Runnable phoneRetry = this::finishPhoneSetup;
    private long phoneDeadline;
    private volatile String phoneStatus = "off";
    String phoneStatus() {return phoneStatus;}

    private void phoneDialog() {
        if (enabled || PhoneUse.active(this)) { disablePhone(); return; }
        if (core==null || paused || isFinishing() || isDestroyed()) return;
        // This explicit tap is the only entry into setup. Binding the system
        // service by itself must never enable tools for an unrelated session.
        enabled=true;
        phoneStatus="connecting";
        phoneDeadline=0;
        if (PhoneUse.bound() || PhoneSettings.enabled(this)) {
            finishPhoneSetup();
            return;
        }
        try {
            PhoneSettings.open(this);
        } catch (RuntimeException missing) {
            disablePhone();
            toast(tr("请打开无障碍 → Codex · Phone Use","Open Accessibility → Codex · Phone Use"));
        }
    }

    // Android may bind the service before or well after onResume. Only wait
    // in the foreground after the user explicitly asked to use this session.
    void finishPhoneSetup() {
        phoneHandler.removeCallbacks(phoneRetry);
        if (!enabled || paused || isFinishing() || isDestroyed() || core==null) return;
        if (PhoneUse.active(this)) return;
        if (PhoneUse.bound()) {
            PhoneUse.forget(this);
            if (PhoneUse.attach(this)) {
                phoneStatus="on";
            } else {
                enabled=false;
                phoneStatus="overlay";
                toast(tr("悬浮球未显示，点 Phone Use 重试","Overlay unavailable. Tap Phone Use to retry."));
            }
            core.state();
            return;
        }
        long now=android.os.SystemClock.uptimeMillis();
        if (phoneDeadline==0) {
            phoneDeadline=now+(PhoneSettings.enabled(this)?8000:1500);
            PhoneUse.awaitConnection(this);
            core.state();
        }
        if (now<phoneDeadline) {
            phoneHandler.postDelayed(phoneRetry,phoneDeadline-now);
            return;
        }
        PhoneUse.forget(this);
        enabled=false;
        phoneStatus=PhoneSettings.enabled(this)?"disconnected":"off";
        core.state();
    }
    void disablePhone() {
        enabled=false;
        phoneHandler.removeCallbacks(phoneRetry);
        PhoneUse.forget(this);
        PhoneUse.detach(this);
        phoneStatus="off";
        if(core!=null) core.state();
    }
    void stopTask() {
        try {if(core!=null) core.input(CoreProcess.obj("op","stop"));} catch(Exception ignored) {}
    }
    void tool(CoreProcess source,Object id,JSONObject p) {
        runOnUiThread(() -> {
            if (source==core && !isFinishing()) PhoneUse.request(this,source,id,p);
        });
    }
    void cancelTool(CoreProcess source) {runOnUiThread(()->{if(source==core) PhoneUse.cancel(this);});}
    void running(CoreProcess source,Object request) {
        runOnUiThread(()-> {
            if(source!=core || request==transfer)return;
            if(transfer!=null)CoreTransfer.release(source);
            transfer=request;
            if(paused && request!=null)CoreTransfer.protect(source,request);
            if(busy!=(request!=null)) {
                busy=request!=null;
                PhoneUse.busy(this,busy);
            }
        });
    }
    boolean running() {return busy;}
    boolean canAdvance() {return !paused && !isFinishing() && !isDestroyed();}
    void failure(CoreProcess source,String message) {
        runOnUiThread(()-> {
            if(source!=core) return;
            try {publish(source,CoreProcess.obj("type","error","fatal",true,"message",message));}
            catch(JSONException ignored) {}
            closeCore(true);
        });
    }
    @Override protected void onResume() {
        super.onResume();
        paused=false;
        CoreTransfer.release(core);
        if(enabled)finishPhoneSetup();
        if(core!=null)core.state();
    }
    @Override protected void onPause() {
        paused=true;
        phoneHandler.removeCallbacks(phoneRetry);
        CoreTransfer.protect(core,transfer);
        if(projectPrompt!=null)projectPrompt.cancel();
        if(reviewPrompt!=null)reviewPrompt.cancel();
        if(core!=null)try {publish(core,CoreProcess.obj("type","pause"));} catch(JSONException ignored){}
        super.onPause();
    }
    void toast(String text) {Toast.makeText(this,text,Toast.LENGTH_SHORT).show();}
    @Override protected void onActivityResult(int code,int result,Intent data) {
        super.onActivityResult(code,result,data);
        if(code==MarketPicker.PICK && picker!=null)picker.result(result,data);
        if(code==FolderPicker.PICK && folderPicker!=null)folderPicker.result(result,data);
    }
    private void closeCore() {closeCore(false);}
    private void closeCore(boolean retry) {
        if(folderPicker!=null)folderPicker.close();
        folderPicker=null;
        if(picker!=null)picker.close();
        picker=null;
        CoreProcess active=core;
        synchronized(inbox) {core=null;}
        CoreTransfer.release(active);
        transfer=null;
        if(active!=null)capture.localCore(false);
        busy=false;
        disablePhone();
        if(editingProject!=null)dismissProject(editingProject);
        if(reviewing!=null)dismissReview(reviewing);
        dismissDeviceCode();
        if(secureDialog!=null)secureDialog.dismiss();
        if(console!=null)console.dismiss();
        if(inputs!=null)inputs.dismiss();
        console=null;inputs=null;secureDialog=null;
        // A failed Core can be restarted inside the same foreground session.
        // Rust still owns any unsent drafts. Explicit exit revokes everything.
        synchronized (media) {
            if(retry)media.keySet().removeIf(path->!new File(path).isFile());
            else media.clear();
        }
        if(active!=null)active.close();
    }
    @Override protected void onDestroy() {
        closeCore();
        super.onDestroy();
    }
}
