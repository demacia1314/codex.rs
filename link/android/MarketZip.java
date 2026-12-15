package icu.demacia1314.codex;

import java.io.*;
import java.nio.charset.StandardCharsets;
import java.nio.file.*;
import java.nio.file.attribute.BasicFileAttributes;
import java.util.*;
import java.util.zip.*;
import org.json.*;

/** Stage a user-selected archive in a fresh private folder. Only local marketplace
 * entries can be imported. No URL, script, permissions or symlink is followed. */
final class MarketZip implements AutoCloseable {
    static final String MANIFEST=".agents/plugins/marketplace.json", ROOT="pocket-market-imports";
    static final long LIMIT=24L*1024*1024, GITHUB_LIMIT=48L*1024*1024;
    // One process owns every picker and Core instance. Never reap an active
    // preview during an activity, network or workspace change.
    private static final String SESSION=UUID.randomUUID().toString(), STAMP=".pocket-preview";
    private static final java.util.concurrent.atomic.AtomicBoolean scanned=new java.util.concurrent.atomic.AtomicBoolean();
    private final Path stage;
    private final Map<Path,ZipEntry> remaining;
    private final Set<Path> folders;
    private final ZipFile archive;
    private boolean complete;
    final Path source;
    final String name;
    final long bytes;
    final List<String> plugins,skipped;

