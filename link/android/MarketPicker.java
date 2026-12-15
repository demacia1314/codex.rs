package icu.demacia1314.codex;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.Intent;
import android.net.Uri;
import android.text.format.Formatter;
import android.text.*;
import android.text.style.ForegroundColorSpan;
import java.util.*;
import android.view.View;
import android.widget.*;
import java.io.*;

/** The picker, preview and confirmation belong to one activity and one Core generation. */
final class MarketPicker {
    static final int PICK=725;
    private final CoreHost owner;
    private final CoreProcess core;
    private final String thread, key;
    private AlertDialog preview;
    private Thread worker;
    private MarketZip pending;
    private GitHubMarket source;
    private GitHubMarket.Transfer transfer;
    private String commit="";
    private boolean closed,preparing;

    MarketPicker(CoreHost a,CoreProcess source,String expected,String token) {
        owner=a;core=source;thread=expected;key=token;
    }
    void open(){
        Intent intent=new Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE)
            .setType("*/*").putExtra(Intent.EXTRA_LOCAL_ONLY,true)
            .putExtra(Intent.EXTRA_MIME_TYPES,new String[]{"application/zip","application/x-zip-compressed"});
        try {owner.startActivityForResult(intent,PICK);}
        catch(RuntimeException failed){close();owner.toast(owner.tr("无法打开文件选择器","File picker unavailable"));}
    }
    void repository(GitHubMarket target){
        if(closed)return;
        if(target==null || owner.isFinishing() || owner.isDestroyed() || owner.running() || PhoneUse.active(owner)){
            close();
            return;
        }
        boolean update=target.updating();
        AlertDialog.Builder form=owner.dialog().setTitle(update?owner.tr("检查更新","Check for updates"):
            owner.tr("从 GitHub 添加","Add from GitHub"));
        EditText url=new EditText(owner);
        FrameLayout fields=new FrameLayout(owner);
        if(update)form.setMessage(target.repo+"  ·  "+target.revision.substring(0,8)+"\n\n"+
            owner.tr("下载默认分支的内容以预览变更？","Preview the latest revision on the default branch?"));
        else {
            int px=Math.round(22*owner.getResources().getDisplayMetrics().density);
            fields.setPadding(px,0,px,0);
            url.setSingleLine();
            url.setHint("owner/repository");
            url.setInputType(InputType.TYPE_CLASS_TEXT|InputType.TYPE_TEXT_VARIATION_URI|InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
            url.setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_NO);
            owner.styleField(url);
            fields.addView(url,-1,-2);
            form.setMessage(owner.tr("公开仓库  ·  默认分支  ·  48 MiB 以内",
                "Public repository  ·  Default branch  ·  48 MiB limit")).setView(fields);
        }
        AlertDialog editor=preview=form.setNegativeButton(android.R.string.cancel,null)
            .setPositiveButton(owner.tr("预览","Preview"),null).create();
        editor.setOnDismissListener(d->{if(preview==editor)close();});
        editor.show();
        KeyboardDismiss closing=owner.protectForm(editor);
        editor.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener(v->{
            if(closed || closing.closing())return;
            String repo=update?target.repo:GitHubMarket.parse(url.getText().toString());
            if(repo.isEmpty()){
                url.setError(owner.tr("请输入所有者/仓库名或公开 GitHub HTTPS 链接",
                    "Use owner/repo or a public GitHub HTTPS link"));
                return;
            }
            source=update?target:new GitHubMarket(repo);
            closing.hide(()->{
                fields.setVisibility(View.GONE);
                download();
            });
        });
    }
    private long nextUpdate;
    private void progress(boolean unpacking,long done,long total){
        long now=android.os.SystemClock.uptimeMillis();
        if(done>0 && now<nextUpdate)return;
        nextUpdate=now+180;
        owner.runOnUiThread(()->{
            if(closed || worker==null || preview==null || !preview.isShowing())return;
            String action=preparing?owner.tr("正在解压","Extracting"):
                unpacking?owner.tr("校验插件","Verifying plugins"):
                source==null?owner.tr("正在读取","Reading archive"):owner.tr("下载目录","Downloading archive");
            String status=total>0?"  ·  "+(done*100/total)+"%":
                unpacking?"…":"  ·  "+Formatter.formatShortFileSize(owner,done);
            preview.setMessage(action+status);
        });
    }
    private void download(){
        if(closed || owner.running() || PhoneUse.active(owner)){close();return;}
        transfer=source.new Transfer();
        preview.setTitle(source.repo);
        preview.setMessage(owner.tr("正在检查插件源…","Checking marketplace…"));
        preview.getButton(AlertDialog.BUTTON_POSITIVE).setVisibility(View.INVISIBLE);
        worker=new Thread(()->{
            MarketZip bundle;
            boolean current;
            try{
                bundle=transfer.read(owner.getCacheDir(),this::progress);
                current=bundle==null;
            }catch(Exception failed){bundle=null;current=false;}
            MarketZip loaded=bundle;
            boolean unchanged=current;
            owner.runOnUiThread(()->{
                worker=null;
                if(closed){release(loaded);return;}
                if(loaded==null){
                    if(unchanged)owner.toast(owner.tr("已是最新版本","Already up to date"));
                    else owner.toast(owner.tr("未能读取插件源，请检查网络、公开仓库和插件清单",
                        "Check the connection, public repository and marketplace manifest."));
                    close();return;
                }
                commit=transfer.hash;
                show(loaded);
            });
        },"marketplace-download");
        worker.start();
    }
    void result(int result,Intent data){
        if(closed || worker!=null || preview!=null)return;
        Uri uri=data==null?null:data.getData();
        if(result!=Activity.RESULT_OK || uri==null || !"content".equals(uri.getScheme())){close();return;}
        if(owner.isFinishing() || owner.isDestroyed()){close();return;}
        preview=owner.dialog().setTitle(owner.tr("导入插件源","Import marketplace"))
            .setMessage(owner.tr("正在读取…","Reading archive…"))
            .setPositiveButton(owner.tr("添加插件源","Add source"),null)
            .setNegativeButton(android.R.string.cancel,null).create();
        preview.setOnDismissListener(dialog->close());
        preview.show();
        preview.getButton(AlertDialog.BUTTON_POSITIVE).setVisibility(View.INVISIBLE);
        worker=new Thread(()->{
            MarketZip bundle=null;
            try(InputStream stream=owner.getContentResolver().openInputStream(uri)){
                if(stream!=null)bundle=MarketZip.preview(owner.getCacheDir(),stream,null,-1,this::progress);
            }catch(Exception ignored){if(bundle!=null)bundle.close();bundle=null;}
            MarketZip loaded=bundle;
            owner.runOnUiThread(()->show(loaded));
        },"marketplace-read");
        worker.start();
    }
    private void show(MarketZip bundle){
        worker=null;
        if(closed || !activeForImport()){
            release(bundle);close();
            return;
        }
        if(bundle==null){
            owner.toast(owner.tr("请选择包含本地插件的有效 ZIP，解压后不超过 24 MiB",
                "Choose a local plugin ZIP, up to 24 MiB unpacked."));
            close();
            return;
        }
        pending=bundle;
        boolean update=source!=null && source.updating();
        boolean light=owner.lightMode();
        int mint=light?0xff006d4f:0xff55ecb7;
        int rose=light?0xffb52648:0xffff7d93;
        SpannableStringBuilder summary=new SpannableStringBuilder();
        if(source!=null){
            summary.append(source.repo).append("\n");
            if(update)summary.append(source.revision.substring(0,8)).append(" → ");
            tint(summary,commit.substring(0,8),mint);
            summary.append("\n\n");
        }
        summary.append(String.valueOf(bundle.plugins.size())).append(owner.tr(" 个插件",bundle.plugins.size()==1?" plugin":" plugins")).append("  ·  ")
            .append(Formatter.formatShortFileSize(owner,bundle.bytes)).append("\n");
        Set<String> added=update?source.added(bundle):Collections.emptySet();
        Set<String> removed=update?source.removed(bundle):Collections.emptySet();
        if(added.isEmpty() && removed.isEmpty()){
            summary.append(String.join("\n",bundle.plugins.subList(0,Math.min(5,bundle.plugins.size()))));
            if(bundle.plugins.size()>5)summary.append("\n…");
        }else{
            if(!added.isEmpty())tint(summary,changes("＋ ",added),mint);
            if(!removed.isEmpty()){
                if(!added.isEmpty())summary.append("\n");
                tint(summary,changes("− ",removed),rose);
            }
        }
        if(!bundle.skipped.isEmpty()){
            summary.append("\n\n");
            tint(summary,bundle.skipped.size()+owner.tr(" 个外部插件已跳过",
                bundle.skipped.size()==1?" external plugin skipped":" external plugins skipped"),rose);
            summary.append("\n").append(String.join(", ",bundle.skipped.subList(0,Math.min(3,bundle.skipped.size()))));
            if(bundle.skipped.size()>3)summary.append(" …");
        }
        summary.append("\n\n").append(update?
            owner.tr("仅更新目录，已安装的插件保持原版本。","Updates the catalog only. Installed versions stay unchanged."):
            owner.tr("插件可能运行脚本。请核对来源，安装时会再次确认。",
                "Plugins can run scripts. Check the source. Installation requires confirmation."));
        String title=update?owner.tr("更新插件源","Update source"):owner.tr("添加插件源","Add source");
        preview.setTitle(bundle.name);
        preview.setMessage(summary);
        Button ok=preview.getButton(AlertDialog.BUTTON_POSITIVE);
        ok.setText(title);
        ok.setVisibility(View.VISIBLE);
        ok.setOnClickListener(v->{
            if(closed || pending!=bundle || worker!=null)return;
            if(!activeForImport()){close();return;}
            pending=null;
            ok.setVisibility(View.INVISIBLE);
            preview.setMessage(owner.tr("正在解压…","Extracting…"));
            preparing=true;
            worker=new Thread(()->{
                try{bundle.prepare(this::progress);}
                catch(IOException|RuntimeException failed){
                    bundle.close();
                    owner.runOnUiThread(()->{
                        worker=null;
                        if(!closed && activeForImport())
                            owner.toast(owner.tr("解压失败，请检查存储空间和压缩包","Check free space and archive integrity."));
                        close();
                    });
                    return;
                }
                owner.runOnUiThread(()->{
                    worker=null;
                    if(!closed && activeForImport())core.importMarket(thread,key,bundle,source,commit);
                    else release(bundle);
                    close();
                });
            },"marketplace-extract");
            worker.start();
        });
    }
    private boolean activeForImport(){
        return !owner.isFinishing() && !owner.isDestroyed() && !owner.running() &&
            !PhoneUse.active(owner) && preview!=null && preview.isShowing();
    }
    private static String changes(String sign,Set<String> ids){
        List<String> list=new ArrayList<>(ids);
        return sign+String.join("\n"+sign,list.subList(0,Math.min(list.size(),3)))+
            (ids.size()>3?"  … ("+ids.size()+")":"");
    }
    private static void tint(SpannableStringBuilder text,String part,int color){
        int start=text.length();text.append(part);
        text.setSpan(new ForegroundColorSpan(color),start,text.length(),Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
    }
    private static void release(MarketZip bundle){
        if(bundle!=null)bundle.closeLater();
    }
    void close(){
        if(closed)return;
        closed=true;
        if(transfer!=null)transfer.cancel();
        if(worker!=null)worker.interrupt();
        if(preview!=null)preview.dismiss();
        release(pending);pending=null;
    }
    boolean active(){return !closed;}
}
