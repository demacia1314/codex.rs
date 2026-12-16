package icu.demacia1314.codex;

import java.io.*;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.StandardCopyOption;
import java.util.*;
import org.json.*;

// Identify the sender of every packet (including EOF). A retired reader
// cannot tear down a newer process or deliver an event to its conversation.
final class CoreChild implements AutoCloseable {
    private static final String CATALOG_VERSION = "v1";
    private static final byte[] CATALOG_MARKER = "{\n  \"models\": [".getBytes(StandardCharsets.UTF_8);
    private static final byte[] CATALOG_COMPACT = "{\"models\":[".getBytes(StandardCharsets.UTF_8);
    private static final int MAX_CATALOG_BYTES = 2 * 1024 * 1024;
    private static final Object CATALOG_LOCK = new Object();

    interface Receiver { boolean receive(CoreChild child,String line); }
    private final Process process;
    private final BufferedWriter pipe;
    final Map<String,String> network;
    final ProcessBuilder logoutCommand;
    private volatile boolean closed;

    CoreChild(CoreHost owner,Responses gateway,File work,Map<String,String> network,Receiver sink) throws Exception {
        this.network = network;
        File home = new File(owner.getNoBackupFilesDir(),"core");
        File exe = new File(owner.getApplicationInfo().nativeLibraryDir,"libcodex_core.so");
        ProcessBuilder pb = new ProcessBuilder(exe.getAbsolutePath(),"-c",gateway.provider(),
                "-c","model_provider=\"pocket\"","-c","features.shell_tool=false",
                "-c","cli_auth_credentials_store=\"ephemeral\"",
                "-c","web_search=\"disabled\"","-c","check_for_update_on_startup=false","app-server");
        List<String> launch=pb.command();
        launch.add(launch.size()-1,"-c");
        launch.add(launch.size()-1,"mcp_oauth_credentials_store=\"file\"");
        File catalog = prepareCatalog(exe, home);
        if (catalog != null) {
            launch.add(launch.size()-1,"-c");
            launch.add(launch.size()-1,"model_catalog_json="+JSONObject.quote(catalog.getAbsolutePath()));
        }
        pb.directory(work);
        Map<String,String> env=pb.environment();
        env.clear();
        env.putAll(network);
        String lib=owner.getApplicationInfo().nativeLibraryDir;
        env.put("LD_PRELOAD",lib+"/libpocketcrypto.so:"+lib+"/libpocketssl.so");
        env.put("HOME",home.getPath()); env.put("CODEX_HOME",home.getPath());
        env.put("TMPDIR",owner.getCacheDir().getPath());
        env.put("PATH","/system/bin"); env.put("SHELL","/system/bin/sh");
        env.put("LANG","C.UTF-8"); env.put("POCKET_CORE_KEY",gateway.token);
        logoutCommand=new ProcessBuilder(exe.getAbsolutePath(),"-c","mcp_oauth_credentials_store=\"file\"","mcp","logout");
        logoutCommand.environment().clear();
        logoutCommand.environment().putAll(env);
        logoutCommand.environment().remove("POCKET_CORE_KEY");
        process=pb.start();
        pipe=new BufferedWriter(new OutputStreamWriter(process.getOutputStream(),StandardCharsets.UTF_8));
        new Thread(() -> {
            try (InputStream err=process.getErrorStream()) {
                byte[] buf=new byte[8192];
                while(err.read(buf)>=0) { /* drain without persisting private output */ }
            } catch (IOException ignored) {}
        },"Core-stderr").start();
        new Thread(() -> {
            try (BufferedReader reader=new BufferedReader(new InputStreamReader(process.getInputStream(),StandardCharsets.UTF_8))) {
                for(String line; !closed && (line=reader.readLine())!=null;) {
                    if(line.length()>16000000 || !sink.receive(this,line)) break;
                }
            } catch (IOException ignored) {}
            if(!closed) sink.receive(this,null);
        },"Core-reader").start();
    }

    void write(JSONObject data) throws IOException {
        pipe.write(data.toString()); pipe.newLine(); pipe.flush();
    }
    boolean retired() {return closed;}

    // Core enforces one writer per persisted rollout. Only the idle actor
    // calls this, off the UI thread and after the candidate has verified it
    // can read the same thread. EOF allows an orderly database shutdown.
    boolean retire() throws InterruptedException {
        closed=true;
        try {pipe.close();} catch(IOException ignored) {}
        if(process.waitFor(1500,java.util.concurrent.TimeUnit.MILLISECONDS)) return true;
        process.destroyForcibly();
        return process.waitFor(1500,java.util.concurrent.TimeUnit.MILLISECONDS);
    }

