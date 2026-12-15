package icu.demacia1314.codex;

import java.io.*;
import java.nio.file.*;
import java.nio.file.attribute.BasicFileAttributes;
import java.util.*;

/** Copy only the visible contents of one explicitly picked tree. No persistent
 * storage grant, symlinks, replacement of existing projects or merge on error. */
final class ProjectImport {
    static final int MAX_ENTRIES=4096, MAX_DEPTH=24;
    static final long MAX_BYTES=128L*1024*1024;
    static final class Document {
        final String id,name;
        final boolean directory;
        final long size;
        Document(String token,String label,boolean folder,long length) {
            id=token;name=label;directory=folder;size=length;
        }
    }
    interface Source {
        List<Document> children(String id,int remaining) throws IOException;
        InputStream open(String id) throws IOException;
        void progress(int entries,long bytes) throws InterruptedIOException;
    }
    static final class Limit extends IOException {}
    private final Set<String> seen=new HashSet<>();
    private final Source source;
    private final byte[] buffer=new byte[64*1024];
    private long total;
    private ProjectImport(Source source){this.source=source;}

    private static String projectName(String label) {
        String name=label==null?"":label.replaceAll("[^\\p{L}\\p{N}_ .-]+","_")
            .replaceFirst("^[ .-]+","").replaceFirst("[ .]+$","");
        if(name.isEmpty())name="project";
        return name.substring(0,name.offsetByCodePoints(0,Math.min(name.codePointCount(0,name.length()),55)))
            .replaceFirst("[ .]+$","");
    }
    private static File target(File parent,String name)throws IOException {
        if(name==null || name.isEmpty() || name.equals(".") || name.equals("..")
                || name.indexOf('/')>=0 || name.indexOf('\\')>=0 || name.indexOf(':')>=0
                || name.length()>200 || name.matches("(?s).*[\\p{Cc}\\p{Cf}].*"))throw new IOException();
        File to=new File(parent,name);
        if(!to.getCanonicalFile().equals(new File(parent.getCanonicalFile(),name)) ||
            Files.exists(to.toPath(),LinkOption.NOFOLLOW_LINKS))throw new IOException();
        return to;
    }
    private void copy(Document dir,File destination,int depth) throws IOException {
        if(depth>MAX_DEPTH)throw new Limit();
        List<Document> entries=source.children(dir.id,MAX_ENTRIES-seen.size()+1);
        if(entries.size()>MAX_ENTRIES-seen.size()+1)throw new Limit();
        for(Document doc:entries) {
            if(seen.size()>MAX_ENTRIES)throw new Limit();
            if(doc.id==null || doc.id.isEmpty() || !seen.add(doc.id))throw new IOException();
            File to=target(destination,doc.name);
            if(doc.name.startsWith("."))continue;
            source.progress(seen.size()-1,total);
            if(doc.directory){
                Files.createDirectory(to.toPath());
                copy(doc,to,depth+1);
                continue;
            }
            if(doc.size>MAX_BYTES-total)throw new Limit();
            long before=total;
            try(InputStream in=source.open(doc.id);
                    OutputStream out=Files.newOutputStream(to.toPath(),StandardOpenOption.CREATE_NEW,StandardOpenOption.WRITE)) {
                if(in==null)throw new IOException();
                for(int n;(n=in.read(buffer))!=-1;) {
                    if(n<=0)throw new IOException();
                    if(n>MAX_BYTES-total)throw new Limit();
                    total+=n;
                    source.progress(seen.size()-1,total);
                    out.write(buffer,0,n);
                }
            }
            if(doc.size>=0 && total-before!=doc.size)throw new IOException();
        }
    }
    static String run(Source source,Document root,File projects,File scratch) throws IOException {
        if(!root.directory || root.id==null || root.id.isEmpty()
            || !Files.isDirectory(projects.toPath(),LinkOption.NOFOLLOW_LINKS))throw new IOException();
        Path staging=Files.createTempDirectory(scratch.toPath(),"picked-project-");
        boolean moved=false;
        try {
            ProjectImport transfer=new ProjectImport(source);
            transfer.seen.add(root.id);
            transfer.copy(root,staging.toFile(),0);
            String base=projectName(root.name);
            source.progress(transfer.seen.size()-1,transfer.total);
            File[] existing=projects.listFiles();
            if(existing==null || existing.length>=127)throw new Limit();
            for(int i=1;i<=129;i++) {
                String name=i==1?base:base+"_"+i;
                if(name.equals("workspace"))continue;
                File dir=ProjectText.child(projects,name);
                if(Files.exists(dir.toPath(),LinkOption.NOFOLLOW_LINKS))continue;
                Files.move(staging,dir.toPath());
                moved=true;
                return name;
            }
            throw new IOException();
        } finally {
            if(!moved) Files.walkFileTree(staging,new SimpleFileVisitor<Path>(){
                @Override public FileVisitResult visitFile(Path p,BasicFileAttributes attrs)throws IOException {
                    Files.delete(p);return FileVisitResult.CONTINUE;
                }
                @Override public FileVisitResult postVisitDirectory(Path p,IOException failure)throws IOException {
                    if(failure!=null)throw failure;
                    Files.delete(p);return FileVisitResult.CONTINUE;
                }
            });
        }
    }
}
