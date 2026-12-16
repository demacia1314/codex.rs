package icu.demacia1314.codex;

import android.content.Context;
import android.util.AtomicFile;
import java.io.*;
import java.nio.charset.StandardCharsets;
import java.util.*;
import javax.crypto.Cipher;
import javax.crypto.spec.GCMParameterSpec;
import org.json.*;
import static icu.demacia1314.codex.CoreProcess.obj;

/** One authenticated document in noBackupFilesDir. Never persist thread IDs,
 * live route tokens, login sessions, or credentials in Link preferences. */
final class ProviderStore {
    private static final String KEY="codex.providers.v1";
    private final AtomicFile file;
    private boolean unreadable;
    ProviderStore(Context app){
        file=new AtomicFile(new File(app.getNoBackupFilesDir(),"providers.gcm"));
    }
    private static Cipher cipher()throws Exception{return Cipher.getInstance("AES/GCM/NoPadding");}
    synchronized ModelPool load()throws Exception {
        ModelPool pool=new ModelPool();
        if(!file.getBaseFile().exists())return pool;
        unreadable=true;
        byte[] blob=file.readFully();
        if(blob.length<28)throw new IOException();
        Cipher c=cipher();
        c.init(Cipher.DECRYPT_MODE,LinkActivity.storageKey(KEY),new GCMParameterSpec(128,blob,0,12));
        byte[] plain=c.doFinal(blob,12,blob.length-12);
        try{
            JSONObject saved=new JSONObject(new String(plain,StandardCharsets.UTF_8));
            ProviderTransfer.Result result=ProviderTransfer.perform(pool,
                obj("replace",true,"document",saved.getString("profiles")),"");
            if(!result.status.equals("ok"))throw new IOException();
            int index=saved.getInt("selected");
            pool.restoreSelection(index<0?null:pool.list().get(index),saved.getBoolean("rotate"));
            unreadable=false;
            return pool;
        }finally{Arrays.fill(plain,(byte)0);}
    }
    synchronized boolean save(ModelPool pool){
        if(unreadable)return false;
        FileOutputStream out=null;
        try {
            List<ModelPool.Profile> entries=pool.list();
            if(entries.isEmpty()){
                file.delete();
                return !file.getBaseFile().exists();
            }
            ProviderTransfer.Result result=ProviderTransfer.perform(pool,new JSONObject(),"");
            if(!result.status.equals("ok"))return false;
            // Export groups keys by origin. Resolve the selected profile
            // against the serialized order, never a host name alone.
            ModelPool round=new ModelPool();
            if(!ProviderTransfer.perform(round,obj("replace",true,"document",result.data),"").status.equals("ok"))return false;
            int selected=-1;
            if(pool.selected()!=null){
                for(ModelPool.Profile p:round.list()){
                    selected++;
                    if(p.matches(pool.selected()))break;
                }
                if(selected<0 || !round.list().get(selected).matches(pool.selected()))return false;
            }
            byte[] plain=obj("profiles",result.data,"selected",selected,"rotate",pool.rotation())
                .toString().getBytes(StandardCharsets.UTF_8);
            Cipher c=cipher();
            byte[] sealed;
            try{
                c.init(Cipher.ENCRYPT_MODE,LinkActivity.storageKey(KEY));
                sealed=c.doFinal(plain);
            }finally{Arrays.fill(plain,(byte)0);}
            if(c.getIV().length!=12)return false;
            out=file.startWrite();
            out.write(c.getIV());out.write(sealed);
            file.finishWrite(out);
            return true;
        }catch(Exception failed){
            if(out!=null)file.failWrite(out);
            return false;
        }
    }
}
