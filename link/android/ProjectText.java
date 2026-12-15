package icu.demacia1314.codex;

import java.io.*;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.nio.file.*;
import java.util.*;

/** Files exposed by the on-device project panel. A preview never grants
 * permission to operate on a later version of the same file. */
final class ProjectText {
    static final int LIMIT=131072;
    static File child(File parent,String name) throws IOException {
        if(!name.matches("[\\p{L}\\p{N}_][\\p{L}\\p{N}._ -]{0,69}") || name.endsWith(".") || name.endsWith(" "))throw new IOException();
        if(!Files.isDirectory(parent.toPath(),LinkOption.NOFOLLOW_LINKS))throw new IOException();
        File f=new File(parent,name);
        if(Files.isSymbolicLink(f.toPath()) || !f.getCanonicalFile().equals(new File(parent.getCanonicalFile(),name)))throw new IOException();
        return f;
    }
    // Project roots remain a single trusted component. Within a selected
    // project resolve each visible component independently, never a URI or
    // absolute file name. No symbolic links in the chain are allowed.
    static File relative(File root,String path) throws IOException {
        if(path.length()>480)throw new IOException();
        String[] parts=path.split("/",-1);
        if(parts.length>25)throw new IOException();
        File cursor=root;
        for(String part:parts) {
            if(part.isEmpty() || part.startsWith(".") || part.endsWith(".") || part.endsWith(" ")
                || part.length()>200 || part.matches("(?s).*[\\p{Cc}\\p{Cf}\\\\:].*")
                || !Files.isDirectory(cursor.toPath(),LinkOption.NOFOLLOW_LINKS))throw new IOException();
            File next=new File(cursor,part);
            if(Files.isSymbolicLink(next.toPath()) ||
                !next.getCanonicalFile().equals(new File(cursor.getCanonicalFile(),part)))throw new IOException();
            cursor=next;
        }
        return cursor;
    }
    static Map<String,File> candidates(File root,int limit,boolean textOnly)throws IOException {
        Map<String,File> found=new LinkedHashMap<>();
        Deque<String> prefixes=new ArrayDeque<>();
        prefixes.add("");
        int budget=4096;
        while(!prefixes.isEmpty() && budget>0 && found.size()<limit) {
            String prefix=prefixes.remove();
            File dir=prefix.isEmpty()?root:relative(root,prefix);
            if(!Files.isDirectory(dir.toPath(),LinkOption.NOFOLLOW_LINKS))continue;
            List<String> names=new ArrayList<>();
            try(DirectoryStream<Path> stream=Files.newDirectoryStream(dir.toPath())) {
                for(Path p:stream) {
                    if(--budget<0)break;
                    String name=p.getFileName().toString();
                    if(!name.startsWith("."))names.add(name);
                }
            }
            Collections.sort(names);
            for(String part:names) {
                String name=prefix.isEmpty()?part:prefix+"/"+part;
                File file;
                try {file=relative(dir,part);}catch(IOException invalid){continue;}
                if(name.length()>480)continue;
                if(Files.isDirectory(file.toPath(),LinkOption.NOFOLLOW_LINKS)) {
                    if(name.chars().filter(c->c=='/').count()<24)prefixes.add(name);
                } else if(Files.isRegularFile(file.toPath(),LinkOption.NOFOLLOW_LINKS) && (!textOnly || file.length()<=LIMIT)) {
                    found.put(name,file);
                    if(found.size()>=limit)break;
                }
            }
        }
        return found;
    }
    static byte[] read(File file) throws IOException {
        if(!Files.isRegularFile(file.toPath(),LinkOption.NOFOLLOW_LINKS) || file.length()>LIMIT)throw new IOException();
        byte[] bytes=new byte[(int)file.length()];
        try(DataInputStream in=new DataInputStream(Files.newInputStream(file.toPath(),LinkOption.NOFOLLOW_LINKS))){
            in.readFully(bytes);
            if(in.read()!=-1)throw new IOException();
        }
        return bytes;
    }
    static String text(byte[] data) throws IOException {
        String value=StandardCharsets.UTF_8.newDecoder().decode(ByteBuffer.wrap(data)).toString();
        if(value.indexOf(0)>=0)throw new IOException();
        return value;
    }
    static byte[] encode(String value) throws IOException {
        if(value.length()>LIMIT || value.indexOf(0)>=0 || !StandardCharsets.UTF_8.newEncoder().canEncode(value))throw new IOException();
        byte[] bytes=value.getBytes(StandardCharsets.UTF_8);
        if(bytes.length>LIMIT)throw new IOException();
        return bytes;
    }
    static void save(File cwd,String name,byte[] expected,String value) throws IOException {
        byte[] bytes=encode(value);
        File f=relative(cwd,name);
        File tmp=File.createTempFile(".edit-",".tmp",f.getParentFile());
        try {
            try(FileOutputStream out=new FileOutputStream(tmp)){out.write(bytes);out.getFD().sync();}
            f=relative(cwd,name);
            if(expected==null) {
                // A non-replacing same-directory move works on Android app
                // storage where the OS disallows creating hard links.
                Files.move(tmp.toPath(),f.toPath());
            } else {
                if(!Arrays.equals(expected,read(f)))throw new IOException();
                Files.move(tmp.toPath(),f.toPath(),StandardCopyOption.ATOMIC_MOVE,StandardCopyOption.REPLACE_EXISTING);
            }
        } finally {tmp.delete();}
    }
    static String replace(String text,String before,String after) throws IOException {
        if(before.isEmpty() || before.equals(after) || before.length()>8192 || after.length()>8192)throw new IOException();
        int start=text.indexOf(before);
        if(start<0 || start!=text.lastIndexOf(before))throw new IOException();
        String value=text.substring(0,start)+after+text.substring(start+before.length());
        if(value.isEmpty())throw new IOException();
        encode(value);
        return value;
    }
    static String section(String content,int first,int count) throws IOException {
        if(first<1 || count<1 || count>200)throw new IOException();
        int at=0;
        for(int n=1;n<first;n++){
            at=content.indexOf('\n',at)+1;
            if(at==0 || at>=content.length())throw new IOException();
        }
        int end=at;
        for(int n=0;n<count && end<content.length();n++){
            int lf=content.indexOf('\n',end);
            end=lf<0?content.length():lf+1;
        }
        if(end-at>8192)throw new IOException();
        return content.substring(at,end);
    }
}
