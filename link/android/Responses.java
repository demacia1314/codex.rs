package icu.demacia1314.codex;

import java.io.*;
import java.net.*;
import java.nio.charset.StandardCharsets;
import java.security.SecureRandom;
import java.util.Locale;
import java.util.UUID;
import java.util.concurrent.*;
import android.util.Base64;
import org.json.JSONObject;

// Bind the user-selected HTTPS endpoint and credential in a single snapshot.
// The model API key never enters the renderer or Core.
final class Responses implements AutoCloseable {
    private static final int MAX = 64 * 1024 * 1024;
    private static final int MAX_INLINE_VIDEO = 20 * 1024 * 1024;
    private static final int ERROR_CAP = 16 * 1024;

    static final class PendingMedia {
        final File file;
        final String name, mime;
        final int frames;
        PendingMedia(File file, String name, String mime, int frames) {
            this.file = file;
            this.name = name;
            this.mime = mime;
            this.frames = frames;
        }
    }

    private final ServerSocket server;
    interface Opener { HttpURLConnection open(URL url) throws IOException; }
    private final Opener providerConnection;
    private final ExecutorService pool = new ThreadPoolExecutor(0, 3, 10, TimeUnit.SECONDS,
            new SynchronousQueue<Runnable>());
    private final ConcurrentHashMap<Socket,HttpURLConnection> live = new ConcurrentHashMap<>();
    final String token;
    volatile ModelPool.Profile route;
    volatile boolean hasVoice;
    volatile PendingMedia pendingVoice;
    volatile PendingMedia pendingVideo;
    volatile int lastStatus;
    volatile boolean voiceRejected;

    void setVoice(File file, String name, String mime) {
        hasVoice = true;
        pendingVoice = file == null ? null : new PendingMedia(file, name, mime, 0);
    }

    void setVideo(File file, String name, String mime, int frames) {
        pendingVideo = file == null ? null : new PendingMedia(file, name, mime, frames);
    }

    void clearTurn() {
        hasVoice = false;
        pendingVoice = null;
        pendingVideo = null;
        lastStatus = 0;
        voiceRejected = false;
    }

    TurnFailure lastFailure(boolean voice) {
        if (voiceRejected) return TurnFailure.AUDIO;
        int status = lastStatus;
        if (status == 401) return TurnFailure.AUTH;
        if (status == 402) return TurnFailure.LIMIT;
        if (status == 403) return TurnFailure.ACCESS;
        if (status == 404 || status == 405) return TurnFailure.ENDPOINT;
        if (status == 429) return TurnFailure.RATE;
        if (status == 400 || status == 415 || status == 422) return voice ? TurnFailure.AUDIO : TurnFailure.INPUT;
        if (status >= 500 && status <= 599) return TurnFailure.BUSY;
        if (status < 0) return TurnFailure.LINK;
        return null;
    }