    private MarketZip(Path dir,Path root,long size,String title,List<String> items,List<String> omitted,
            ZipFile zip,Map<Path,ZipEntry> files,Set<Path> directories){
        archive=zip;remaining=files;folders=directories;
        stage=dir;source=root;name=title;bytes=size;plugins=items;skipped=omitted;
    }
    static void check(boolean ok) throws IOException {
        if(!ok)throw new IOException("Unsupported marketplace package");
    }
    private static Path file(Path base,String name) throws IOException {
        check(name.length()>0 && name.length()<=384 && !name.startsWith("/") &&
            !name.contains("\\") && !name.contains(":"));
        for(int i=0;i<name.length();i++)check(!Character.isISOControl(name.charAt(i)));
        String[] parts=name.split("/",-1);
        check(parts.length<=24);
        for(String part:parts)check(!part.isEmpty() && !part.equals(".") && !part.equals("..") && !part.equalsIgnoreCase(".git"));
        Path out=base.resolve(name);
        check(out.normalize().equals(out) && out.startsWith(base) && !out.equals(base));
        return out;
    }
    static JSONObject manifest(Path path) throws IOException,JSONException {
        check(Files.isRegularFile(path,LinkOption.NOFOLLOW_LINKS) && Files.size(path)<=256*1024);
        return new JSONObject(new String(Files.readAllBytes(path),StandardCharsets.UTF_8));
    }
    // Match Core's discovery order, including the explicit Agent Plugins v1
    // schema. An unrelated root plugin.json is not a Codex plugin manifest.
    private static String pluginName(Path directory) throws IOException,JSONException {
        Path root=directory.resolve("plugin.json");
        if(Files.exists(root,LinkOption.NOFOLLOW_LINKS)){
            JSONObject data=manifest(root);
            String schema=data.optString("$schema");
            if(schema.startsWith("https://agent-plugins.org/schemas/")){
                check("https://agent-plugins.org/schemas/1.0.0/plugin.schema.json".equals(schema));
                return data.getString("name");
            }
        }
        for(String prefix:new String[]{".codex-plugin",".claude-plugin",".cursor-plugin"}){
            Path file=directory.resolve(prefix).resolve("plugin.json");
            if(Files.exists(file,LinkOption.NOFOLLOW_LINKS))return manifest(file).getString("name");
        }
        throw new IOException("Missing plugin manifest");
    }
    static void recoverLater(File cache){
        if(scanned.compareAndSet(false,true))
            new Thread(()->recover(cache),"market-preview-cleanup").start();
    }
    static void recover(File cache){
        try(DirectoryStream<Path> list=Files.newDirectoryStream(cache.getCanonicalFile().toPath(),"market-preview-*")){
            for(Path dir:list){
                if(!Files.isDirectory(dir,LinkOption.NOFOLLOW_LINKS)
                    || !dir.getFileName().toString().matches("market-preview-[a-f0-9-]{36}"))continue;
                try {
                    Path marker=dir.resolve(STAMP);
                    if(!Files.isRegularFile(marker,LinkOption.NOFOLLOW_LINKS) || Files.size(marker)!=36)continue;
                    String id=new String(Files.readAllBytes(marker),StandardCharsets.US_ASCII);
                    if(!SESSION.equals(id) && UUID.fromString(id).toString().equals(id))discard(dir);
                }catch(IOException|SecurityException|IllegalArgumentException ignored){ /* Unverified or already gone. */ }
            }
        }catch(IOException|SecurityException|DirectoryIteratorException ignored){ /* Best effort. */ }
    }
    interface Progress { void update(boolean unpacking,long done,long total); }
    private static Path createStage(File cache) throws IOException {
        Path stage=Files.createDirectory(cache.getCanonicalFile().toPath().resolve("market-preview-"+UUID.randomUUID()));
        try {
            Files.write(stage.resolve(STAMP),SESSION.getBytes(StandardCharsets.US_ASCII),StandardOpenOption.CREATE_NEW);
            return stage;
        }catch(IOException | SecurityException failure){discard(stage);throw failure;}
    }
    // Keep the exact private ZIP open between preview and confirmation.
    // Cancelled previews only create the small manifest files they inspect.
    static MarketZip preview(File cache,InputStream input,String revision,long expected,Progress progress) throws Exception {
        Path stage=createStage(cache);
        ZipFile zip=null;
        boolean finished=false;
        try {
            Path archive=stage.resolve("source.zip"),base=Files.createDirectory(stage.resolve("data"));
            byte[] buffer=new byte[32768];
            long packed=0,limit=revision==null?LIMIT:GITHUB_LIMIT;
            check(expected<=limit);
            try(OutputStream out=Files.newOutputStream(archive,StandardOpenOption.CREATE_NEW)) {
                for(int n;(n=input.read(buffer))!=-1;){
                    packed+=n;check(packed<=limit && !Thread.currentThread().isInterrupted());
                    out.write(buffer,0,n);
                    if(progress!=null)progress.update(false,packed,expected);
                }
            }
            check(expected<0 || packed==expected);
            if(progress!=null)progress.update(true,0,0);
            zip=new ZipFile(archive.toFile());
            // The pinned TLS URL remains the source when a ZIP comment is absent.
            if(revision!=null && zip.getComment()!=null && !zip.getComment().isEmpty())
                check(revision.equals(zip.getComment()));
            MarketZip result=inspect(zip,stage,base,revision!=null,buffer,progress);
            finished=true;
            return result;
        } finally {
            if(!finished){
                if(zip!=null)try{zip.close();}catch(IOException ignored){}
                discard(stage);
            }
        }
    }
    private static void unpack(ZipFile zip,ZipEntry entry,Path to,Set<Path> folders,byte[] buffer) throws IOException {
        mkdir(to.getParent(),folders);
        try(OutputStream out=Files.newOutputStream(to,StandardOpenOption.CREATE_NEW)){
            copy(zip,entry,out,buffer);
        }
    }
    void prepare(Progress progress) throws IOException {
        check(!complete);
        int done=0;
        byte[] buffer=new byte[32768];
        try(ZipFile zip=archive){
            for(Map.Entry<Path,ZipEntry> item:remaining.entrySet()){
                check(!Thread.currentThread().isInterrupted());
                unpack(zip,item.getValue(),item.getKey(),folders,buffer);
                if(progress!=null)progress.update(true,++done,remaining.size());
            }
        }
        Files.delete(stage.resolve("source.zip"));
        remaining.clear();folders.clear();
        complete=true;
    }
    void requireComplete() throws IOException {check(complete);}
    private static void copy(ZipFile zip,ZipEntry entry,OutputStream out,byte[] buffer) throws IOException {
        CRC32 crc=new CRC32();
        long length=0;
        try(InputStream in=zip.getInputStream(entry)){
            for(int n;(n=in.read(buffer))!=-1;){
                length+=n;
                check(length<=entry.getSize() && !Thread.currentThread().isInterrupted());
                out.write(buffer,0,n);crc.update(buffer,0,n);
            }
        }
        check(length==entry.getSize() && crc.getValue()==entry.getCrc());
    }
    // Bound implicit directories too. Remembering created parents avoids a
    // failed mkdir/stat pair on every file in a large plugin tree.
    private static void mkdir(Path path,Set<Path> folders) throws IOException {
        if(!folders.add(path))return;
        check(folders.size()<=4096);
        mkdir(path.getParent(),folders);
        Files.createDirectory(path);
    }
    private static boolean bundled(Path path,Path root,Set<Path> sources){
        for(Path p=path.getParent();p!=null && !p.equals(root);p=p.getParent())
            if(sources.contains(p))return true;
        return false;
    }
    private static MarketZip inspect(ZipFile zip,Path stage,Path base,boolean git,byte[] buffer,Progress progress)
        throws IOException,JSONException {
        check(zip.size()>0 && zip.size()<=(git?12288:1024));
        long budget=git?96L*1024*1024:LIMIT;
        Map<Path,ZipEntry> files=new LinkedHashMap<>();
        Set<Path> paths=new HashSet<>();
        Path index=null;
        Enumeration<? extends ZipEntry> entries=zip.entries();
        int scanned=0;
        while(entries.hasMoreElements()){
            if(progress!=null)progress.update(true,++scanned,zip.size());
            check(!Thread.currentThread().isInterrupted());
            ZipEntry entry=entries.nextElement();
            String path=entry.getName();
            Path to=file(base,entry.isDirectory()?path.substring(0,path.length()-1):path);
            check(paths.add(to));
            if(entry.isDirectory()){check(entry.getSize()==0);continue;}
            check(entry.getSize()>=0 && entry.getSize()<=LIMIT && entry.getSize()<=budget);
            budget-=entry.getSize();
            files.put(to,entry);
            if(to.endsWith(MANIFEST)){
                check(index==null && base.relativize(to).getNameCount()<=4 && entry.getSize()<=256*1024);
                index=to;
            }
        }
        check(index!=null);
        Path root=index.getParent().getParent().getParent();
        ByteArrayOutputStream bytes=new ByteArrayOutputStream();
        copy(zip,files.remove(index),bytes,buffer);
        JSONObject data=new JSONObject(bytes.toString("UTF-8"));
        String name=data.getString("name");
        check(ServiceAddress.name(name) && !OfflineCatalog.NAME.equalsIgnoreCase(name));
        JSONArray plugins=data.getJSONArray("plugins"),local=new JSONArray();
        check(plugins.length()>0 && plugins.length()<=100);
        Set<String> names=new HashSet<>();
        Set<Path> sources=new HashSet<>(),metadata=new HashSet<>();
        List<String> ids=new ArrayList<>(),skipped=new ArrayList<>();
        for(int i=0;i<plugins.length();i++){
            JSONObject plugin=plugins.getJSONObject(i);
            String id=plugin.getString("name");
            check(id.matches("[A-Za-z0-9_-]{1,80}") && names.add(id.toLowerCase(Locale.ROOT)));
            JSONObject location=plugin.getJSONObject("source");
            String type=location.getString("source");
            if("url".equals(type) || "git-subdir".equals(type)){
                skipped.add(id);
                continue;
            }
            check("local".equals(type));
            String rel=location.getString("path");
            Path dir=file(root,rel.startsWith("./")?rel.substring(2):rel);
            check(sources.add(dir));
            for(String entry:new String[]{"plugin.json",".codex-plugin/plugin.json",".claude-plugin/plugin.json",".cursor-plugin/plugin.json"})
                metadata.add(dir.resolve(entry));
            local.put(plugin);ids.add(id);
        }
        check(!ids.isEmpty());
        // Re-encode a mixed catalog without the remote entries. Neither local
        // registration nor a subsequent Core install can resolve those URLs.
        byte[] output=skipped.isEmpty()?bytes.toByteArray():
            data.put("plugins",local).toString().getBytes(StandardCharsets.UTF_8);
        check(output.length<=256*1024);
        Set<Path> folders=new HashSet<>();
        folders.add(base);
        mkdir(index.getParent(),folders);
        Files.write(index,output,StandardOpenOption.CREATE_NEW);
        long size=output.length;
        Iterator<Map.Entry<Path,ZipEntry>> scan=files.entrySet().iterator();
        while(scan.hasNext()){
            check(!Thread.currentThread().isInterrupted());
            Map.Entry<Path,ZipEntry> item=scan.next();
            Path to=item.getKey();
            if((git || !skipped.isEmpty()) && !bundled(to,root,sources)){
                scan.remove();
                continue;
            }
            size+=item.getValue().getSize();
            if(metadata.contains(to)){
                check(item.getValue().getSize()<=256*1024);
                unpack(zip,item.getValue(),to,folders,buffer);
                scan.remove();
            }
        }
        for(int i=0;i<ids.size();i++){
            check(!Thread.currentThread().isInterrupted());
            String rel=local.getJSONObject(i).getJSONObject("source").getString("path");
            check(ids.get(i).equals(pluginName(root.resolve(rel).normalize())));
        }
        return new MarketZip(stage,root,size,name,ids,skipped,zip,files,folders);
    }
    static Path destination(File home) throws IOException {
        Path base=home.getCanonicalFile().toPath().resolve(ROOT);
        Files.createDirectories(base);
        check(Files.isDirectory(base,LinkOption.NOFOLLOW_LINKS));
        return base.resolve("source-"+UUID.randomUUID());
    }
    File activate(File home) throws IOException {
        requireComplete();
        Path dest=destination(home);
        Files.move(source,dest,StandardCopyOption.ATOMIC_MOVE);
        return dest.toFile();
    }
    static File managed(File home,String path) {
        try {
            Path base=home.getCanonicalFile().toPath().resolve(ROOT);
            if(!Files.isDirectory(base,LinkOption.NOFOLLOW_LINKS))return null;
            Path source=new File(path).toPath();
            if(source.endsWith(MANIFEST))source=source.getParent().getParent().getParent();
            if(source==null || !base.equals(source.getParent()) ||
                !source.getFileName().toString().matches("source-[a-f0-9-]{36}") ||
                !Files.isDirectory(source,LinkOption.NOFOLLOW_LINKS))return null;
            return source.toFile();
        }catch(IOException|RuntimeException ignored){return null;}
    }
    // Detach an obsolete revision atomically before background cleanup. An
    // immediate switch back to this hash must never race the previous delete.
    private static void retire(Path owned,Path stage) {
        try{Files.move(owned,stage.resolve("retired"),StandardCopyOption.ATOMIC_MOVE);}
        catch(IOException|SecurityException unavailable){discard(owned);}
    }
    void retire(Path owned){retire(owned,stage);}
    static void remove(File home,String path,File cache) {
        File source=managed(home,path);
        if(source!=null){
            GitHubMarket.forget(source.toPath());
            try{
                Path stage=createStage(cache);
                retire(source.toPath(),stage);
                discardLater(stage);
            }catch(IOException|SecurityException full){discard(source.toPath());}
        }
    }
    private static void discardLater(Path path){
        new Thread(()->discard(path),"marketplace-discard").start();
    }
    void closeLater(){new Thread(this::close,"marketplace-discard").start();}
    static void discard(Path owned){
        try{
            Path marker=owned.resolve(STAMP);
            Files.walkFileTree(owned,new SimpleFileVisitor<Path>(){
                @Override public FileVisitResult visitFile(Path p,BasicFileAttributes attrs) throws IOException {
                    if(!p.equals(marker))Files.deleteIfExists(p);
                    return FileVisitResult.CONTINUE;
                }
                @Override public FileVisitResult postVisitDirectory(Path p,IOException e) throws IOException {
                    if(e!=null)throw e;
                    if(p.equals(owned))Files.deleteIfExists(marker);
                    Files.deleteIfExists(p);return FileVisitResult.CONTINUE;
                }
            });
        }catch(IOException|SecurityException ignored){ /* cache may already have been released */ }
    }
    @Override public void close(){
        try{archive.close();}catch(IOException ignored){}
        discard(stage);
    }
}
