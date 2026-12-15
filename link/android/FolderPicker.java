package icu.demacia1314.codex;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.*;
import android.content.res.AssetFileDescriptor;
import android.database.Cursor;
import android.net.Uri;
import android.os.CancellationSignal;
import android.os.SystemClock;
import android.provider.DocumentsContract;
import android.provider.DocumentsContract.Document;
import android.text.format.Formatter;
import java.io.*;
import java.util.*;
import org.json.JSONException;

/** Activity-owned, one-shot folder selection. Never holds a persisted URI
 * grant. A cancelled or stale result cannot navigate a different chat. */
final class FolderPicker implements ProjectImport.Source {
    static final int PICK=726;
    private static final String[] COLUMNS={Document.COLUMN_DOCUMENT_ID,Document.COLUMN_DISPLAY_NAME,
        Document.COLUMN_MIME_TYPE,Document.COLUMN_SIZE};
    private final CoreHost host;
    private final CoreProcess core;
    private final String thread;
    private final CancellationSignal signal=new CancellationSignal();
    private Uri tree;
    private AlertDialog progress;
    private volatile boolean closed;
    private volatile Thread worker;
    private long last;

    FolderPicker(CoreHost owner,CoreProcess source,String id) {
        host=owner;core=source;thread=id;
    }
    boolean active(){return !closed;}
    void open() {
        Intent intent=new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE)
            .putExtra(Intent.EXTRA_LOCAL_ONLY,true)
            .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
        try {host.startActivityForResult(intent,PICK);}
        catch(RuntimeException error){finish(null,host.tr("无法打开文件夹选择器","Folder picker unavailable"));}
    }
    void result(int result,Intent data) {
        if(closed || worker!=null)return;
        if(result!=Activity.RESULT_OK){close();return;}
        tree=data==null?null:data.getData();
        if(tree==null || !"content".equals(tree.getScheme()) || !DocumentsContract.isTreeUri(tree)
                || PhoneUse.active(host) || !host.ownsFolderPicker(this,core)) {
            finish(null,host.tr("请重新选择文件夹","Choose the folder again"));return;
        }
        progress=host.dialog().setTitle(host.tr("正在导入项目","Importing project"))
            .setMessage(host.tr("正在读取文件夹…","Reading folder…"))
            .setNegativeButton(android.R.string.cancel,(d,w)->close()).create();
        progress.setOnCancelListener(d->close());
        progress.setCanceledOnTouchOutside(false);
        progress.show();
        worker=new Thread(this::copy,"project-import");
        worker.start();
    }
    private void copy() {
        try {
            String root=DocumentsContract.getTreeDocumentId(tree);
            Uri uri=DocumentsContract.buildDocumentUriUsingTree(tree,root);
            ProjectImport.Document folder;
            try(Cursor cursor=query(uri)) {
                if(!cursor.moveToFirst())throw new IOException();
                folder=entry(cursor);
                if(!root.equals(folder.id) || cursor.moveToNext())throw new IOException();
            }
            File projects=new File(host.getNoBackupFilesDir(),"core/projects");
            String created=ProjectImport.run(this,folder,projects,host.getCacheDir());
            host.runOnUiThread(()->finish(created,null));
        } catch(ProjectImport.Limit large) {
            host.runOnUiThread(()->finish(null,host.tr("项目过大，请选择子文件夹（最多 4096 项、128 MiB）",
                "Choose a smaller folder (4,096 entries and 128 MiB max)")));
        } catch(Exception error) {
            host.runOnUiThread(()->finish(null,host.tr("未能导入，请检查文件访问权限和可用空间",
                "Import failed. Check folder access and available space.")));
        }
    }
    private Cursor query(Uri uri)throws IOException {
        Cursor c=host.getContentResolver().query(uri,COLUMNS,null,null,null,signal);
        if(c==null)throw new IOException();
        if(c.getExtras().getBoolean(DocumentsContract.EXTRA_LOADING) ||
                c.getExtras().getString(DocumentsContract.EXTRA_ERROR)!=null) {
            c.close();throw new IOException();
        }
        return c;
    }
    private ProjectImport.Document entry(Cursor c)throws IOException {
        if(c.isNull(0) || c.isNull(1) || c.isNull(2))throw new IOException();
        return new ProjectImport.Document(c.getString(0),c.getString(1),
            Document.MIME_TYPE_DIR.equals(c.getString(2)),c.isNull(3)?-1:c.getLong(3));
    }
    @Override public List<ProjectImport.Document> children(String id,int remaining) throws IOException {
        ArrayList<ProjectImport.Document> docs=new ArrayList<>();
        try(Cursor c=query(DocumentsContract.buildChildDocumentsUriUsingTree(tree,id))) {
            while(c.moveToNext()) {
                if(docs.size()>=remaining)throw new ProjectImport.Limit();
                docs.add(entry(c));
            }
        }
        return docs;
    }
    @Override public InputStream open(String id)throws IOException {
        Uri file=DocumentsContract.buildDocumentUriUsingTree(tree,id);
        AssetFileDescriptor fd=host.getContentResolver().openAssetFileDescriptor(file,"r",signal);
        if(fd==null)throw new IOException();
        try {return fd.createInputStream();}
        catch(IOException error) {fd.close();throw error;}
    }
    @Override public void progress(int entries,long bytes)throws InterruptedIOException {
        if(closed || Thread.currentThread().isInterrupted())throw new InterruptedIOException();
        long now=SystemClock.elapsedRealtime();
        if(now-last<120)return;
        last=now;
        host.runOnUiThread(()->{
            if(!closed && progress!=null)progress.setMessage(entries+host.tr(" 项"," items")+"  ·  "+
                Formatter.formatFileSize(host,bytes));
        });
    }
    private void finish(String name,String failure) {
        if(closed)return;
        boolean current=host.ownsFolderPicker(this,core);
        close();
        if(!current)return;
        if(failure!=null){host.toast(failure);return;}
        if(PhoneUse.active(host)){host.toast(host.tr("已导入本机项目","Imported to device projects"));return;}
        try {core.input(CoreProcess.obj("op","project","thread",thread,"name",name));}
        catch(JSONException ignored) {host.toast(host.tr("请从本机项目打开","Open from device projects"));}
    }
    void close() {
        if(closed)return;
        closed=true;
        if(progress!=null)progress.dismiss();
        progress=null;
        if(worker!=null) {
            worker.interrupt();
            // A remote DocumentsProvider's cancellation can block the caller.
            if(worker.isAlive())new Thread(signal::cancel,"cancel-folder-read").start();
        }
    }
}
