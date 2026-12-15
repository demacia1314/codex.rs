package icu.demacia1314.codex;

import android.content.Context;
import java.io.*;
import java.nio.file.*;

/** Copies four signed, data-only assets on a user-initiated catalog import. */
final class OfflineCatalog {
    private OfflineCatalog() {}
    static final String NAME="pocket-offline";
    static File prepare(Context owner) throws IOException {
        File base=owner.getNoBackupFilesDir().getCanonicalFile();
        File root=new File(base,NAME);
        if(!root.isDirectory() && !root.mkdir()) throw new IOException();
        if(!root.equals(root.getCanonicalFile())) throw new IOException();
        String plugin="plugins/pocket-kit/";
        copy(owner,root,"pocket-plugin.json",plugin+".codex-plugin/plugin.json");
        copy(owner,root,"pocket-layout.md",plugin+"skills/pocket-layout/SKILL.md");
        copy(owner,root,"pocket-changes.md",plugin+"skills/pocket-changes/SKILL.md");
        copy(owner,root,"pocket-market.json",".agents/plugins/marketplace.json");
        return root;
    }
    private static void copy(Context owner,File root,String asset,String path) throws IOException {
        File file=new File(root,path);
        if(!file.equals(file.getCanonicalFile())) throw new IOException();
        Path parent=file.toPath().getParent();
        Files.createDirectories(parent);
        Path tmp=Files.createTempFile(parent,".pocket-",null);
        try(InputStream in=owner.getAssets().open(asset)){
            Files.copy(in,tmp,StandardCopyOption.REPLACE_EXISTING);
            Files.move(tmp,file.toPath(),StandardCopyOption.ATOMIC_MOVE,StandardCopyOption.REPLACE_EXISTING);
        } finally {Files.deleteIfExists(tmp);}
    }
}
