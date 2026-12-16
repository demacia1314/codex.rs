package icu.demacia1314.codex;

import android.app.*;
import android.graphics.Typeface;
import android.text.InputType;
import android.view.*;
import android.view.inputmethod.EditorInfo;
import android.widget.*;
import java.io.*;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.*;
import java.util.concurrent.atomic.AtomicReference;

// Interactive local input only. No command string, clipboard, output, history
// or command submission is exposed on the Link or model tool channel.
final class ProjectConsole {
    private final CoreHost owner;
    private final File cwd;
    private final boolean day;
    private final int ink, accent;
    private final TextView output;
    private final ScrollView scroll;
    private final EditText input;
    private final Button send;
    private final AlertDialog window;
    private final ScheduledExecutorService timer=Executors.newSingleThreadScheduledExecutor();
    private final AtomicReference<Process> running=new AtomicReference<>();
    private volatile boolean closed;
    private volatile int generation;
    private int dp(int size) {return Math.round(size*owner.getResources().getDisplayMetrics().density);}
    ProjectConsole(CoreHost a,File dir,boolean light) {
        owner=a;cwd=dir;day=light;
        ink=day?0xff141926:0xfff0f4f8;
        accent=day?0xff00785a:0xff35ed96;
        LinearLayout box=new LinearLayout(a);
        box.setOrientation(LinearLayout.VERTICAL);
        box.setPadding(dp(12),dp(14),dp(12),dp(12));
        box.setBackgroundColor(day?0xffffffff:0xff0d1015);
        TextView title=new TextView(a);
        title.setText("❯_   Android   /   "+cwd.getName());
        title.setTextColor(accent);title.setTypeface(Typeface.MONOSPACE,Typeface.BOLD);
        title.setTextSize(15);box.addView(title);
        scroll=new ScrollView(a);
        output=new TextView(a);output.setTextColor(ink);output.setTextSize(13);
        output.setTextIsSelectable(true);output.setTypeface(Typeface.MONOSPACE);
        output.setPadding(0,dp(14),0,dp(10));
        output.setText(a.tr("仅运行手动输入的命令，使用本应用权限。","Manual commands run with this app’s permissions.")+"\n");
        scroll.addView(output);
        box.addView(scroll,-1,Math.min(dp(288),a.getResources().getDisplayMetrics().heightPixels/3));
        LinearLayout bar=new LinearLayout(a);
        input=new EditText(a);input.setTextColor(ink);input.setHintTextColor(day?0xff556178:0xff8e9baa);
        input.setHint("sh  ›");input.setSingleLine(true);input.setTypeface(Typeface.MONOSPACE);
        input.setInputType(InputType.TYPE_CLASS_TEXT|InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
        input.setImeOptions(EditorInfo.IME_ACTION_GO|EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING);
        input.setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_NO_EXCLUDE_DESCENDANTS);
        input.setOnEditorActionListener((v,id,e)->{
            if(id!=EditorInfo.IME_ACTION_GO) return false;
            if(input.isEnabled()) submit();
            return true;
        });
        bar.addView(input,new LinearLayout.LayoutParams(0,-2,1));
        send=new Button(a);send.setTextColor(accent);send.setBackgroundColor(day?0xffdef5ec:0xff0e241c);
        send.setText(a.tr("执行","Run"));
        send.setOnClickListener(v->{if(input.isEnabled()) submit();else cancel();});
        bar.addView(send,dp(74),dp(46));box.addView(bar);
        window=a.dialog().setView(box)
            .setNegativeButton(a.tr("关闭","Close"),null).create();
        window.setOnDismissListener(d->{closed=true;cancel();timer.shutdownNow();});
        window.getWindow().setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE);
        window.show();
    }
    void dismiss(){window.dismiss();}
    private void cancel(){
        ++generation;
        Process p=running.getAndSet(null);
        if(p!=null) p.destroyForcibly();
        if(!closed) ready();
    }
    private void ready() {
        input.setEnabled(true);
        send.setText(owner.tr("执行","Run"));
    }
    private void submit(){
        String cmd=input.getText().toString().trim();
        if(closed || cmd.isEmpty() || cmd.length()>4096 || !input.isEnabled()) return;
        int id=++generation;
        input.setText("");input.setEnabled(false);send.setText(owner.tr("停止","Stop"));
        if(output.length()>32000) output.setText("");
        output.append("\n❯ "+cmd+"\n");
        new Thread(()->{
            Process p=null;
            String result;
            try {
                // Android stores executable files in nativeLibraryDir. Scope
                // the Git loader settings to Git, never to unrelated commands.
                String prelude="git() { LD_LIBRARY_PATH=\"$POCKET_LIB\" "+
                    "LD_PRELOAD=\"$POCKET_LIB/libpocketcrypto.so:$POCKET_LIB/libpocketz.so\" "+
                    "\"$POCKET_LIB/libpocketgit.so\" -c core.hooksPath=/dev/null -c core.fsmonitor=false "+
                    "-c commit.gpgsign=false -c maintenance.auto=false -c gc.auto=0 -c core.quotepath=false "+
                    "--no-pager \"$@\"; }\n";
                ProcessBuilder pb=new ProcessBuilder("/system/bin/sh","-c",prelude+cmd).directory(cwd).redirectErrorStream(true);
                pb.environment().clear();
                pb.environment().put("PATH","/system/bin");
                pb.environment().put("HOME",cwd.getPath());
                pb.environment().put("TMPDIR",owner.getCacheDir().getPath());
                Projects.gitEnvironment(owner,cwd,pb.environment());
                if(closed || id!=generation) return;
                p=pb.start();p.getOutputStream().close();
                if(closed || id!=generation || !running.compareAndSet(null,p)) return;
                Process child=p;
                ScheduledFuture<?> deadline=timer.schedule(()->{
                    if(running.get()==child) child.destroyForcibly();
                },60,TimeUnit.SECONDS);
                try(InputStream stream=p.getInputStream()){
                    ByteArrayOutputStream content=new ByteArrayOutputStream();
                    byte[] b=new byte[4096];
                    int count;
                    while(content.size()<65536 && (count=stream.read(b))>=0) content.write(b,0,count);
                    if(content.size()>=65536) p.destroyForcibly();
                    result=content.toString(StandardCharsets.UTF_8.name())+"\n· "+p.waitFor()+"\n";
                }finally{deadline.cancel(false);}
            }catch(Exception e){result=owner.tr("命令未完成\n","Command interrupted\n");}
            finally{
                if(p!=null){running.compareAndSet(p,null);if(p.isAlive()) p.destroyForcibly();}
            }
            String text=result;
            owner.runOnUiThread(()->{
                if(!closed && generation==id){
                    ready();output.append(text);
                    scroll.post(()->scroll.fullScroll(View.FOCUS_DOWN));
                }
            });
        },"Pocket-terminal").start();
    }
}
