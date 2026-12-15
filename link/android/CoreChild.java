package icu.demacia1314.codex;

import java.io.*;
import java.nio.charset.StandardCharsets;
import java.util.*;
import org.json.JSONObject;

// Identify the sender of every packet (including EOF). A retired reader
// cannot tear down a newer process or deliver an event to its conversation.
final class CoreChild implements AutoCloseable {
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
}
