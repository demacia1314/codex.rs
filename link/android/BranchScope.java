package icu.demacia1314.codex;

import java.util.*;

/** The boundary belongs to the source conversation at the time of the tap. */
final class BranchScope {
    private final List<String> prefix;
    private BranchScope(List<String> turns,int end) {
        prefix=new ArrayList<>(turns.subList(0,end));
    }
    static BranchScope capture(List<String> turns,String before,String after) {
        if(turns.isEmpty() || !before.isEmpty() && !after.isEmpty())return null;
        Set<String> known=new HashSet<>();
        for(String id:turns)if(id==null || id.isEmpty() || !known.add(id))return null;
        if(before.isEmpty() && after.isEmpty())return new BranchScope(turns,turns.size());
        int cut=turns.indexOf(before.isEmpty()?after:before);
        return cut<0?null:new BranchScope(turns,cut+(before.isEmpty()?1:0));
    }
    boolean matches(List<String> turns) {return prefix.equals(turns);}

    static String title(String original,boolean edit,boolean zh) {
        String tag=edit?(zh?"编辑":"Edit"):(zh?"分支":"Fork");
        String first=original.split("\n",2)[0].trim().replaceFirst("^((分支|Fork|编辑|Edit) · )+","");
        if(first.isEmpty())return tag;
        int end=first.offsetByCodePoints(0,Math.min(72,first.codePointCount(0,first.length())));
        return tag+" · "+first.substring(0,end);
    }
}