    @Override public void close() {
        closed=true;
        process.destroyForcibly();
    }

    /**
     * Android does not ship the desktop V8 codex-code-mode-host helper.
     * Newer bundled catalogs mark models like gpt-6.3-astra with
     * tool_mode="code_mode_only" and use_responses_lite=true, which traps
     * dynamicTools (phone_* and project_*) inside code-mode exec and makes
     * Phone Use fail to start. Extract the embedded catalog once per binary
     * and clear tool_mode / use_responses_lite while keeping all modalities.
     */
    static File prepareCatalog(File exe, File home) {
        if (exe == null || !exe.isFile() || home == null) return null;
        synchronized (CATALOG_LOCK) {
            try {
                if (!home.isDirectory() && !home.mkdirs()) return null;
                File out = new File(home, "android-models.json");
                File stamp = new File(home, "android-models.stamp");
                String expected = exe.length() + ":" + exe.lastModified() + ":" + CATALOG_VERSION;
                if (out.isFile() && out.length() > 64 && stamp.isFile()) {
                    String saved = new String(Files.readAllBytes(stamp.toPath()), StandardCharsets.UTF_8).trim();
                    if (expected.equals(saved)) return out;
                }
                String raw = extractEmbeddedCatalog(exe);
                if (raw == null) return null;
                String patched = patchCatalogJson(raw);
                if (patched == null) return null;
                File tmp = new File(home, "android-models.json.tmp");
                Files.write(tmp.toPath(), patched.getBytes(StandardCharsets.UTF_8));
                Files.move(tmp.toPath(), out.toPath(), StandardCopyOption.REPLACE_EXISTING);
                Files.write(stamp.toPath(), expected.getBytes(StandardCharsets.UTF_8));
                return out;
            } catch (Exception ignored) {
                return null;
            }
        }
    }

    static String patchCatalogJson(String raw) {
        if (raw == null || raw.isEmpty()) return null;
        try {
            JSONObject root = new JSONObject(raw);
            JSONArray models = root.optJSONArray("models");
            if (models == null || models.length() == 0) return null;
            for (int i = 0; i < models.length(); i++) {
                JSONObject m = models.optJSONObject(i);
                if (m == null) continue;
                m.remove("tool_mode");
                m.put("use_responses_lite", false);
            }
            return root.toString();
        } catch (JSONException ignored) {
            return null;
        }
    }

    private static String extractEmbeddedCatalog(File exe) throws IOException {
        long offset = findMarker(exe, CATALOG_MARKER);
        if (offset < 0) offset = findMarker(exe, CATALOG_COMPACT);
        if (offset < 0) return null;
        try (RandomAccessFile raf = new RandomAccessFile(exe, "r")) {
            raf.seek(offset);
            int max = (int) Math.min(MAX_CATALOG_BYTES, Math.max(0L, raf.length() - offset));
            if (max < 16) return null;
            byte[] buf = new byte[max];
            int total = 0;
            while (total < max) {
                int n = raf.read(buf, total, max - total);
                if (n < 0) break;
                total += n;
            }
            int end = balancedJsonObjectEnd(buf, total);
            if (end <= 0) return null;
            return new String(buf, 0, end, StandardCharsets.UTF_8);
        }
    }

    private static long findMarker(File file, byte[] marker) throws IOException {
        final int chunk = 262144;
        final int overlap = marker.length - 1;
        byte[] buf = new byte[chunk + overlap];
        try (FileInputStream in = new FileInputStream(file)) {
            int carry = 0;
            long baseOffset = 0;
            while (true) {
                int read = in.read(buf, carry, chunk);
                if (read <= 0) return -1;
                int limit = carry + read - marker.length;
                byte first = marker[0];
                for (int i = 0; i <= limit; i++) {
                    if (buf[i] != first) continue;
                    int j = 1;
                    while (j < marker.length && buf[i + j] == marker[j]) j++;
                    if (j == marker.length) return baseOffset + i;
                }
                int kept = Math.min(overlap, carry + read);
                System.arraycopy(buf, carry + read - kept, buf, 0, kept);
                baseOffset += (carry + read) - kept;
                carry = kept;
            }
        }
    }

    private static int balancedJsonObjectEnd(byte[] buf, int len) {
        int depth = 0;
        boolean inString = false;
        boolean escaped = false;
        for (int i = 0; i < len; i++) {
            byte b = buf[i];
            if (inString) {
                if (escaped) escaped = false;
                else if (b == '\\') escaped = true;
                else if (b == '"') inString = false;
            } else {
                if (b == '"') inString = true;
                else if (b == '{') depth++;
                else if (b == '}') {
                    if (--depth == 0) return i + 1;
                }
            }
        }
        return -1;
    }
}
