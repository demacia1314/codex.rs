package icu.demacia1314.codex;

import android.graphics.*;
import android.media.MediaMetadataRetriever;
import android.os.Build;
import android.util.Base64;
import java.io.*;
import java.net.*;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import org.json.*;
import static icu.demacia1314.codex.CoreProcess.obj;

// Only native picker results registered with the current Core host can be submitted.
final class LocalMedia {
    final File file;
    final String name, kind, thread, token;
    final int seconds;
    private volatile boolean cancelled;
    private volatile HttpURLConnection active;

    void cancel() {
        cancelled=true;
        HttpURLConnection connection=active;
        if(connection!=null){
            // Some platform stacks take their I/O lock in disconnect().
            // Keep cancellation responsive even for a stalled upload.
            new Thread(()->{
                try {connection.disconnect();} catch(RuntimeException ignored){}
            },"Cancel voice upload").start();
        }
    }
    private void check() throws InterruptedIOException {
        if(cancelled || Thread.currentThread().isInterrupted())throw new InterruptedIOException();
    }
    LocalMedia(JSONArray event,String thread,String token) throws JSONException {
        this.thread=thread; this.token=token;
        file=new File(event.getString(2));
        name=event.getString(3);
        String mime=event.optString(5);
        seconds=event.optInt(6);
        kind=seconds>0?"voice":mime.startsWith("video/")?"video":
            mime.startsWith("image/")?"image":"text";
    }
    private static void image(JSONArray inputs,Bitmap bitmap) throws Exception {
        if(bitmap==null) throw new IOException();
        try {
            ByteArrayOutputStream bytes=new ByteArrayOutputStream();
            if(!bitmap.compress(Bitmap.CompressFormat.JPEG,86,bytes) || bytes.size()>3000000) throw new IOException();
            inputs.put(obj("type","image","url","data:image/jpeg;base64,"+Base64.encodeToString(bytes.toByteArray(),Base64.NO_WRAP)));
        } finally {bitmap.recycle();}
    }
    String prepare(JSONArray inputs,String prompt,ModelPool.Profile profile) throws Exception {
        check();
        if(!file.isFile() || file.length()==0 || file.length()>(48L<<20)) throw new IOException();
        String label="["+name+"]";
        switch(kind) {
            case "voice": label=transcribe(profile);break;
            case "video":
                frames(inputs);
                label+=" · 4 frames"; break;
            case "image":
                BitmapFactory.Options opts=new BitmapFactory.Options();
                opts.inJustDecodeBounds=true;
                BitmapFactory.decodeFile(file.getPath(),opts);
                if(opts.outWidth<=0 || opts.outHeight<=0) throw new IOException();
                opts.inJustDecodeBounds=false;opts.inSampleSize=1;
                while(Math.max(opts.outWidth,opts.outHeight)/opts.inSampleSize>2048) opts.inSampleSize*=2;
                image(inputs,CaptureBridge.orient(BitmapFactory.decodeFile(file.getPath(),opts),file));
                break;
            default:
                if(file.length()>131072) throw new IOException();
                byte[] bytes=new byte[(int)file.length()];
                try(DataInputStream in=new DataInputStream(new FileInputStream(file))){in.readFully(bytes);}
                String contents=StandardCharsets.UTF_8.newDecoder().decode(ByteBuffer.wrap(bytes)).toString();
                if(contents.indexOf(0)>=0) throw new IOException();
                label+="\n"+contents;
        }
        return prompt.isEmpty()?label:prompt+"\n"+label;
    }
    // API 26 can only decode at source resolution. Process and release
    // one frame at a time and reject dimensions too large for that path.
    private static final int SIDE=800;
    private static Bitmap frame(MediaMetadataRetriever source,long at,int option) throws IOException {
        if(Build.VERSION.SDK_INT>=27)return source.getScaledFrameAtTime(at,option,SIDE,SIDE);
        Bitmap decoded=source.getFrameAtTime(at,option);
        if(decoded==null)throw new IOException();
        int width=decoded.getWidth(), height=decoded.getHeight(), longest=Math.max(width,height);
        if(longest<=SIDE)return decoded;
        try {
            return Bitmap.createScaledBitmap(decoded,
                Math.max(1,Math.round(width*(float)SIDE/longest)),
                Math.max(1,Math.round(height*(float)SIDE/longest)),true);
        } finally {decoded.recycle();}
    }
    private void frames(JSONArray inputs) throws Exception {
        MediaMetadataRetriever video=new MediaMetadataRetriever();
        try {
            video.setDataSource(file.getPath());
            long ms=Long.parseLong(video.extractMetadata(MediaMetadataRetriever.METADATA_KEY_DURATION));
            int width=Integer.parseInt(video.extractMetadata(MediaMetadataRetriever.METADATA_KEY_VIDEO_WIDTH));
            int height=Integer.parseInt(video.extractMetadata(MediaMetadataRetriever.METADATA_KEY_VIDEO_HEIGHT));
            long pixels=(long)width*height;
            if(ms<=0 || ms>Long.MAX_VALUE/1000 || width<=0 || height<=0 ||
                (Build.VERSION.SDK_INT<27 && pixels>9_000_000))throw new IOException();
            // Short clips can have just one keyframe. Sample across the
            // clip, but avoid long seeks through high-resolution GOPs.
            int option=ms<=30_000 && pixels<=2_500_000
                ?MediaMetadataRetriever.OPTION_CLOSEST:MediaMetadataRetriever.OPTION_CLOSEST_SYNC;
            for(int i=0;i<4;i++) {
                check();
                image(inputs,frame(video,ms*125*(2*i+1),option));
            }
        } finally {video.release();}
    }
    static String transcript(JSONObject result) throws IOException {
        Object raw=result.opt("text");
        if(!(raw instanceof String))throw new IOException();
        String text=((String)raw).trim();
        if(text.isEmpty() || text.length()>32000 || text.indexOf(0)>=0)throw new IOException();
        return text;
    }
    private String transcribe(ModelPool.Profile profile) throws Exception {
        if (profile==null || file.length()>3000000) throw new IOException();
        HttpURLConnection c=NetworkRoute.open(new URL(profile.base+"/audio/transcriptions"));
        String marker="codex-"+token;
        byte[] header=("--"+marker+"\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\ngpt-transcribe\r\n--"
            +marker+"\r\nContent-Disposition: form-data; name=\"file\"; filename=\"speech.wav\"\r\nContent-Type: audio/wav\r\n\r\n").getBytes(StandardCharsets.US_ASCII);
        byte[] end=("\r\n--"+marker+"--\r\n").getBytes(StandardCharsets.US_ASCII);
        try {
            active=c;
            check();
            c.setRequestMethod("POST");c.setUseCaches(false);c.setDoOutput(true);
            c.setConnectTimeout(9000);c.setReadTimeout(18000);
            c.setInstanceFollowRedirects(false);
            c.setRequestProperty("Authorization","Bearer "+profile.secret);
            c.setRequestProperty("Content-Type","multipart/form-data; boundary="+marker);
            c.setFixedLengthStreamingMode(header.length+file.length()+end.length);
            try(OutputStream out=c.getOutputStream(); InputStream in=new FileInputStream(file)) {
                check();
                out.write(header);
                byte[] buf=new byte[16384];
                for(int n;(n=in.read(buf))>=0;){check();out.write(buf,0,n);}
                check();
                out.write(end);
            }
            check();
            if(c.getResponseCode()!=200) throw new IOException();
            try (InputStream in=c.getInputStream()) {
                ByteArrayOutputStream data=new ByteArrayOutputStream();
                byte[] buf=new byte[8192];
                for(int n;(n=in.read(buf))>=0;) {
                    check();
                    if(data.size()+n>524288) throw new IOException();
                    data.write(buf,0,n);
                }
                return transcript(new JSONObject(data.toString("UTF-8")));
            }
        } finally { active=null;c.disconnect(); }
    }
}
