package icu.demacia1314.codex;

import android.app.Activity;
import android.content.Intent;
import android.graphics.Typeface;
import android.net.Uri;
import android.widget.Toast;
import java.io.*;
import java.nio.file.*;
import java.util.Locale;
import java.util.concurrent.atomic.AtomicBoolean;

/** An optional personal CJK typeface, separate from chat attachments and backups. */
final class LocalTypeface {
    private static final int PICK = 724;
    private static final int MAX = 32 * 1024 * 1024;
    private static final AtomicBoolean busy = new AtomicBoolean();
    private final LinkActivity owner;
    private volatile Typeface face;
    private static native boolean select(String path);

    LocalTypeface(LinkActivity owner) {this.owner=owner;}
    private File file() {return new File(owner.getNoBackupFilesDir(),"ui-typeface.ttc");}
    String path() {File f=file();return f.isFile()?f.getPath():"";}
    Typeface current() {
        if(face!=null)return face;
        try {
            String p=path();
            if(p.isEmpty()){
                for(String name:new String[]{"msyh.ttc","msyh.ttf","MicrosoftYaHei.ttf"}){
                    File f=new File("/system/fonts",name);
                    if(f.isFile()){p=f.getPath();break;}
                }
            }
            if(!p.isEmpty())face=new Typeface.Builder(p).setTtcIndex(0).build();
        }catch(RuntimeException ignored){}
        if(face==null)face=Typeface.DEFAULT;
        return face;
    }
    private void notifyUser(String zh,String en){
        owner.runOnUiThread(()->{
            if(!owner.isDestroyed() && !owner.isFinishing())Toast.makeText(owner,
                Locale.getDefault().getLanguage().equals("zh")?zh:en,Toast.LENGTH_SHORT).show();
        });
    }
    void choose(boolean useFile){
        if(busy.get())return;
        if(!useFile){replace(null);return;}
        Intent open=new Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE)
                .setType("*/*").putExtra(Intent.EXTRA_LOCAL_ONLY,true);
        try{owner.startActivityForResult(open,PICK);}
        catch(RuntimeException e){notifyUser("无法打开文件选择器","File picker unavailable");}
    }
    boolean result(int code,int outcome,Intent data){
        if(code!=PICK)return false;
        if(outcome==Activity.RESULT_OK && data!=null && data.getData()!=null
                && "content".equals(data.getData().getScheme()))replace(data.getData());
        return true;
    }
    private void replace(Uri input) {
        if(!busy.compareAndSet(false,true))return;
        new Thread(()->{
            File pending=null;
            boolean preview=false;
            try{
                if(input==null){
                    Files.deleteIfExists(file().toPath());
                    select("");
                    face=null;
                    notifyUser("已恢复系统字体","Restored system typeface");
                    return;
                }
                pending=File.createTempFile("face-",".tmp",owner.getCacheDir());
                try(InputStream in=owner.getContentResolver().openInputStream(input);
                    FileOutputStream out=new FileOutputStream(pending)){
                    if(in==null)throw new IOException();
                    byte[] buf=new byte[65536];
                    int count=0;
                    for(int n;(n=in.read(buf))!=-1;){
                        if(n<=0 || n>MAX-count)throw new IOException();
                        count+=n;
                        out.write(buf,0,n);
                    }
                    if(count<64)throw new IOException();
                }
                if(owner.isDestroyed() || owner.isFinishing() || !select(pending.getPath()))throw new IOException();
                preview=true;
                Typeface next=new Typeface.Builder(pending).setTtcIndex(0).build();
                if(next==null)throw new IOException();
                Files.move(pending.toPath(),file().toPath(),StandardCopyOption.ATOMIC_MOVE,StandardCopyOption.REPLACE_EXISTING);
                face=next;
                notifyUser("已应用本机字体","Local typeface applied");
            }catch(Exception e){
                if(preview)select(path());
                notifyUser("请选择 32 MiB 内、含中文字形的 TTF 或 TTC","Choose a CJK TTF or TTC up to 32 MiB");
            }finally{
                if(pending!=null)pending.delete();
                busy.set(false);
            }
        },"ui-typeface").start();
    }
}
