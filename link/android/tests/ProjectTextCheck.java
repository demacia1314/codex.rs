package icu.demacia1314.codex;

import java.io.*;
import java.nio.file.Files;
import static icu.demacia1314.codex.ProjectText.*;

public final class ProjectTextCheck {
    interface Attempt {void run() throws Exception;}
    static void reject(Attempt f) throws Exception {
        try{f.run();throw new AssertionError("accepted invalid operation");}catch(IOException expected){}
    }
    static void check(boolean x){if(!x)throw new AssertionError();}
    public static void main(String[] args) throws Exception {
        File dir=Files.createTempDirectory("codex-text-check").toFile();
        File file=child(dir,"测试 1.md");
        try {
            for(String name:new String[]{"","..",".git","../bad","a/b","a\\b","x. ","\u200babc","a/../../b","a:b","a\nb",".env"})
                reject(()->child(dir,name));
            save(dir,file.getName(),null,"line 1\nline 2\n第三行\n");
            reject(()->save(dir,file.getName(),null,"do not replace"));
            byte[] expected=read(file);
            String before=text(expected);
            check(section(before,2,1).equals("line 2\n"));
            check(section(before,2,200).equals("line 2\n第三行\n"));
            reject(()->section(before,0,1));
            reject(()->section(before,4,1));
            reject(()->replace("aaa","aa","b"));
            reject(()->replace("all","all",""));
            reject(()->replace(before,"line","changed"));
            reject(()->replace(before,"line 2","a\0b"));
            reject(()->replace(before,"line 2","\ud83c"));
            String next=replace(before,"line 2","替换内容");
            save(dir,file.getName(),expected,next);
            reject(()->save(dir,file.getName(),expected,before));
            check(text(read(file)).equals(next));
            reject(()->encode("大".repeat(50000)));
            reject(()->text(new byte[]{(byte)0xff}));
            check(dir.list().length==1);
            System.out.println("UTF-8, bounds, stale snapshots, collisions and paths OK");
        }finally{file.delete();dir.delete();}
    }
}
