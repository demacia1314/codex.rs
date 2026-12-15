package icu.demacia1314.codex;

import android.content.Context;
import android.content.SharedPreferences;
import android.util.Base64;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.util.LinkedHashMap;
import org.json.*;

/** Rehydrate the user's caption from a prepared Core message without exposing
 * transcription text or file contents in the composer. No content, local file
 * path, playback permission or provider key is persisted here. */
final class AttachmentLabels {
    private final SharedPreferences store;
    private final LinkedHashMap<String,JSONObject> recent=new LinkedHashMap<>();
    private static final int MAX=256;
    AttachmentLabels(Context owner) {
        store=owner.getSharedPreferences("pocket-captions",Context.MODE_PRIVATE);
        try {
            JSONArray data=new JSONArray(store.getString("items","[]"));
            for(int i=Math.max(0,data.length()-MAX);i<data.length();i++){
                JSONObject item=data.getJSONObject(i);
                recent.put(item.getString("turn"),item);
            }
        }catch(Exception ignored){recent.clear();}
    }
    private static String signature(String text) throws Exception {
        return Base64.encodeToString(MessageDigest.getInstance("SHA-256")
            .digest(text.getBytes(StandardCharsets.UTF_8)),Base64.NO_WRAP);
    }
    static String display(String name,boolean zh) {
        if(name.matches("(?i)voice-[0-9]{1,2}s-[a-z0-9_-]+\\.wav")){
            int end=name.indexOf('s',6);
            if(end>6)return (zh?"语音":"Voice")+" · "+name.substring(6,end)+"″";
        }
        return name;
    }
    String title(JSONObject thread,boolean zh) {
        if(!thread.isNull("name"))return thread.optString("name");
        String id=thread.optString("id");
        for(JSONObject value:recent.values()){
            if(id.equals(value.optString("first")) && !id.isEmpty())return display(value.optString("name"),zh);
        }
        return thread.optString("preview","").split("\n",2)[0];
    }
    void put(String turn,String caption,String name,String prepared,String first) {
        if(name.isEmpty() || name.length()>256 || turn.isEmpty() || prepared==null ||
            !prepared.startsWith(caption))return;
        try {
            recent.put(turn,CoreProcess.obj("turn",turn,"name",name,"n",caption.length(),"digest",signature(prepared),"first",first));
            while(recent.size()>MAX)recent.remove(recent.keySet().iterator().next());
            store.edit().putString("items",new JSONArray(recent.values()).toString()).apply();
        }catch(Exception ignored){ /* optional presentation metadata */ }
    }
    JSONObject row(String turn,String prepared) throws JSONException {
        JSONObject row=CoreProcess.obj("turnId",turn,"text",prepared,"user",true);
        JSONObject item=recent.get(turn);
        if(item==null)return row;
        try {
            int n=item.getInt("n");
            if(n>=0 && n<=prepared.length() && item.getString("digest").equals(signature(prepared))) {
                row.put("files",new JSONArray().put(item.getString("name")));
                row.put("text",prepared.substring(0,n));
            }
        }catch(Exception ignored){ /* retain the verified history verbatim */ }
        return row;
    }
}
