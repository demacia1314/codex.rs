package icu.demacia1314.codex;
public final class TurnStatsCheck {
    static final long SEC=1_000_000_000L;
    static void check(boolean v){if(!v)throw new AssertionError();}
    public static void main(String[] args){
        TurnStats stats=new TurnStats();
        stats.tokens("past",100,30);
        stats.start("a",SEC);
        stats.first("other",SEC);stats.first("a",SEC+SEC/5);stats.first("a",2*SEC);
        stats.tokens("a",104,4);stats.tokens("a",104,4);stats.tokens("a",110,6);
        stats.finish("a",3*SEC,true);stats.finish("a",4*SEC,true);
        stats.tokens("a",110,6);
        check(stats.count==1 && stats.firstSeconds()==.2 && stats.tokensPerSecond()==5.);
        check(stats.acceptsContext("a"));
        stats.start("b",5*SEC);
        check(!stats.acceptsContext("a") && stats.acceptsContext("b"));
        stats.first("b",5*SEC+SEC/2);
        stats.finish("b",6*SEC,true);
        check(stats.count==2 && stats.firstSeconds()==.35 && stats.tokensPerSecond()==5.);
        check(!stats.acceptsContext("a") && stats.acceptsContext("b"));
        stats.tokens("a",110,20);
        stats.tokens("b",130,20);stats.tokens("b",130,20);
        check(stats.tokensPerSecond()==10.);
        stats.start("c",7*SEC);stats.tokens("c",220,90);stats.finish("c",8*SEC,true);
        stats.start("d",9*SEC);stats.first("d",9*SEC);stats.finish("d",10*SEC,false);
        check(stats.count==2 && stats.tokensPerSecond()==10.);
        TurnStats separate=new TurnStats();
        check(separate.firstSeconds()==null && separate.tokensPerSecond()==null);
        separate.start("e",0);
        separate.pending("d",2,0); // stale
        separate.pending("e",1,SEC);
        separate.pending("e",1,2*SEC);
        separate.pending("e",3,5*SEC);
        separate.decided(1,6*SEC);
        separate.decided(2,7*SEC);
        separate.decided(3,8*SEC);
        separate.decided(3,9*SEC);
        check(separate.liveFirst()==null);
        separate.first("e",10*SEC);
        check(separate.liveFirst()==3.);
        separate.pending("e",4,11*SEC);
        separate.first("e",14*SEC); // still streaming
        separate.decided(4,16*SEC);
        separate.finish("e",19*SEC,true);
        separate.tokens("e",1030,100);
        check(separate.liveFirst()==null && separate.firstSeconds()==3. && separate.tokensPerSecond()==10.);
        separate.start("f",20*SEC);
        separate.pending("f",5,21*SEC);
        separate.finish("f",26*SEC,false);
        separate.start("g",27*SEC);
        separate.decided(5,28*SEC);
        separate.first("g",29*SEC);
        check(separate.liveFirst()==2.);
        separate.finish("g",30*SEC,true);
        check(separate.firstSeconds()==2.5 && separate.tokensPerSecond()==10.);
        System.out.println("turn stats, overlapping reviews, stale, concurrent, duplicate, late and interrupted samples OK");
    }
}
