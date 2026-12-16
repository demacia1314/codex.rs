package icu.demacia1314.codex;

import java.net.URI;
import java.util.*;

/** In-memory routes and device-local provider settings. The Core actor owns all mutations. */
final class ModelPool {
    static final String DEFAULT = "https://api.openai.com/v1";
    static boolean validModel(String model){
        return model.isEmpty() || (model.matches("[A-Za-z0-9][A-Za-z0-9._:/@+-]{0,143}")
            && !model.contains("//") && !model.contains(".."));
    }
    // Non-secret provider metadata for a round trip between native apps.
    // Profiles for different credentials of one imported service share it.
    static final class Origin {
        final String name, mappings;
        final int weight;
        final boolean enabled;
        Origin(String name,String mappings,int weight,boolean enabled){
            this.name=name;
            this.mappings=mappings;
            this.weight=weight;
            this.enabled=enabled;
        }
    }
    static final class Profile {
        final Origin source;
        boolean automatic(){return source==null || source.enabled;}
        final String id=UUID.randomUUID().toString();
        final String base, secret, label, model;
        final boolean chat;
        final Set<String> choices;
        Profile(String url,String key){this(url,key,false,"");}
        Profile(String url,String key,boolean completions,String override) {
            this(url,key,completions,override,Collections.emptySet());
        }
        Profile(String url,String key,boolean completions,String override,Set<String> allowed) {
            this(url,key,completions,override,allowed,null);
        }
        Profile(String url,String key,boolean completions,String override,Set<String> allowed,Origin metadata) {
            source=metadata;
            URI uri=URI.create(url.trim());
            model=override.trim();
            if(!validModel(model))throw new IllegalArgumentException();
            LinkedHashSet<String> list=new LinkedHashSet<>();
            if(!model.isEmpty())list.add(model);
            for(String name:allowed){
                if(name.isEmpty() || !validModel(name))throw new IllegalArgumentException();
                list.add(name);
            }
            if(list.size()>256 || (!list.isEmpty() && model.isEmpty()))throw new IllegalArgumentException();
            choices=Collections.unmodifiableSet(list);
            chat=completions;
            String path=uri.getRawPath();
            String host=uri.getHost();
            if (!"https".equals(uri.getScheme()) || host==null || !host.contains(".") ||
                host.length()>120 || host.endsWith(".") || uri.getRawUserInfo()!=null ||
                uri.getPort()==0 || uri.getPort()>65535 || uri.getRawQuery()!=null ||
                uri.getRawFragment()!=null || path==null || path.length()>96 ||
                !path.matches("(/[a-zA-Z0-9_-]+)*/?") || !key.matches("[!-~]{8,512}"))
                throw new IllegalArgumentException();
            String origin=host.toLowerCase(Locale.ROOT);
            if (uri.getPort()!=-1 && uri.getPort()!=443) origin+=":"+uri.getPort();
            if(path.endsWith("/")) path=path.substring(0,path.length()-1);
            if(path.endsWith("/chat/completions") || path.endsWith("/responses") || path.endsWith("/audio/transcriptions"))
                throw new IllegalArgumentException();
            if(path.isEmpty()) path="/v1";
            label=origin+path;
            base="https://"+label;
            secret=key;
        }
        boolean matches(Profile other){
            return base.equals(other.base) && secret.equals(other.secret) && chat==other.chat
                && model.equals(other.model) && choices.equals(other.choices);
        }
        boolean supports(String choice){return choices.isEmpty() || choices.contains(choice);}
        String summary(){
            return label+(chat?"  ·  Chat":"")+(model.isEmpty()?"":"  ·  "+model);
        }
    }
    private final List<Profile> profiles=new ArrayList<>();
    private final Map<String,Profile> bound=new HashMap<>();
    private Profile selected;
    private boolean rotate;
    private int next;
    List<Profile> list() {return new ArrayList<>(profiles);}
    // The same host may use different keys for different projects. Use the
    // number from the picker, never part of the key, to identify duplicates.
    String transcriptionLabel(Profile voice){
        if(voice==null)return "";
        for(Profile other:profiles)if(other!=voice && other.label.equals(voice.label)){
            int index=profiles.indexOf(voice);
            return "#"+(index<0?profiles.size()+1:index+1)+"  ·  "+voice.label;
        }
        return voice.label;
    }
    Profile selected(){return selected;}
    void restoreSelection(Profile profile,boolean rotating){
        selected=profile;
        rotate(rotating);
    }
    ModelPool copy(){
        ModelPool p=new ModelPool();
        p.profiles.addAll(profiles);
        p.bound.putAll(bound);
        p.selected=selected;p.rotate=rotate;p.next=next;
        return p;
    }
    boolean rotation() {return rotate;}
    void rotate(boolean value) {
        rotate=value && profiles.stream().filter(Profile::automatic).limit(2).count()>1;
        next=(profiles.indexOf(selected)+1)%Math.max(1,profiles.size());
    }
    static final int LIMIT=256;
    // Validate and merge into temporary storage first. A different server
    // must never inherit a conversation just because its name is similar.
    int merge(List<Profile> incoming,boolean replace,String blank){
        if(incoming.isEmpty())throw new IllegalArgumentException();
        List<Profile> next=replace?new ArrayList<>():list();
        int before=next.size();
        for(Profile p:incoming){
            if(next.stream().noneMatch(p::matches)) next.add(p);
            if(next.size()>LIMIT)throw new IllegalStateException();
        }
        if(replace)clear();
        profiles.clear();profiles.addAll(next);
        if(selected==null)selected=profiles.stream().filter(Profile::automatic).findFirst().orElse(null);
        if(!blank.isEmpty() && selected!=null && !bound.containsKey(blank))bound.put(blank,selected);
        rotate(rotate);
        return next.size()-before;
    }
    void select(Profile profile,String thread) {
        if (!profiles.contains(profile)) {
            if(profiles.size()>=LIMIT) throw new IllegalArgumentException();
            profiles.add(profile);
        }
        selected=profile;
        bound.put(thread,profile);
        rotate(rotate);
    }
    Profile resume(String thread,boolean fresh) {
        Profile route=bound.get(thread);
        if (route==null && fresh) {
            if(rotate) {
                for(int i=0;i<profiles.size();i++) {
                    Profile candidate=profiles.get(next);
                    next=(next+1)%profiles.size();
                    if(candidate.automatic()){route=candidate;break;}
                }
            } else route=selected;
            if(route!=null) bound.put(thread,route);
        }
        // Never silently send a restored conversation to an unbound host.
        return route;
    }
    // Core may not have materialized a completely empty thread on disk.
    // Moving its in-memory binding must never advance provider rotation.
    boolean moveBlank(String oldId,String newId) {
        if(oldId.isEmpty() || newId.isEmpty() || bound.containsKey(newId))return false;
        Profile profile=bound.remove(oldId);
        if(profile!=null)bound.put(newId,profile);
        return true;
    }
    void forget(String thread){bound.remove(thread);}
    void remove(Profile profile) {
        profiles.remove(profile);
        bound.values().removeAll(Collections.singleton(profile));
        if(selected==profile) selected=null;
        rotate(rotate);
    }
    void clear() {
        profiles.clear();bound.clear();selected=null;rotate(false);
    }
}
