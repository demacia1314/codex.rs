package icu.demacia1314.codex;
import java.util.*;

public class BranchScopeCheck {
    static void check(boolean b) { if(!b)throw new AssertionError(); }
    public static void main(String[] args) {
        List<String> active=new ArrayList<>(Arrays.asList("a","b","c"));
        BranchScope edit=BranchScope.capture(active,"b","");
        check(edit.matches(List.of("a")));
        check(!edit.matches(List.of("a","c")));
        check(!edit.matches(List.of("a","a")));
        check(!edit.matches(List.of("b")));
        check(!edit.matches(List.of()));
        check(BranchScope.capture(active,"a","").matches(List.of()));
        check(BranchScope.capture(active,"","b").matches(List.of("a","b")));
        check(!BranchScope.capture(active,"","b").matches(List.of("b")));
        check(BranchScope.capture(active,"","").matches(active));
        check(BranchScope.capture(active,"missing","")==null);
        check(BranchScope.capture(active,"b","c")==null);
        active.add("a");
        check(BranchScope.capture(active,"","")==null);
        active.clear();
        check(edit.matches(List.of("a")));
        check("编辑 · 你好".equals(BranchScope.title("Fork · 你好",true,true)));
        check("Fork · Sample".equals(BranchScope.title("编辑 · Edit · Sample\nlater",false,false)));
        check("Edit".equals(BranchScope.title("  ",true,false)));
        check(BranchScope.title("🌱".repeat(85),true,false).equals("Edit · "+"🌱".repeat(72)));
        System.out.println("Exact Android fork cut, retained turns and labels OK");
    }
}
