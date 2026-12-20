package icu.demacia1314.codex;

import java.io.*;
import java.net.HttpURLConnection;
import java.util.Timer;
import java.util.TimerTask;
import java.util.concurrent.atomic.AtomicBoolean;

/** Chat Completions is opt-in per model service. Keep TLS, credentials,
 * cancellation and routing on the same path as Responses. The Rust translator
 * only sees message data on the current forwarding worker. */
final class ChatWire {
    private static final int FINISHING=1,DONE=2,EOF=-1,BROKEN=-2;
    static final int ADAPT_RESPONSES_LITE=1,ADAPT_NESTED_AUDIO=2,ADAPT_FLAT_AUDIO=3;
    static native byte[] voice(byte[] request);
    static native byte[] voiceWithPath(byte[] request,String path,String mime);
    static native boolean requiresVoice(byte[] request);
    static native byte[] adaptResponses(byte[] request,int mode);
    static native byte[] replaceAudioFileId(byte[] request,String fileId);
    static native byte[] injectVideoFileId(byte[] request,int frames,String fileId);
    static native byte[] injectVideoInline(byte[] request,int frames,String mime,byte[] videoBytes);
    static native boolean supportsVideo(String model,boolean responsesApi);
    static native byte[] begin(byte[] request,boolean zh);
    private static native byte[] feed(byte[] read,int count);
    static native void clear();

    static void stream(HttpURLConnection conn,InputStream in,OutputStream out) throws IOException {
        byte[] chunk=new byte[8192];
        Timer grace=null;
        AtomicBoolean expired=new AtomicBoolean();
        int count=0;
        try {
            while(true){
                byte[] events=feed(chunk,count);
                if(events==null || events.length==0)throw new IOException("Invalid Chat stream");
                if(events.length>1){
                    out.write(events,1,events.length-1);
                    out.flush();
                }
                if(events[0]==DONE)return;
                // Some servers keep the socket open after finish_reason.
                // Match the desktop grace period for a trailing usage event.
                if(events[0]==FINISHING && grace==null){
                    grace=new Timer("chat-usage",true);
                    grace.schedule(new TimerTask(){
                        @Override public void run(){
                            expired.set(true);
                            conn.disconnect();
                        }
                    },1000);
                }
                try {count=expired.get()?EOF:in.read(chunk);}
                catch(IOException interrupted){count=expired.get()?EOF:BROKEN;}
            }
        }finally{
            if(grace!=null)grace.cancel();
        }
    }
}
