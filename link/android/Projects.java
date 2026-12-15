package icu.demacia1314.codex;

import android.content.Context;
import java.io.*;
import java.nio.file.*;
import java.security.MessageDigest;
import java.util.*;
import java.util.concurrent.*;
import org.json.*;
import static icu.demacia1314.codex.CoreProcess.obj;
import static icu.demacia1314.codex.ProjectText.*;

/** Private Android projects. No paths supplied by Link, and no automatic staging or push. */
final class Projects {
    final File root;
    private final Context context;
    private final File home;
    private final File drafts;
    Projects(Context c,File home) throws IOException {
        this.home=home;
        context=c;
        drafts=c.getCacheDir();
        root=new File(home,"projects");
        if(!root.isDirectory() && !root.mkdirs()) throw new IOException();
    }
    File project(String name) throws Exception {
        if(name.equals("workspace")) return child(home,"workspace");
        File dir=child(root,name);
        if(!dir.isDirectory() && !dir.mkdir()) throw new IOException();
        return dir;
    }
    private static String fingerprint(byte[] bytes) throws Exception {
        return android.util.Base64.encodeToString(MessageDigest.getInstance("SHA-256").digest(bytes),android.util.Base64.NO_WRAP);
    }
    JSONArray directories() {
        JSONArray names=new JSONArray().put("workspace");
        File[] all=root.listFiles();
        if(all!=null) for(File dir:all) if(dir.isDirectory() && !Files.isSymbolicLink(dir.toPath()) && names.length()<128)
            names.put(dir.getName());
        return names;
    }
    private static boolean repo(File cwd) {
        File git=new File(cwd,".git");
        return git.isDirectory() && !Files.isSymbolicLink(git.toPath());
    }
    private static String execute(ProcessBuilder pb,File tmp,int timeout) throws Exception {
        File result=File.createTempFile("pocket-output-",".txt",tmp);
        Process process=null;
        try {
            pb.redirectErrorStream(true); pb.redirectOutput(result);
            process=pb.start();process.getOutputStream().close();
            long until=System.nanoTime()+TimeUnit.SECONDS.toNanos(timeout);
            while(!process.waitFor(80,TimeUnit.MILLISECONDS)) {
                if(System.nanoTime()>until || result.length()>LIMIT) throw new IOException();
            }
            String value=text(read(result));
            if(process.exitValue()!=0) throw new IOException("Git failed");
            return value;
        } finally {
            if(process!=null && process.isAlive()) process.destroyForcibly();
            result.delete();
        }
    }
    static void gitEnvironment(Context context,File cwd,Map<String,String> env) {
        String lib=context.getApplicationInfo().nativeLibraryDir;
        env.put("POCKET_LIB",lib);
        env.put("GIT_CONFIG_GLOBAL","/dev/null");env.put("GIT_CONFIG_NOSYSTEM","1");
        env.put("GIT_TERMINAL_PROMPT","0");env.put("GIT_CEILING_DIRECTORIES",cwd.getParent());
        env.put("GIT_ALLOW_PROTOCOL","");env.put("GIT_LITERAL_PATHSPECS","1");
        String author=context.getSharedPreferences("pocket",0).getString("gitName","Pocket");
        env.put("GIT_AUTHOR_NAME",author);env.put("GIT_COMMITTER_NAME",author);
        env.put("GIT_AUTHOR_EMAIL","pocket@localhost");env.put("GIT_COMMITTER_EMAIL","pocket@localhost");
    }
    private String git(File cwd,String...args) throws Exception {
        String lib=context.getApplicationInfo().nativeLibraryDir;
        List<String> command=new ArrayList<>(Arrays.asList(new File(lib,"libpocketgit.so").getPath(),
            "-c","core.hooksPath=/dev/null","-c","core.quotepath=false","-c","core.fsmonitor=false",
            "-c","commit.gpgsign=false","-c","maintenance.auto=false","-c","gc.auto=0","--no-pager"));
        Collections.addAll(command,args);
        ProcessBuilder pb=new ProcessBuilder(command).directory(cwd);
        Map<String,String> env=pb.environment();
        env.clear();
        env.put("PATH","/system/bin");env.put("HOME",home.getPath());
        env.put("LD_LIBRARY_PATH",lib);
        env.put("LD_PRELOAD",new File(lib,"libpocketcrypto.so")+":"+new File(lib,"libpocketz.so"));
        gitEnvironment(context,cwd,env);
        return execute(pb,drafts,8);
    }
    JSONObject handle(File cwd,JSONObject request) throws Exception {
        String action=request.getString("op");
        String name=request.optString("file");
        int line=0;
        if(action.equals("fileOpen") && request.has("link")) {
            String url=request.getString("link");
            if(url.length()>4096)throw new IOException();
            java.util.regex.Matcher suffix=java.util.regex.Pattern.compile("(?:#L?|:)([0-9]{1,7})(?:[-:]L?[0-9]{1,7}|C[0-9]+)?$").matcher(url);
            if(suffix.find()){line=Integer.parseInt(suffix.group(1));url=url.substring(0,suffix.start());}
            if(url.startsWith("file:///"))url=url.substring(7);
            name=android.net.Uri.decode(url);
            if(name.startsWith(cwd.getAbsolutePath()+"/"))name=name.substring(cwd.getAbsolutePath().length()+1);
            if(name.startsWith("./"))name=name.substring(2);
            if(name.startsWith("/") || name.contains(":") || name.isEmpty())throw new IOException();
        }
        File f=name.isEmpty()?null:relative(cwd,name);
        if (f!=null && f.exists() && !f.isFile()) throw new IOException();
        switch(action) {
            case "fileOpen":
                byte[] data=read(f);
                return obj("type","editor","file",name,"text",text(data),"hash",fingerprint(data),"line",line);
            case "fileSave":
                byte[] expected=f.exists()?read(f):null;
                if(!request.optString("hash").equals(expected==null?"":fingerprint(expected)))throw new IOException();
                save(cwd,name,expected,request.getString("text"));
                break;
            case "gitInit":
                if(repo(cwd)) throw new IOException();
                git(cwd,"init","--template=","--initial-branch=main"); break;
            case "gitStage":
                if (!repo(cwd) || f==null || !f.isFile()) throw new IOException();
                git(cwd,"add","--",name);break;
            case "gitUnstage":
                if (!repo(cwd) || f==null) throw new IOException();
                git(cwd,"reset","--",name);break;
            case "gitCommit":
                String msg=request.getString("message").trim();
                if(!repo(cwd) || msg.isEmpty() || msg.length()>200 ||
                    !request.getString("tree").equals(git(cwd,"write-tree").trim())) throw new IOException();
                git(cwd,"commit","-m",msg);break;
            case "gitDiff":
                if (!repo(cwd)) throw new IOException();
                return obj("type","diff","file",name,"text",git(cwd,"diff","--no-ext-diff","--no-textconv","--",name),
                    "staged",git(cwd,"diff","--cached","--no-ext-diff","--no-textconv","--",name));
            case "files": break;
            default: throw new IOException();
        }
        JSONArray files=new JSONArray();
        for(Map.Entry<String,File> candidate:candidates(cwd,128,false).entrySet())
            files.put(obj("name",candidate.getKey(),"size",candidate.getValue().length()));
        boolean repo=repo(cwd);
        JSONObject info=obj("type","files","files",files,"workspace",cwd.getName(),"projects",directories(),"repo",repo);
        if(repo) {
            try {
                info.put("changes",git(cwd,"status","--porcelain","--untracked-files=normal"));
                info.put("staged",git(cwd,"diff","--cached","--stat"));
                info.put("tree",git(cwd,"write-tree").trim());
            } catch(Exception e) {info.put("gitError",true);}
        }
        return info;
    }
}
