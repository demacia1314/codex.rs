package icu.demacia1314.codex;

import java.io.*;
import java.net.*;
import java.nio.charset.StandardCharsets;
import java.security.SecureRandom;
import java.util.concurrent.*;
import android.util.Base64;

// Bind the user-selected HTTPS endpoint and credential in a single snapshot.
// The model API key never enters the renderer or Core.
final class Responses implements AutoCloseable {
    private static final int MAX = 12 * 1024 * 1024;
    private final ServerSocket server;
    interface Opener { HttpURLConnection open(URL url) throws IOException; }
    private final Opener providerConnection;
    private final ExecutorService pool = new ThreadPoolExecutor(0, 3, 10, TimeUnit.SECONDS,
            new SynchronousQueue<Runnable>());
    private final ConcurrentHashMap<Socket,HttpURLConnection> live = new ConcurrentHashMap<>();
    final String token;
    volatile ModelPool.Profile route;
    volatile boolean hasVoice;
    volatile int lastStatus;
    volatile boolean voiceRejected;
    void clearTurn() {
        hasVoice=false;
        lastStatus=0;
        voiceRejected=false;
    }
    TurnFailure lastFailure(boolean voice) {
        if (voiceRejected) return TurnFailure.AUDIO;
        int status=lastStatus;
        if (status==401) return TurnFailure.AUTH;
        if (status==402) return TurnFailure.LIMIT;
        if (status==403) return TurnFailure.ACCESS;
        if (status==404 || status==405) return TurnFailure.ENDPOINT;
        if (status==429) return TurnFailure.RATE;
        if (status==400 || status==415 || status==422) return voice ? TurnFailure.AUDIO : TurnFailure.INPUT;
        if (status>=500 && status<=599) return TurnFailure.BUSY;
        if (status<0) return TurnFailure.LINK;
        return null;
    }
    Responses() throws IOException { this(NetworkRoute::open); }
    Responses(Opener opener) throws IOException {
        providerConnection=opener;
        byte[] random = new byte[32];
        new SecureRandom().nextBytes(random);
        token = Base64.encodeToString(random, Base64.NO_WRAP | Base64.URL_SAFE);
        server = new ServerSocket(0, 4, InetAddress.getByName("127.0.0.1"));
        new Thread(() -> {
            while (!server.isClosed()) {
                try {
                    Socket s = server.accept();
                    try { pool.execute(() -> forward(s)); }
                    catch (RejectedExecutionException busy) { s.close(); }
                } catch (IOException ended) { break; }
            }
        }, "Core-HTTPS").start();
    }
    String provider() {
        return "model_providers.pocket={name=\"pocket\",base_url=\"http://127.0.0.1:"
            + server.getLocalPort() + "/v1\",env_key=\"POCKET_CORE_KEY\",wire_api=\"responses\","
            + "request_max_retries=0,stream_max_retries=0,supports_websockets=false}";
    }
    private static String line(InputStream in) throws IOException {
        StringBuilder s = new StringBuilder();
        while (s.length() < 8192) {
            int c = in.read();
            if (c < 0) throw new EOFException();
            if (c == '\n') return s.toString();
            if (c != '\r') s.append((char)c);
        }
        throw new IOException();
    }
    private static void copy(InputStream in, OutputStream out, int length) throws IOException {
        if (length < 0 || length > MAX) throw new IOException();
        byte[] buf = new byte[16384];
        while (length > 0) {
            int n = in.read(buf,0,Math.min(length,buf.length));
            if (n < 0) throw new EOFException();
            out.write(buf,0,n);
            length -= n;
        }
    }
    // One request per loopback socket. While the upstream is silent the forwarder
    // may be asleep inside getResponseCode() or read(). Watch the Core side
    // independently so a dropped turn releases only its own HTTPS stream.
    private void watchClient(Socket socket,InputStream input,HttpURLConnection request) throws IOException {
        socket.setSoTimeout(0);
        Thread monitor=new Thread(()->{
            try { input.read(); } catch(IOException closed) { /* EOF or reset */ }
            if(!socket.isClosed() && live.remove(socket,request)) {
                try {socket.close();} catch(IOException ignored) {}
                request.disconnect();
            }
        },"Core-peer");
        monitor.setDaemon(true);
        monitor.start();
    }
    private void forward(Socket socket) {
        HttpURLConnection conn = null;
        boolean chat=false;
        try (Socket s = socket) {
            s.setSoTimeout(8000);
            InputStream in = new BufferedInputStream(s.getInputStream());
            if (!"POST /v1/responses HTTP/1.1".equals(line(in))) return;
            int length = -1;
            boolean auth = false, chunked = false;
            for (int i=0; ; i++) {
                if (i > 64) return;
                String h = line(in);
                if (h.isEmpty()) break;
                int colon = h.indexOf(':');
                if (colon <= 0) return;
                String name = h.substring(0,colon), value = h.substring(colon+1).trim();
                if (name.equalsIgnoreCase("Authorization")) auth = value.equals("Bearer " + token);
                if (name.equalsIgnoreCase("Content-Length")) length = Integer.parseInt(value);
                if (name.equalsIgnoreCase("Transfer-Encoding")) chunked = value.equalsIgnoreCase("chunked");
                if (name.equalsIgnoreCase("Content-Encoding") && !value.equals("identity")) return;
            }
            ModelPool.Profile profile = route;
            if (!auth || profile == null || server.isClosed() || chunked == (length >= 0)) return;
            ByteArrayOutputStream bytes = new ByteArrayOutputStream();
            if (chunked) {
                for (;;) {
                    int n = Integer.parseInt(line(in),16);
                    if (n == 0) {
                        // Consume the trailers before watching for a disconnect.
                        for(int j=0;!line(in).isEmpty();j++)if(j>=64)return;
                        break;
                    }
                    if (n < 0 || n > MAX - bytes.size()) return;
                    copy(in,bytes,n);
                    if (!line(in).isEmpty()) return;
                }
            } else copy(in,bytes,length);
            lastStatus=0;
            voiceRejected=false;
            if(hasVoice){
                byte[] original=bytes.toByteArray();
                byte[] nativeBody=ChatWire.voice(original);
                if(nativeBody!=null){
                    bytes.reset();
                    bytes.write(nativeBody);
                } else if(ChatWire.requiresVoice(original)){
                    voiceRejected=true;
                    lastStatus=422;
                    s.getOutputStream().write(("HTTP/1.1 422 Voice Input Unsupported\r\nConnection: close\r\nContent-Type: application/json\r\n\r\n"+
                        "{\"error\":{\"message\":\"This model or API rejected native voice input. Choose a voice-capable model and endpoint.\"}}")
                        .getBytes(StandardCharsets.UTF_8));
                    return;
                }
            }
            chat=profile.chat;
            if(chat){
                byte[] translated=ChatWire.begin(bytes.toByteArray(),"zh".equals(java.util.Locale.getDefault().getLanguage()));
                if(translated==null){
                    lastStatus=400;
                    if(hasVoice)voiceRejected=true;
                    s.getOutputStream().write(("HTTP/1.1 400 Bad Request\r\nConnection: close\r\nContent-Type: application/json\r\n\r\n"+
                        "{\"error\":{\"message\":\"The selected Chat Completions service cannot represent this input.\"}}")
                        .getBytes(StandardCharsets.UTF_8));
                    return;
                }
                bytes.reset();bytes.write(translated);
            }
            conn = providerConnection.open(new URL(profile.base+(chat?"/chat/completions":"/responses")));
            live.put(s,conn);
            if (server.isClosed() || route != profile) return;
            conn.setRequestMethod("POST");
            conn.setUseCaches(false);
            conn.setInstanceFollowRedirects(false);
            conn.setConnectTimeout(15000);
            conn.setReadTimeout(120000);
            conn.setRequestProperty("Authorization","Bearer " + profile.secret);
            conn.setRequestProperty("Content-Type","application/json");
            conn.setRequestProperty("Accept","text/event-stream");
            conn.setFixedLengthStreamingMode(bytes.size());
            watchClient(s,in,conn);
            try (OutputStream out = conn.getOutputStream()) { bytes.writeTo(out); }
            int status = conn.getResponseCode();
            if (status != 200) lastStatus = status;
            OutputStream stream = s.getOutputStream();
            stream.write(("HTTP/1.1 " + status + " Response\r\nConnection: close\r\nContent-Type: "
                + (status == 200 ? "text/event-stream" : "application/json") + "\r\n\r\n")
                .getBytes(StandardCharsets.US_ASCII));
            try (InputStream result = status == 200 ? conn.getInputStream() : conn.getErrorStream()) {
                if (result == null) return;
                if(status==200 && chat){ChatWire.stream(conn,result,stream);return;}
                byte[] buf = new byte[16384];
                for (int n; (n = result.read(buf)) >= 0;) {
                    stream.write(buf,0,n);
                    stream.flush();
                }
            }
        } catch (Exception ignored) {
            if (lastStatus == 0) lastStatus = -1;
            // Core reports the failed stream. Never log request bodies or headers.
        } finally {
            if(chat)ChatWire.clear();
            live.remove(socket);
            if (conn != null) conn.disconnect();
        }
    }
    void cancel() {
        for (Socket s : live.keySet()) {
            try { s.close(); } catch(IOException ignored) {}
            HttpURLConnection c = live.get(s);
            if (c != null) c.disconnect();
        }
    }
    public void close() {
        route = null;
        try { server.close(); } catch(IOException ignored) {}
        cancel();
        pool.shutdownNow();
    }
}
