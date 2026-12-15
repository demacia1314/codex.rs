package icu.demacia1314.codex;

import android.app.AlertDialog;
import android.graphics.Typeface;
import android.text.InputFilter;
import android.text.InputType;
import android.view.*;
import android.view.inputmethod.EditorInfo;
import android.widget.*;
import org.json.*;
import static icu.demacia1314.codex.CoreProcess.obj;

/** IME-backed native fields. No uncommitted file edit is discarded on a failed save. */
final class CoreInputs {
    private final CoreHost host;
    private final String thread;
    private final AlertDialog window;
    private final KeyboardDismiss closing;
    private final EditText name, text;
    private boolean saving;
    private int dp(int n){return Math.round(n*host.getResources().getDisplayMetrics().density);}
    private EditText field(String hint,int max,boolean multiline) {
        EditText e=new EditText(host);
        e.setFilters(new InputFilter[]{new InputFilter.LengthFilter(max)});
        e.setHint(hint);
        e.setInputType(InputType.TYPE_CLASS_TEXT|InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS|
            (multiline?InputType.TYPE_TEXT_FLAG_MULTI_LINE:0));
        e.setImeOptions(EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING|EditorInfo.IME_FLAG_NO_EXTRACT_UI);
        e.setSingleLine(!multiline);
        host.styleField(e);
        if(multiline)e.setTextSize(15);
        if(multiline){
            e.setGravity(Gravity.TOP|Gravity.START);
            e.setTypeface(Typeface.MONOSPACE);
            e.setVerticalScrollBarEnabled(true);
        }
        return e;
    }
    CoreInputs(CoreHost a,CoreProcess core,JSONObject req) throws JSONException {
        host=a;
        thread=req.getString("thread");
        String kind=req.getString("kind");
        boolean file=kind.equals("fileSave"),recurring=kind.equals("interval");
        boolean plugins=kind.equals("pluginSearch"),online=plugins && req.optBoolean("online");
        boolean search=plugins || kind.equals("search");
        String title, label=a.tr("保存","Save"), hint;
        switch(kind){
            case "fileSave": title=a.tr("项目文件","Project file");hint=a.tr("文件名","File name");break;
            case "pluginSearch": title=a.tr("搜索插件","Search plugins");hint=online?a.tr("插件关键词","Plugin keywords"):a.tr("名称或来源","Name or source");label=a.tr("搜索","Search");break;
            case "search": title=a.tr("搜索历史","Search history");hint=a.tr("对话标题","Chat title");label=a.tr("搜索","Search");break;
            case "rename": title=a.tr("重命名","Rename");hint=a.tr("对话名","Chat title");break;
            case "project": title=a.tr("新建项目","New project");hint=a.tr("项目名","Project name");label=a.tr("打开","Open");break;
            case "gitCommit": title=a.tr("本地提交 · Pocket","Local commit · Pocket");hint=a.tr("提交说明","Commit message");label=a.tr("提交","Commit");break;
            case "interval": title=a.tr("周期任务","Recurring prompt");hint="";label=a.tr("按间隔运行","Run at interval");break;
            default: throw new JSONException("Unknown input");
        }
        LinearLayout body=new LinearLayout(a);
        body.setOrientation(LinearLayout.VERTICAL);
        body.setPadding(dp(18),dp(14),dp(18),dp(4));
        body.setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_NO_EXCLUDE_DESCENDANTS);
        name=field(hint,file?480:(kind.equals("rename")||search)?100:kind.equals("gitCommit")?200:70,false);
        text=field(recurring?a.tr("输入周期任务","Recurring prompt"):a.tr("输入文件内容","File contents"),recurring?4000:131072,true);
        if(!recurring)body.addView(name,-1,dp(48));
        if(file || recurring){
            LinearLayout.LayoutParams p=new LinearLayout.LayoutParams(-1,Math.min(dp(recurring?105:320),
                Math.max(dp(90),a.getResources().getDisplayMetrics().heightPixels/3)));
            p.topMargin=dp(8);
            body.addView(text,p);
        }
        int[] delays={5,15,30,60,120};
        Spinner delay=new Spinner(a);
        if(recurring){
            String[] choices=new String[delays.length];
            for(int i=0;i<delays.length;i++)choices[i]=delays[i]+a.tr(" 分钟"," min");
            delay.setAdapter(new ArrayAdapter<>(a.dialog().getContext(),android.R.layout.simple_spinner_dropdown_item,choices));
            body.addView(delay,-1,dp(48));
        }
        String[] ranges={"global","workspace","personal"};
        if(online){
            String[] labels={a.tr("全部","All"),a.tr("工作区","Workspace"),a.tr("个人","Personal")};
            delay.setAdapter(new ArrayAdapter<>(a.dialog().getContext(),android.R.layout.simple_spinner_dropdown_item,labels));
            for(int i=0;i<ranges.length;i++)if(ranges[i].equals(req.optString("range")))delay.setSelection(i);
            body.addView(delay,-1,dp(48));
        }
        name.setText(req.optString(file?"file":"value"));
        text.setText(req.optString("text"));
        if(file && name.length()!=0)name.setEnabled(false);
        AlertDialog.Builder builder=a.dialog().setTitle(title).setView(body)
            .setNegativeButton(android.R.string.cancel,null).setPositiveButton(label,null);
        if(recurring)builder.setMessage(a.tr("仅当前对话在前台空闲时运行。模型调用可能计费。切换对话或离开应用后停止。",
            "Runs while this chat is idle and visible. Model usage may incur charges. Switching chats or leaving the app stops it."));
        window=builder.create();
        // Keep file and prompt contents private. Names and commit titles
        // already appear in the ordinary project and history surfaces.
        if(file || recurring)window.getWindow().addFlags(WindowManager.LayoutParams.FLAG_SECURE);
        window.getWindow().setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE);
        window.setCanceledOnTouchOutside(false);
        window.show();
        closing=new KeyboardDismiss(host,window);
        window.getButton(AlertDialog.BUTTON_NEGATIVE).setOnClickListener(v->closing.close(null));
        (name.isEnabled()&&!recurring?name:text).requestFocus();
        if(!file)name.selectAll();
        if(search){
            name.setImeOptions(name.getImeOptions()|EditorInfo.IME_ACTION_SEARCH);
            name.setOnEditorActionListener((field,id,event)->{
                if(id!=EditorInfo.IME_ACTION_SEARCH)return false;
                window.getButton(AlertDialog.BUTTON_POSITIVE).performClick();
                return true;
            });
        }
        window.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener(v->{
            if(closing.closing())return;
            String value=name.getText().toString().trim();
            if(!recurring && !search && value.isEmpty()) {name.setError(hint);return;}
            try {
                JSONObject action=obj("op",kind,"thread",thread);
                if(file) {
                    action.put("file",value).put("text",text.getText().toString()).put("hash",req.optString("hash"));
                    saving=true;setEditable(false);
                    core.input(action);
                    return;
                }
                if(recurring) {
                    String message=text.getText().toString().trim();
                    if(message.isEmpty()){text.setError(text.getHint());return;}
                    a.emit(core,obj("type","interval","thread",thread,"minutes",delays[delay.getSelectedItemPosition()],"text",message));
                } else if(plugins)core.input(action.put("name",value).put("key",req.getString("key"))
                    .put("range",online?ranges[Math.max(0,delay.getSelectedItemPosition())]:"global"));
                else if(kind.equals("search"))core.input(action.put("name",value)
                    .put("revision",req.getInt("revision")).put("archived",req.optBoolean("archived")));
                else if(kind.equals("gitCommit"))core.input(action.put("message",value).put("tree",req.getString("tree")));
                else core.input(action.put("name",value));
                closing.close(null);
            } catch(JSONException ex) { a.toast(a.tr("操作失败","Action failed")); }
        });
    }
    private void setEditable(boolean edit) {
        window.getButton(AlertDialog.BUTTON_POSITIVE).setEnabled(edit);
        text.setEnabled(edit);
    }
    void complete(String id,boolean ok) {
        if(!saving || !thread.equals(id))return;
        saving=false;
        if(ok)closing.close(null);
        else {
            setEditable(true);
            text.setError(host.tr("未保存，请检查名称、文件大小或其他修改","Not saved. Check the name, size or conflicting edits."));
        }
    }
    void dismiss(){
        if(!window.isShowing())return;
        View focused=window.getCurrentFocus();
        if(focused!=null) {
            android.view.inputmethod.InputMethodManager manager=host.getSystemService(android.view.inputmethod.InputMethodManager.class);
            if(manager!=null)manager.hideSoftInputFromWindow(focused.getWindowToken(),0);
            focused.clearFocus();
        }
        window.dismiss();
    }
}
