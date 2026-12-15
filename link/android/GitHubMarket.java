package icu.demacia1314.codex;

import java.io.*;
import java.net.*;
import java.nio.charset.StandardCharsets;
import java.nio.file.*;
import java.util.*;
import org.json.*;
import static icu.demacia1314.codex.MarketZip.check;

/** A public repository chosen in the foreground. This is a source catalog only.
 * The Core install action is always separate. Never supply credentials, trust a
 * URL from a manifest, or let an imported ZIP define its own update origin. */
final class GitHubMarket {
    private static final String REVISION="[0-9a-f]{40}(?:[0-9a-f]{24})?";
    private static final String PREFIX="rev-";
    final String repo, name, revision;
    private final Path root;
    private final Set<String> previous=new LinkedHashSet<>();

    GitHubMarket(String parsed){this(parsed,"","",null);}
    private GitHubMarket(String id,String title,String commit,Path path){
        repo=id;name=title;revision=commit;root=path;
    }
    boolean updating(){return root!=null;}
    static String parse(String input){
        if(input==null || input.length()>200 || input.matches("(?s).*[\\p{Cntrl}].*"))return "";
        String id=input.trim().replaceFirst("(?i)^https://github\\.com/","")
            .replaceFirst("/$","").replaceFirst("(?i)\\.git$","");
        if(!id.matches("[A-Za-z0-9](?:[A-Za-z0-9-]{0,37}[A-Za-z0-9])?/[A-Za-z0-9._-]{1,100}"))return "";
        String project=id.substring(id.indexOf('/')+1);
        if(project.equals(".") || project.endsWith(".") || project.toLowerCase(Locale.ROOT).endsWith(".git"))return "";
        return id;
    }
    String commit(String location) throws IOException {
        String prefix="https://codeload.github.com/"+repo+"/zip/";
        check(location!=null && location.regionMatches(true,0,prefix,0,prefix.length()));
        String hash=location.substring(prefix.length());
        check(hash.matches(REVISION));
        return hash;
    }

    /** Resolve the default branch once. The preview and installation use exactly
     * the bytes read for that revision. A second redirect is never followed. */
    final class Transfer {
        private volatile HttpURLConnection active;
        private volatile boolean cancelled;
        String hash="";
        void cancel(){
            cancelled=true;
            HttpURLConnection connection=active;
            if(connection!=null)new Thread(connection::disconnect,"marketplace-cancel").start();
        }
        private HttpURLConnection connect(String address) throws IOException {
            HttpURLConnection c=NetworkRoute.open(new URL(address));
            c.setInstanceFollowRedirects(false);
            c.setUseCaches(false);
            c.setConnectTimeout(12000);
            c.setReadTimeout(15000);
            c.setRequestProperty("User-Agent","codex.rs Android");
            c.setRequestProperty("Accept-Encoding","identity");
            active=c;
            check(!cancelled);
            return c;
        }
        MarketZip read(File cache,MarketZip.Progress progress) throws Exception {
            check(!repo.isEmpty() && repo.equals(parse(repo)));
            Timer timer=new Timer("marketplace-timeout",true);
            timer.schedule(new TimerTask(){public void run(){cancel();}},150000);
            try {
                HttpURLConnection head=connect("https://github.com/"+repo+"/archive/HEAD.zip");
                check(head.getResponseCode()==HttpURLConnection.HTTP_MOVED_TEMP);
                hash=commit(head.getHeaderField("Location"));
                head.disconnect();active=null;
                if(hash.equals(revision))return null;
                HttpURLConnection download=connect("https://codeload.github.com/"+repo+"/zip/"+hash);
                check(download.getResponseCode()==HttpURLConnection.HTTP_OK &&
                    download.getContentLengthLong()<=MarketZip.GITHUB_LIMIT);
                MarketZip result=null;
                try(InputStream input=download.getInputStream()){
                    result=MarketZip.preview(cache,input,hash,download.getContentLengthLong(),progress);
                    check(!cancelled && (!updating() || result.name.equals(name)));
                }catch(Exception error){
                    if(result!=null)result.close();
                    throw error;
                }
                return result;
            }finally{
                timer.cancel();
                if(active!=null)active.disconnect();
                active=null;
            }
        }
    }

