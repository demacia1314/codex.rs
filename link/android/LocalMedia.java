package icu.demacia1314.codex;

import android.graphics.*;
import android.media.MediaMetadataRetriever;
import android.os.Build;
import android.util.Base64;
import java.io.*;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import org.json.*;
import static icu.demacia1314.codex.CoreProcess.obj;

// Only native picker results registered with the current Core host can be submitted.
final class LocalMedia {
    final File file;
    final String name, kind, mime, thread, token;
    final int seconds;
    private volatile boolean cancelled;
    void cancel() { cancelled=true; }
    private void check() throws InterruptedIOException {
        if(cancelled || Thread.currentThread().isInterrupted())throw new InterruptedIOException();
    }
    private static boolean audioName(String n) {
        String s=n==null?"":n.toLowerCase(java.util.Locale.ROOT);
        return s.endsWith(".wav") || s.endsWith(".mp3") || s.endsWith(".m4a")
            || s.endsWith(".ogg") || s.endsWith(".flac") || s.endsWith(".aac");
    }
    private static boolean videoName(String n) {
        String s=n==null?"":n.toLowerCase(java.util.Locale.ROOT);
        return s.endsWith(".mp4") || s.endsWith(".m4v") || s.endsWith(".mov")
            || s.endsWith(".webm") || s.endsWith(".mkv") || s.endsWith(".avi");
    }
    static String guessMime(String name, String rawMime, String kind) {
        if(rawMime!=null && !rawMime.isEmpty() && !rawMime.equals("application/octet-stream")) return rawMime;
        String s=name==null?"":name.toLowerCase(java.util.Locale.ROOT);
        if(s.endsWith(".wav")) return "audio/wav";
        if(s.endsWith(".mp3")) return "audio/mpeg";
        if(s.endsWith(".m4a") || s.endsWith(".aac")) return "audio/mp4";
        if(s.endsWith(".ogg")) return "audio/ogg";
        if(s.endsWith(".flac")) return "audio/flac";
        if(s.endsWith(".mp4") || s.endsWith(".m4v")) return "video/mp4";
        if(s.endsWith(".mov")) return "video/quicktime";
        if(s.endsWith(".webm")) return "video/webm";
        if(s.endsWith(".mkv")) return "video/x-matroska";
        if(s.endsWith(".avi")) return "video/x-msvideo";
        if("voice".equals(kind)) return "audio/wav";
        if("video".equals(kind)) return "video/mp4";
        return rawMime==null?"":rawMime;
    }
    boolean isAudio() { return "voice".equals(kind) || "audio".equals(kind); }
    boolean isVideo() { return "video".equals(kind); }
    LocalMedia(JSONArray event,String thread,String token) throws JSONException {
        this.thread=thread; this.token=token;
        file=new File(event.getString(2));
        name=event.getString(3);
        String rawMime=event.optString(5);
        seconds=event.optInt(6);
        kind=seconds>0?"voice"
            :(rawMime.startsWith("audio/") || audioName(name))?"audio"
            :(rawMime.startsWith("video/") || videoName(name))?"video"
            :rawMime.startsWith("image/")?"image":"text";
        mime=guessMime(name,rawMime,kind);
    }
    private static void image(JSONArray inputs,Bitmap bitmap) throws Exception {
        if(bitmap==null) throw new IOException();
        try {
            ByteArrayOutputStream bytes=new ByteArrayOutputStream();
            if(!bitmap.compress(Bitmap.CompressFormat.JPEG,86,bytes) || bytes.size()>3000000) throw new IOException();
            inputs.put(obj("type","image","url","data:image/jpeg;base64,"+Base64.encodeToString(bytes.toByteArray(),Base64.NO_WRAP)));
        } finally {bitmap.recycle();}
    }
    String prepare(JSONArray inputs,String prompt) throws Exception {
        check();
        if(!file.isFile() || file.length()==0 || file.length()>(48L<<20)) throw new IOException();
        String label="["+name+"]";
        switch(kind) {
            case "voice":
            case "audio":
                inputs.put(obj("type","localAudio","path",file.getAbsolutePath()));
                return prompt;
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
}
