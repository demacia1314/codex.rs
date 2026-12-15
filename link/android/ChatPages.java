package icu.demacia1314.codex;

import java.util.Collection;
import java.util.HashSet;
import java.util.Locale;
import java.util.Set;

/** Owns app-server cursors. The UI only receives a revision and directions.
 * A failed or late response must never lend another project its thread ids. */
final class ChatPages {
    static final class Page {
        final String query, cursor;
        final boolean archived;
        final Page previous;
        final int number;
        Page(String query, boolean archived) { this(query.trim(),archived,"",null); }
        private Page(String query,boolean archived,String cursor,Page previous) {
            this.query=query;
            this.archived=archived;
            this.cursor=cursor;
            this.previous=previous;
            number=previous==null?1:previous.number+1;
        }
        Page after(String cursor) {
            if(cursor.isEmpty() || cursor.length()>4096)return null;
            for(Page p=this;p!=null;p=p.previous) if(p.cursor.equals(cursor)) return null;
            return new Page(query,archived,cursor,this);
        }
    }
    // The server-side title index doesn't include all previews, renamed
    // forks or attachment labels. Match exactly what the user can see.
    static final class Scan {
        final Page target;
        final Set<String> ids=new HashSet<>();
        private final Set<String> cursors=new HashSet<>();
        private final String needle;
        Scan(Page page) {
            this.target=page;
            needle=page.query.toLowerCase(Locale.ROOT);
            cursors.add(page.cursor);
        }
        boolean include(String id,String title) {
            return !id.isEmpty() && (needle.isEmpty() || title.toLowerCase(Locale.ROOT).contains(needle)
                    || id.toLowerCase(Locale.ROOT).contains(needle)) && ids.add(id);
        }
        boolean advance(String cursor) {
            // Bound each request. An unusually sparse search can continue
            // with Next without keeping the whole project list in memory.
            return !needle.isEmpty() && ids.size()<24 && cursors.size()<8 &&
                target.after(cursor)!=null && cursors.add(cursor);
        }
        String next(String cursor) {return cursors.contains(cursor)?"":cursor;}
    }
    private final Set<String> ids=new HashSet<>();
    private int request=-1;
    private Page requested;
    private Page page=new Page("",false);
    private Page next;
    private boolean failed;
    private int revision;

    Page page(){return page;}
    int revision(){return revision;}
    boolean hasNext(){return next!=null;}
    boolean loading(){return request>=0;}
    boolean failed(){return failed;}
    boolean current(int rev){return revision==rev && !loading();}
    boolean accepts(int id){return id>=0 && request==id;}
    boolean contains(String id,boolean archived) {
        return page.archived==archived && !id.isEmpty() && ids.contains(id);
    }
    Page move(int direction) {
        if(direction==1)return next;
        if(direction==-1)return page.previous;
        return direction==0?page:null;
    }
    void reset() {
        page=new Page("",false);
        ids.clear();
        next=requested=null;
        request=-1;
        failed=false;
        revision++;
    }
    void start(int id,Page destination) {
        request=id;
        requested=destination;
        failed=false;
    }
    boolean finish(int id,Collection<String> shown,String cursor) {
        if(!accepts(id))return false;
        ids.clear();
        ids.addAll(shown);
        page=requested;
        next=page.after(cursor);
        request=-1;
        requested=null;
        revision++;
        return true;
    }
    void fail(int id) {
        if(!accepts(id))return;
        request=-1;
        requested=null;
        failed=true;
        revision++;
    }
}