    // Only the app writes this sibling of the managed source. The downloaded
    // tree is below a revision directory and cannot supply this metadata.
    private static Path origin(Path path){return path.resolveSibling(path.getFileName()+".github");}
    static void forget(Path path){
        try{Files.deleteIfExists(origin(path));}catch(IOException|SecurityException ignored){}
    }
    static GitHubMarket existing(File home,String path,String name){
        File dir=MarketZip.managed(home,path);
        if(dir==null)return null;
        try {
            Path root=dir.toPath(),info=origin(root),index=root.resolve(MarketZip.MANIFEST);
            if(!Files.isRegularFile(info,LinkOption.NOFOLLOW_LINKS) || Files.size(info)>160)return null;
            String repo=new String(Files.readAllBytes(info),StandardCharsets.UTF_8);
            check(!repo.isEmpty() && repo.equals(parse(repo)) &&
                Files.isDirectory(root.resolve(".agents"),LinkOption.NOFOLLOW_LINKS) &&
                Files.isDirectory(index.getParent(),LinkOption.NOFOLLOW_LINKS));
            JSONObject data=MarketZip.manifest(index);
            check(name.equals(data.getString("name")));
            JSONArray plugins=data.getJSONArray("plugins");
            check(plugins.length()>0 && plugins.length()<=100);
            String first=plugins.getJSONObject(0).getJSONObject("source").getString("path");
            String folder=first.split("/",3)[1];
            check(folder.matches(PREFIX+REVISION) && Files.isDirectory(root.resolve(folder),LinkOption.NOFOLLOW_LINKS));
            GitHubMarket target=new GitHubMarket(repo,name,folder.substring(PREFIX.length()),root);
            for(int i=0;i<plugins.length();i++){
                String id=plugins.getJSONObject(i).getString("name");
                check(id.matches("[A-Za-z0-9_-]{1,80}") && target.previous.add(id));
                JSONObject source=plugins.getJSONObject(i).getJSONObject("source");
                check(source.getString("source").equals("local") &&
                    source.getString("path").startsWith("./"+folder+"/"));
            }
            return target;
        }catch(IOException|JSONException|RuntimeException invalid){return null;}
    }

    Set<String> added(MarketZip bundle){
        Set<String> ids=new LinkedHashSet<>(bundle.plugins);
        ids.removeAll(previous);
        return ids;
    }
    Set<String> removed(MarketZip bundle){
        Set<String> ids=new LinkedHashSet<>(previous);
        ids.removeAll(bundle.plugins);
        return ids;
    }
    /** Keep Core's configured directory stable. Publish the complete tree first,
     * then atomically replace its small index. No in-place edits to live files. */
    File apply(File home,MarketZip bundle,String hash) throws IOException,JSONException {
        bundle.requireComplete();
        check(!repo.isEmpty() && repo.equals(parse(repo)) && hash.matches(REVISION) && !hash.equals(revision));
        if(updating()){
            GitHubMarket current=existing(home,root.toString(),name);
            check(current!=null && current.repo.equals(repo) && current.revision.equals(revision)
                && name.equals(bundle.name));
        }
        JSONObject data=MarketZip.manifest(bundle.source.resolve(MarketZip.MANIFEST));
        JSONArray plugins=data.getJSONArray("plugins");
        for(int i=0;i<plugins.length();i++){
            JSONObject source=plugins.getJSONObject(i).getJSONObject("source");
            String path=source.getString("path");
            source.put("path","./"+PREFIX+hash+"/"+(path.startsWith("./")?path.substring(2):path));
        }
        byte[] index=data.toString().getBytes(StandardCharsets.UTF_8);
        check(index.length<=256*1024);
        Path base=updating()?root:Files.createDirectory(MarketZip.destination(home));
        Path dest=base.resolve(PREFIX+hash),target=base.resolve(MarketZip.MANIFEST);
        Path pending=base.resolve("index-"+UUID.randomUUID());
        boolean installed=false,moved=false,marked=false;
        try {
            if(!updating()){
                Files.createDirectories(target.getParent());
                Files.write(origin(base),repo.getBytes(StandardCharsets.UTF_8),StandardOpenOption.CREATE_NEW);
                marked=true;
            }
            Files.write(pending,index,StandardOpenOption.CREATE_NEW);
            check(!Files.exists(dest,LinkOption.NOFOLLOW_LINKS));
            Files.move(bundle.source,dest,StandardCopyOption.ATOMIC_MOVE);
            moved=true;
            Files.move(pending,target,StandardCopyOption.ATOMIC_MOVE,StandardCopyOption.REPLACE_EXISTING);
            installed=true;
        } finally {
            if(!installed){
                if(marked)forget(base);
                if(!updating())bundle.retire(base);
                else {
                    if(moved)bundle.retire(dest);
                    try{Files.deleteIfExists(pending);}catch(IOException|SecurityException ignored){}
                }
            }
        }
        if(updating())bundle.retire(base.resolve(PREFIX+revision));
        return base.toFile();
    }
}
