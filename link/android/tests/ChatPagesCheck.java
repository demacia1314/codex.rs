package icu.demacia1314.codex;

import java.util.List;

public final class ChatPagesCheck {
    private static void check(boolean ok){if(!ok)throw new AssertionError();}
    public static void main(String[] args) {
        ChatPages p=new ChatPages();
        int initial=p.revision();
        p.start(1,new ChatPages.Page("",false));
        check(!p.current(initial));
        check(p.finish(1,List.of("first"),"p2"));
        int rev=p.revision();
        check(p.current(rev) && !p.current(initial) && p.hasNext() && p.move(-1)==null);
        check(p.contains("first",false) && !p.contains("first",true));
        p.start(2,p.move(1));
        p.start(3,new ChatPages.Page("  needle  ",true));
        check(!p.finish(2,List.of("too-late"),"next"));
        check(p.loading() && p.finish(3,List.of("archived"),"two"));
        check(!p.contains("first",false) && p.contains("archived",true) && !p.contains("archived",false));
        check(p.move(1).query.equals("needle") && p.move(1).archived && p.move(1).number==2);
        p.start(4,p.move(1));
        p.fail(4);
        check(p.failed() && p.page().number==1 && p.contains("archived",true));
        p.start(5,p.move(1));
        check(p.finish(5,List.of("archived2"),"three"));
        p.start(6,p.move(1));
        check(p.finish(6,List.of("archived3"),"two") && !p.hasNext());
        check(p.move(-1).number==2 && p.move(-1).cursor.equals("two"));
        p.start(7,p.move(-1));
        p.reset();
        check(!p.finish(7,List.of("old-project"),""));
        check(p.page().query.isEmpty() && !p.page().archived);
        check(!p.contains("old-project",false) && !p.contains("archived3",true));
        check(p.move(1)==null && p.move(-1)==null && p.move(3)==null);
        ChatPages.Scan s=new ChatPages.Scan(new ChatPages.Page("  scopeALPHA ",false));
        check(s.include("a1","Fork · ScopeAlpha") && !s.include("a1","ScopeAlpha"));
        check(!s.include("a2","ScopeBeta") && s.include("scopeAlpha-b","First chat"));
        check(s.advance("new") && !s.advance("new") && s.next("new").isEmpty());
        check(!s.advance(""));
        s=new ChatPages.Scan(new ChatPages.Page("日志",true));
        check(s.include("xyz","同步日志") && !s.include("xy","日常"));
        for(int i=0;i<7;i++) check(s.advance("page-"+i));
        check(!s.advance("later") && s.next("later").equals("later"));
        System.out.println("Scoped history, query, archive, stale pages and cycles OK");
    }
}
