package icu.demacia1314.codex;

import java.io.*;
import java.nio.file.*;
import java.nio.file.attribute.BasicFileAttributes;
import java.util.*;
import static icu.demacia1314.codex.ProjectText.*;

final class ProjectImportCheck {
    static final class Tree implements ProjectImport.Source {
        final Map<String,List<ProjectImport.Document>> docs=new HashMap<>();
        int limit=9999;
        Tree() {
            docs.put("r",Arrays.asList(dir("d","src"),dir("g",".git"),file("h",".env",10),file("a","README.md",4)));
            docs.put("d",Arrays.asList(file("b","测试 2.txt",-1)));
        }
        public List<ProjectImport.Document> children(String id,int remaining)throws IOException {
            if(!docs.containsKey(id))throw new IOException();
            return docs.get(id);
        }
        public InputStream open(String id){
            if(id.equals("h"))throw new AssertionError("hidden files must not be opened");
            return new ByteArrayInputStream(new byte[]{116,101,115,116});
        }
        public void progress(int entries,long bytes)throws InterruptedIOException {
            if(entries>limit)throw new InterruptedIOException();
        }
    }
    static ProjectImport.Document dir(String id,String name){return new ProjectImport.Document(id,name,true,-1);}
    static ProjectImport.Document file(String id,String name,long size){return new ProjectImport.Document(id,name,false,size);}
    private interface Action {void run()throws Exception;}
    private static void reject(Action a)throws Exception {
        try{a.run();throw new AssertionError("unsafe import succeeded");}
        catch(IOException expected){}
    }
    private static void check(boolean test){if(!test)throw new AssertionError();}
    static void run()throws Exception {
        Path home=Files.createTempDirectory(Paths.get("/data/local/tmp"),"project-qa-");
        try {
            File projects=Files.createDirectory(home.resolve("projects")).toFile();
            File stage=Files.createDirectory(home.resolve("cache")).toFile();
            Tree tree=new Tree();
            ProjectImport.Document root=dir("r","示例");
            String key=ProjectImport.run(tree,root,projects,stage);
            check(key.equals("示例") && stage.list().length==0);
            File repo=child(projects,key);
            File sample=relative(repo,"src/测试 2.txt");
            check(text(read(sample)).equals("test"));
            check(!new File(repo,".git").exists() && !new File(repo,".env").exists());
            check(candidates(repo,100,true).size()==2);
            save(repo,"src/测试 2.txt",read(sample),"updated");
            check(text(read(sample)).equals("updated"));
            String next=ProjectImport.run(tree,root,projects,stage);
            check(next.equals("示例_2") && text(read(sample)).equals("updated"));
            Files.createSymbolicLink(new File(repo,"escape").toPath(),projects.toPath());
            for(String name:new String[]{"../a","src/../../x","src//f","src/./f","/file","src/.env","src/..","src/a:b","src/a\\b","escape/test","src/x\u200dy"})
                reject(()->relative(repo,name));
            check(candidates(repo,100,true).size()==2);
            for(ProjectImport.Document bad:new ProjectImport.Document[]{
                    dir("d","src"), dir("r","loop"), file("f","../x",0),file("a","alias",4),
                    file("f","a/b",4),file("f","wrong-size",1),file("f","huge",ProjectImport.MAX_BYTES+1),
                    file("f","README.md",4),file("f","test\nname",4)}) {
                Tree input=new Tree();
                input.docs.put("r",Arrays.asList(file("a","README.md",4),bad));
                if(bad.id.equals("d"))input.docs.put("d",Arrays.asList(dir("d","loop")));
                reject(()->ProjectImport.run(input,root,projects,stage));
                check(stage.list().length==0 && projects.list().length==2);
            }
            tree.limit=1;
            reject(()->ProjectImport.run(tree,root,projects,stage));
            check(stage.list().length==0 && projects.list().length==2);
            System.out.println("Project trees: selected root, nested UTF-8 edits, no overwrite, hidden entries, cancellation, size, cycles, symlinks and traversal passed.");
        } finally {
            Files.walkFileTree(home,new SimpleFileVisitor<Path>(){
                public FileVisitResult visitFile(Path p,BasicFileAttributes a)throws IOException{
                    Files.delete(p);return FileVisitResult.CONTINUE;
                }
                public FileVisitResult postVisitDirectory(Path p,IOException failure)throws IOException{
                    Files.delete(p);return FileVisitResult.CONTINUE;
                }
            });
        }
    }
}
