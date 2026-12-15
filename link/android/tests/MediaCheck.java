package icu.demacia1314.codex;

import android.graphics.*;
import android.util.Base64;
import java.io.*;
import java.util.Arrays;
import org.json.*;
import static icu.demacia1314.codex.CoreProcess.obj;

/** Exercise Android's real JSON and media APIs without picking a personal file. */
final class MediaCheck {
    static void transcripts() throws Exception {
        String ok=LocalMedia.transcript(obj("text","   测试 audio 演示\n"));
        if(!ok.equals("测试 audio 演示"))throw new AssertionError("transcript was altered");
        char[] longText=new char[32001];
        Arrays.fill(longText,'a');
        for(Object invalid:new Object[]{null,JSONObject.NULL,false,1,new JSONArray(),new JSONObject(),
                " \r \t\n","A\u0000B",new String(longText)}) {
            try {
                LocalMedia.transcript(obj("text",invalid));
                throw new AssertionError("bad transcript accepted");
            } catch(IOException rejected) {}
        }
    }
    static void video(android.content.Context context) throws Exception {
        File clip=new File(context.getCacheDir(),"clip.mp4");
        try(InputStream from=context.getAssets().open("clip.mp4");OutputStream to=new FileOutputStream(clip)){
            byte[] buffer=new byte[65536];
            for(int n;(n=from.read(buffer))>=0;)to.write(buffer,0,n);
        }
        JSONArray attachment=new JSONArray().put("ok").put("id").put(clip.getPath()).put("clip.mp4")
                .put(0).put("video/mp4");
        LocalMedia video=new LocalMedia(attachment,"chat","test");
        JSONArray images=new JSONArray();
        String prompt=video.prepare(images,"sample",null);
        if(!"sample\n[clip.mp4] · 4 frames".equals(prompt) || images.length()!=4)
            throw new AssertionError("wrong media label or frame count");
        int[] colors={Color.RED,Color.GREEN,Color.BLUE,Color.YELLOW};
        String prefix="data:image/jpeg;base64,";
        for(int i=0;i<4;i++){
            JSONObject image=images.getJSONObject(i);
            String data=image.getString("url");
            if(!data.startsWith(prefix) || !"image".equals(image.getString("type")))throw new AssertionError();
            byte[] decoded=Base64.decode(data.substring(prefix.length()),Base64.NO_WRAP);
            Bitmap b=BitmapFactory.decodeByteArray(decoded,0,decoded.length);
            if(b==null)throw new AssertionError("invalid JPEG");
            try {
                if(b.getWidth()!=800 || b.getHeight()!=450)
                    throw new AssertionError("aspect ratio lost: "+b.getWidth()+" x "+b.getHeight());
                int c=b.getPixel(400,225),expected=colors[i];
                if(Math.abs(Color.red(c)-Color.red(expected))>20
                        || Math.abs(Color.green(c)-Color.green(expected))>20
                        || Math.abs(Color.blue(c)-Color.blue(expected))>20)
                    throw new AssertionError("frame "+i+" was "+Integer.toHexString(c));
            } finally {b.recycle();}
        }
        android.util.Log.i("PocketLifecycle","video ready "+context.getPackageName());
    }
}
