package icu.demacia1314.codex;

/** Per-thread, monotonic measurements. Never infer throughput from characters,
 * or count partial, failed, interrupted or restored turns as samples. */
final class TurnStats {
    private long begin, first, lastTotal, output, pendingDuration;
    private final java.util.Set<Object> decisions=new java.util.HashSet<>();
    private long waitingSince,paused;
    private String current="", latest="";
    private long firstSum, tokenSum, durationSum;
    long count;
    void start(String id,long now){
        current=id;begin=now;first=-1;lastTotal=-1;output=0;
        decisions.clear();paused=0;
    }
    // Count only time actually spent on a review card, once for overlapping
    // cards. Tool lookup, preview rendering and execution remain in the sample.
    void pending(String turn,Object request,long now) {
        if(!current.isEmpty() && current.equals(turn) && request!=null && now>=begin
                && decisions.add(request) && decisions.size()==1)waitingSince=now;
    }
    void decided(Object request,long now) {
        if(decisions.remove(request) && decisions.isEmpty() && now>=waitingSince)
            paused+=now-waitingSince;
    }
    void first(String id,long now){
        if(id.isEmpty() || !current.equals(id) || now<begin)return;
        if(!decisions.isEmpty())waitingSince=now; // the model was still writing
        if(first<0)first=Math.max(0,now-begin-paused);
    }
    Double liveFirst(){return !current.isEmpty() && first>=0?first/1e9:null;}
    boolean hasText(String id){return !id.isEmpty() && current.equals(id) && first>=0;}
    boolean acceptsContext(String id){
        return !id.isEmpty() && (current.isEmpty()?latest:current).equals(id);
    }
    void tokens(String id,long total,long last){
        if(id.isEmpty())return;
        if(current.equals(id)){
            if(total>=0){
                long delta=lastTotal>=0 && total>=lastTotal?total-lastTotal:last;
                if(delta>0 && delta<=Long.MAX_VALUE-output) output+=delta;
                lastTotal=total;
            } else if(last>0)output=last;
        } else if(latest.equals(id))addUsage(last);
    }
    private void addUsage(long n){
        if(pendingDuration>0 && n>0 && n<=Long.MAX_VALUE-tokenSum) {
            durationSum+=pendingDuration;
            tokenSum+=n;
            pendingDuration=0;
        }
    }
    void finish(String id,long now,boolean completed){
        if(id.isEmpty() || !current.equals(id))return;
        current="";
        decisions.clear();
        long duration=now-begin-paused;
        if(!completed || first<0 || duration<=0 || duration<first)return;
        latest=id;count++;
        firstSum+=first;
        pendingDuration=duration;
        addUsage(output);
    }
    Double firstSeconds(){return count>0?firstSum/(count*1e9):null;}
    Double tokensPerSecond(){return durationSum>0?tokenSum*1e9/durationSum:null;}
}