    Responses() throws IOException { this(NetworkRoute::open); }
    Responses(Opener opener) throws IOException {
        providerConnection = opener;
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
            int n = in.read(buf, 0, Math.min(length, buf.length));
            if (n < 0) throw new EOFException();
            out.write(buf, 0, n);
            length -= n;
        }
    }

    // One peer watcher per loopback socket. Replacing the active upstream
    // connection during a schema adaptation retry keeps cancellation immediate.
    private void watchClient(Socket socket, InputStream input) throws IOException {
        socket.setSoTimeout(0);
        Thread monitor = new Thread(() -> {
            try { input.read(); } catch (IOException closed) { /* EOF or reset */ }
            HttpURLConnection current = live.remove(socket);
            if (!socket.isClosed()) {
                try { socket.close(); } catch (IOException ignored) {}
            }
            if (current != null) current.disconnect();
        }, "Core-peer");
        monitor.setDaemon(true);
        monitor.start();
    }

    private static byte[] readBounded(InputStream in, int limit) throws IOException {
        if (in == null) return new byte[0];
        ByteArrayOutputStream out = new ByteArrayOutputStream();
        byte[] buf = new byte[4096];
        int n;
        while (out.size() < limit && (n = in.read(buf, 0, Math.min(buf.length, limit - out.size()))) >= 0) {
            out.write(buf, 0, n);
        }
        return out.toByteArray();
    }

    private static byte[] readFileBounded(File file, int limit) {
        if (file == null || !file.isFile()) return null;
        long len = file.length();
        if (len <= 0 || len > limit) return null;
        try (FileInputStream in = new FileInputStream(file)) {
            byte[] out = new byte[(int)len];
            int off = 0;
            while (off < out.length) {
                int n = in.read(out, off, out.length - off);
                if (n < 0) return null;
                off += n;
            }
            return out;
        } catch (IOException ignored) {
            return null;
        }
    }

    private static String extractModel(byte[] jsonBytes, String fallback) {
        try {
            String m = new JSONObject(new String(jsonBytes, StandardCharsets.UTF_8)).optString("model", "");
            return m.isEmpty() ? fallback : m;
        } catch (Exception ignored) {
            return fallback;
        }
    }

    private static boolean nonAdaptableError(String lower) {
        return lower.contains("model_not_found")
            || lower.contains("model not found")
            || lower.contains("context_length_exceeded")
            || lower.contains("maximum context")
            || lower.contains("insufficient_quota")
            || lower.contains("insufficient balance");
    }

    private static boolean supportsVideoSafe(String model, boolean responsesApi) {
        try { return ChatWire.supportsVideo(model, responsesApi); }
        catch (UnsatisfiedLinkError ignored) { return false; }
    }

    private static byte[] adaptResponsesSafe(byte[] raw, int mode) {
        try { return ChatWire.adaptResponses(raw, mode); }
        catch (UnsatisfiedLinkError ignored) { return null; }
    }

    private static byte[] replaceAudioFileIdSafe(byte[] raw, String fileId) {
        try { return ChatWire.replaceAudioFileId(raw, fileId); }
        catch (UnsatisfiedLinkError ignored) { return null; }
    }

    private static byte[] injectVideoFileIdSafe(byte[] raw, int frames, String fileId) {
        try { return ChatWire.injectVideoFileId(raw, frames, fileId); }
        catch (UnsatisfiedLinkError ignored) { return null; }
    }

    private static byte[] injectVideoInlineSafe(byte[] raw, int frames, String mime, byte[] video) {
        try { return ChatWire.injectVideoInline(raw, frames, mime, video); }
        catch (UnsatisfiedLinkError ignored) { return null; }
    }

    private static final class Attempt {
        final HttpURLConnection conn;
        final int status;
        final byte[] errorBody;
        final boolean chatStream;
        Attempt(HttpURLConnection conn, int status, byte[] errorBody, boolean chatStream) {
            this.conn = conn;
            this.status = status;
            this.errorBody = errorBody;
            this.chatStream = chatStream;
        }
        void close() {
            if (conn != null) conn.disconnect();
        }
    }

    private Attempt sendJson(Socket s, ModelPool.Profile profile, String path, byte[] payload, boolean chatStream)
            throws IOException {
        if (s.isClosed() || server.isClosed() || route != profile) return null;
        HttpURLConnection conn = providerConnection.open(new URL(profile.base + path));
        live.put(s, conn);
        if (s.isClosed() || server.isClosed() || route != profile) {
            conn.disconnect();
            return null;
        }
        conn.setRequestMethod("POST");
        conn.setUseCaches(false);
        conn.setInstanceFollowRedirects(false);
        conn.setConnectTimeout(15000);
        conn.setReadTimeout(120000);
        conn.setRequestProperty("Authorization", "Bearer " + profile.secret);
        conn.setRequestProperty("Content-Type", "application/json");
        conn.setRequestProperty("Accept", "text/event-stream");
        conn.setFixedLengthStreamingMode(payload.length);
        try (OutputStream out = conn.getOutputStream()) { out.write(payload); }
        int status = conn.getResponseCode();
        if (status == 200) {
            return new Attempt(conn, status, null, chatStream);
        }
        byte[] err;
        try (InputStream es = conn.getErrorStream()) {
            err = readBounded(es, ERROR_CAP);
        } finally {
            conn.disconnect();
        }
        return new Attempt(null, status, err, chatStream);
    }

    private String uploadFile(Socket s, ModelPool.Profile profile, PendingMedia media) {
        if (media == null || media.file == null || !media.file.isFile() || media.file.length() <= 0
                || media.file.length() > MAX || s.isClosed() || server.isClosed() || route != profile) {
            return null;
        }
        HttpURLConnection conn = null;
        try {
            String boundary = "----CodexMedia" + UUID.randomUUID().toString().replace("-", "");
            String safeName = (media.name == null || media.name.isEmpty() ? "upload.bin" : media.name)
                .replaceAll("[\"\\r\\n\\\\]", "_");
            String mime = (media.mime == null || media.mime.isEmpty()) ? "application/octet-stream" : media.mime;
            byte[] head = ("--" + boundary + "\r\nContent-Disposition: form-data; name=\"purpose\"\r\n\r\nuser_data\r\n"
                + "--" + boundary + "\r\nContent-Disposition: form-data; name=\"file\"; filename=\"" + safeName + "\"\r\n"
                + "Content-Type: " + mime + "\r\n\r\n").getBytes(StandardCharsets.UTF_8);
            byte[] tail = ("\r\n--" + boundary + "--\r\n").getBytes(StandardCharsets.UTF_8);
            long total = head.length + media.file.length() + tail.length;
            conn = providerConnection.open(new URL(profile.base + "/files"));
            live.put(s, conn);
            if (s.isClosed() || server.isClosed() || route != profile) {
                conn.disconnect();
                return null;
            }
            conn.setRequestMethod("POST");
            conn.setUseCaches(false);
            conn.setInstanceFollowRedirects(false);
            conn.setConnectTimeout(15000);
            conn.setReadTimeout(45000);
            conn.setRequestProperty("Authorization", "Bearer " + profile.secret);
            conn.setRequestProperty("Content-Type", "multipart/form-data; boundary=" + boundary);
            conn.setRequestProperty("Accept", "application/json");
            conn.setFixedLengthStreamingMode(total);
            try (OutputStream out = conn.getOutputStream(); FileInputStream in = new FileInputStream(media.file)) {
                out.write(head);
                byte[] buf = new byte[32768];
                for (int n; (n = in.read(buf)) >= 0;) out.write(buf, 0, n);
                out.write(tail);
            }
            int code = conn.getResponseCode();
            if (code >= 200 && code < 300) {
                byte[] body;
                try (InputStream is = conn.getInputStream()) {
                    body = readBounded(is, 64 * 1024);
                }
                String id = new JSONObject(new String(body, StandardCharsets.UTF_8)).optString("id", "");
                return id.isEmpty() ? null : id;
            }
            try (InputStream es = conn.getErrorStream()) { readBounded(es, 4096); }
            return null;
        } catch (Exception ignored) {
            return null;
        } finally {
            if (conn != null) conn.disconnect();
        }
    }

    private void forward(Socket socket) {
        Attempt active = null;
        boolean chatLoaded = false;
        try (Socket s = socket) {
            s.setSoTimeout(8000);
            InputStream in = new BufferedInputStream(s.getInputStream());
            if (!"POST /v1/responses HTTP/1.1".equals(line(in))) return;
            int length = -1;
            boolean auth = false, chunked = false;
            for (int i = 0; ; i++) {
                if (i > 64) return;
                String h = line(in);
                if (h.isEmpty()) break;
                int colon = h.indexOf(':');
                if (colon <= 0) return;
                String name = h.substring(0, colon), value = h.substring(colon + 1).trim();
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
                    int n = Integer.parseInt(line(in), 16);
                    if (n == 0) {
                        // Consume the trailers before watching for a disconnect.
                        for (int j = 0; !line(in).isEmpty(); j++) if (j >= 64) return;
                        break;
                    }
                    if (n < 0 || n > MAX - bytes.size()) return;
                    copy(in, bytes, n);
                    if (!line(in).isEmpty()) return;
                }
            } else copy(in, bytes, length);
            lastStatus = 0;
            voiceRejected = false;
            boolean voiceTurn = hasVoice;
            PendingMedia voiceMedia = pendingVoice;
            PendingMedia videoMedia = pendingVideo;
            boolean zh = "zh".equals(Locale.getDefault().getLanguage());
            byte[] raw = bytes.toByteArray();
            if (voiceTurn) {
                byte[] nativeBody = ChatWire.voice(raw);
                // Older Core builds sometimes emit only a localAudio path and
                // skip the omission marker. Rehydrate the selected clip on the
                // forwarding worker before the request reaches the provider.
                if (nativeBody == null && voiceMedia != null && voiceMedia.file != null
                        && voiceMedia.file.isFile()) {
                    nativeBody = ChatWire.voiceWithPath(raw, voiceMedia.file.getAbsolutePath(), voiceMedia.mime);
                }
                if (nativeBody != null) {
                    raw = nativeBody;
                } else if (ChatWire.requiresVoice(raw)) {
                    voiceRejected = true;
                    lastStatus = 422;
                    s.getOutputStream().write(("HTTP/1.1 422 Voice Input Unsupported\r\nConnection: close\r\nContent-Type: application/json\r\n\r\n" +
                        "{\"error\":{\"message\":\"This model or API rejected native voice input. Choose a voice-capable model and endpoint.\"}}")
                        .getBytes(StandardCharsets.UTF_8));
                    return;
                }
            }
            watchClient(s, in);

            byte[] fallbackRaw = raw;
            boolean usedNativeVideo = false, usedVideoFileId = false;
            boolean chat = profile.chat;
            if (videoMedia != null && videoMedia.file != null && videoMedia.file.isFile()) {
                String modelName = extractModel(raw, profile.model);
                if (!chat && supportsVideoSafe(modelName, true)) {
                    String fid = uploadFile(s, profile, videoMedia);
                    if (fid != null) {
                        byte[] upgraded = injectVideoFileIdSafe(raw, videoMedia.frames, fid);
                        if (upgraded != null) {
                            raw = upgraded;
                            usedNativeVideo = true;
                            usedVideoFileId = true;
                        }
                    }
                }
                if (!usedNativeVideo && supportsVideoSafe(modelName, false)
                        && videoMedia.file.length() <= MAX_INLINE_VIDEO) {
                    byte[] vidBytes = readFileBounded(videoMedia.file, MAX_INLINE_VIDEO);
                    if (vidBytes != null) {
                        byte[] upgraded = injectVideoInlineSafe(raw, videoMedia.frames, videoMedia.mime, vidBytes);
                        if (upgraded != null) {
                            raw = upgraded;
                            usedNativeVideo = true;
                        }
                    }
                }
            }

            byte[] wirePayload = raw;
            if (chat) {
                byte[] translated = ChatWire.begin(raw, zh);
                if (translated == null && usedNativeVideo) {
                    raw = fallbackRaw;
                    usedNativeVideo = false;
                    translated = ChatWire.begin(raw, zh);
                }
                if (translated == null) {
                    lastStatus = 400;
                    if (voiceTurn) voiceRejected = true;
                    s.getOutputStream().write(("HTTP/1.1 400 Bad Request\r\nConnection: close\r\nContent-Type: application/json\r\n\r\n" +
                        "{\"error\":{\"message\":\"The selected Chat Completions service cannot represent this input.\"}}")
                        .getBytes(StandardCharsets.UTF_8));
                    return;
                }
                chatLoaded = true;
                wirePayload = translated;
            }

            active = sendJson(s, profile, chat ? "/chat/completions" : "/responses", wirePayload, chat);
            if (active == null) return;

            // Automatic bounded schema adaptation for multimodal audio/video and
            // Responses-Lite compatibility when upstream rejects format with 400/415/422.
            if (active.status == 400 || active.status == 415 || active.status == 422) {
                String errLower = new String(active.errorBody, StandardCharsets.UTF_8).toLowerCase(Locale.ROOT);
                if (!nonAdaptableError(errLower)) {
                    // 1. Native video fallback (file_id -> inline -> 4 sampled frames)
                    if (usedNativeVideo) {
                        if (usedVideoFileId && !chat && videoMedia != null
                                && videoMedia.file.length() <= MAX_INLINE_VIDEO) {
                            byte[] vidBytes = readFileBounded(videoMedia.file, MAX_INLINE_VIDEO);
                            byte[] inline = vidBytes == null ? null
                                : injectVideoInlineSafe(fallbackRaw, videoMedia.frames, videoMedia.mime, vidBytes);
                            if (inline != null) {
                                Attempt retry = sendJson(s, profile, "/responses", inline, false);
                                if (retry == null) return;
                                if (retry.status == 200) active = retry;
                            }
                        }
                        if (active.status != 200) {
                            raw = fallbackRaw;
                            usedNativeVideo = false;
                            byte[] fbWire = raw;
                            if (chat) {
                                ChatWire.clear();
                                chatLoaded = false;
                                fbWire = ChatWire.begin(raw, zh);
                                chatLoaded = fbWire != null;
                            }
                            if (fbWire != null) {
                                Attempt retry = sendJson(s, profile, chat ? "/chat/completions" : "/responses", fbWire, chat);
                                if (retry == null) return;
                                active = retry;
                                if (active.status != 200) {
                                    errLower = new String(active.errorBody, StandardCharsets.UTF_8).toLowerCase(Locale.ROOT);
                                }
                            }
                        }
                    }

                    // 2. Flatten Codex Responses-Lite (gpt-6.3-astra additional_tools / reasoning.context)
                    if (active.status != 200 && !chat && !nonAdaptableError(errLower)) {
                        byte[] flattened = adaptResponsesSafe(raw, ChatWire.ADAPT_RESPONSES_LITE);
                        if (flattened != null) {
                            Attempt retry = sendJson(s, profile, "/responses", flattened, false);
                            if (retry == null) return;
                            if (retry.status == 200) {
                                active = retry;
                            } else if (retry.status == 400 || retry.status == 415 || retry.status == 422) {
                                raw = flattened;
                                active = retry;
                                errLower = new String(active.errorBody, StandardCharsets.UTF_8).toLowerCase(Locale.ROOT);
                            }
                        }
                    }

                    // 3. Responses native audio schema adaptation (nested input_audio -> /files file_id -> flat -> /chat/completions)
                    if (active.status != 200 && !chat && voiceTurn && !nonAdaptableError(errLower)) {
                        byte[] nested = adaptResponsesSafe(raw, ChatWire.ADAPT_NESTED_AUDIO);
                        if (nested != null) {
                            Attempt retry = sendJson(s, profile, "/responses", nested, false);
                            if (retry == null) return;
                            if (retry.status == 200) active = retry;
                        }
                        if (active.status != 200 && voiceMedia != null) {
                            String fid = uploadFile(s, profile, voiceMedia);
                            byte[] byId = fid == null ? null : replaceAudioFileIdSafe(raw, fid);
                            if (byId != null) {
                                Attempt retry = sendJson(s, profile, "/responses", byId, false);
                                if (retry == null) return;
                                if (retry.status == 200) active = retry;
                            }
                        }
                        if (active.status != 200) {
                            byte[] flatAudio = adaptResponsesSafe(raw, ChatWire.ADAPT_FLAT_AUDIO);
                            if (flatAudio != null) {
                                Attempt retry = sendJson(s, profile, "/responses", flatAudio, false);
                                if (retry == null) return;
                                if (retry.status == 200) active = retry;
                            }
                        }
                        if (active.status != 200) {
                            byte[] asChat = ChatWire.begin(raw, zh);
                            if (asChat != null) {
                                chatLoaded = true;
                                Attempt retry = sendJson(s, profile, "/chat/completions", asChat, true);
                                if (retry == null) return;
                                if (retry.status == 200) {
                                    active = retry;
                                } else {
                                    ChatWire.clear();
                                    chatLoaded = false;
                                }
                            }
                        }
                    }
                }
            }

            int status = active.status;
            if (status != 200) {
                lastStatus = status;
                if (voiceTurn && (status == 400 || status == 415 || status == 422)) {
                    String errLower = new String(active.errorBody, StandardCharsets.UTF_8).toLowerCase(Locale.ROOT);
                    if (!nonAdaptableError(errLower)) voiceRejected = true;
                }
            }
            OutputStream stream = s.getOutputStream();
            stream.write(("HTTP/1.1 " + status + " Response\r\nConnection: close\r\nContent-Type: "
                + (status == 200 ? "text/event-stream" : "application/json") + "\r\n\r\n")
                .getBytes(StandardCharsets.US_ASCII));
            if (status != 200) {
                if (active.errorBody != null && active.errorBody.length > 0) {
                    stream.write(active.errorBody);
                }
                stream.flush();
                return;
            }
            try (InputStream result = active.conn.getInputStream()) {
                if (result == null) return;
                if (active.chatStream) {
                    ChatWire.stream(active.conn, result, stream);
                    return;
                }
                byte[] buf = new byte[16384];
                for (int n; (n = result.read(buf)) >= 0;) {
                    stream.write(buf, 0, n);
                    stream.flush();
                }
            }
        } catch (Exception ignored) {
            if (lastStatus == 0) lastStatus = -1;
            // Core reports the failed stream. Never log request bodies or headers.
        } finally {
            if (chatLoaded) ChatWire.clear();
            live.remove(socket);
            if (active != null) active.close();
        }
    }

    void cancel() {
        for (Socket s : live.keySet()) {
            try { s.close(); } catch (IOException ignored) {}
            HttpURLConnection c = live.get(s);
            if (c != null) c.disconnect();
        }
    }

    public void close() {
        route = null;
        try { server.close(); } catch (IOException ignored) {}
        cancel();
        pool.shutdownNow();
    }
}
