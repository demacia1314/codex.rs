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
        File f=child(cwd,name);
        File tmp=File.createTempFile(".edit-",".tmp",cwd);
        try {
            try(FileOutputStream out=new FileOutputStream(tmp)){out.write(bytes);out.getFD().sync();}
            f=child(cwd,name);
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
