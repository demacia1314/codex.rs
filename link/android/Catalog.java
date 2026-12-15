package icu.demacia1314.codex;

import java.io.*;
import java.util.*;
import org.json.*;
import static icu.demacia1314.codex.CoreProcess.obj;

/** A sheet only receives public summaries and single-use opaque operation IDs.
 * Core paths, config layers, auth URLs and tokens stay on the native side. */
final class Catalog {
    private final Map<String,JSONObject> choices=new HashMap<>();
    private final Map<String,GitHubMarket> repositories=new HashMap<>();
    private final Map<String,JSONObject> servers=new LinkedHashMap<>();
    private final Set<String> reserved=new HashSet<>();
    private String scope="", tab="", version="";
    private final File home;
    private File work;
    Catalog(File base){home=base;}
    private JSONArray active;
    private final Set<String> cursors=new HashSet<>();
    // Listing keys survive a read-only round-trip. Mutation keys are single use
    // and are invalidated on the next detail, list, query or thread transition.
    private final Set<String> listingKeys=new HashSet<>();
    private JSONObject requested, listing;
    private String term="", range="global";
    private final List<String> pages=new ArrayList<>();
    private int page;
    private static final int PAGE_SIZE=40;
    private boolean remote(){return "market".equals(tab);}

    String thread(){return scope;}
    private String repositoryKey(GitHubMarket repo) throws JSONException {
        String key=register("github",obj());
        repositories.put(key,repo);
        return key;
    }
    GitHubMarket repository(String expected,String key){
        return scope.equals(expected) && "plugins".equals(tab) && listing!=null && listingKeys.contains(key)
            && choices.containsKey(key)?repositories.get(key):null;
    }
    boolean acceptArchive(String expected,String key,String name) throws JSONException {
        return acceptArchive(expected,key,name,null);
    }
    boolean acceptArchive(String expected,String key,String name,GitHubMarket repo) throws JSONException {
        if(!scope.equals(expected) || !"plugins".equals(tab) || listing==null || !listingKeys.contains(key))return false;
        JSONObject choice=choices.get(key);
        if(repo==null){
            if(choice==null || !"importArchive".equals(choice.optString("method")))return false;
        }else{
            GitHubMarket target=repository(expected,key);
            if(target==null || target.updating()!=repo.updating() ||
                (repo.updating() && (target!=repo || !repo.name.equals(name))) ||
                repo.repo.isEmpty() || !repo.repo.equals(GitHubMarket.parse(repo.repo)))return false;
        }
        if(repo==null || !repo.updating()){
            JSONArray markets=listing.getJSONArray("marketplaces");
            for(int i=0;i<markets.length();i++)
                if(name.equalsIgnoreCase(markets.getJSONObject(i).optString("name")))return false;
        }
        choices.clear();listingKeys.clear();requested=null;
        return true;
    }
    private static JSONObject rpc(String method,JSONObject params) throws JSONException {
        return obj("method",method,"params",params);
    }
    private String register(String method,JSONObject params) throws JSONException {
        String key=UUID.randomUUID().toString();
        choices.put(key,rpc(method,params));
        return key;
    }
    JSONObject select(String key,String thread) throws JSONException {
        if(!scope.equals(thread)) return null;
        JSONObject op=choices.get(key);
        if(op==null)return null;
        if("plugin/read".equals(op.optString("method"))){
            choices.keySet().retainAll(listingKeys);
            requested=op;
            return op;
        }
        requested=null;
        choices.clear();listingKeys.clear();
        if("pluginPage".equals(op.optString("method"))){
            page=op.getJSONObject("params").getInt("index");
            if(remote() && !term.isEmpty())return searchPage();
            return listing==null?null:plugins(listing);
        }
        return op;
    }
    private JSONObject screen(String type) throws JSONException {
        return obj("type",type,"thread",scope,"tab",tab);
    }
    private JSONObject items(JSONArray items) throws JSONException {
        return screen("catalog").put("items",items);
    }
    static boolean handles(String method) {
        return method.startsWith("skills/") || method.startsWith("plugin/") || method.startsWith("marketplace/")
            || "mcpServerStatus/list".equals(method) || "config/read".equals(method)
            || "config/value/write".equals(method) || "config/mcpServer/reload".equals(method);
    }

    JSONObject query(String section,String thread,File folder) throws JSONException {
        scope=thread; tab=section; work=folder;repositories.clear();
        choices.clear();listingKeys.clear();listing=null;requested=null;
        term="";range="global";page=0;pages.clear();
        JSONObject params=obj("cwds",new JSONArray().put(folder.getPath()));
        switch(section){
            case "mcp":case "plugins":case "market":case "installed":
                return rpc("config/read",obj("includeLayers",true,"cwd",work.getPath()));
            case "skills":
                return rpc("skills/list",params.put("forceReload",true));
            default:return null;
        }
    }
    private static String clean(String text,int max) {
        String s=text.replaceAll("[\\p{Cntrl}\\u202A-\\u202E\\u2066-\\u2069]"," ").trim();
        return s.substring(0,s.offsetByCodePoints(0,Math.min(max,s.codePointCount(0,s.length()))));
    }
    private static int count(JSONObject value,String key) {
        JSONArray data=value.optJSONArray(key);
        return data==null?0:data.length();
    }
    private JSONObject skills(JSONObject reply) throws JSONException {
        JSONArray rows=new JSONArray(),data=reply.getJSONArray("data");
        for(int i=0;i<data.length();i++){
            JSONArray skills=data.getJSONObject(i).getJSONArray("skills");
            for(int j=0;j<skills.length() && rows.length()<200;j++){
                JSONObject skill=skills.getJSONObject(j);
                boolean enabled=skill.optBoolean("enabled");
                String key=register("skills/config/write",obj("path",skill.getString("path"),"enabled",!enabled));
                rows.put(obj("name",clean(skill.optString("name"),100),"on",enabled,"key",key,
                    "description",clean(skill.optString("description",""),220)));
            }
        }
        return items(rows);
    }

    // The UI can choose only a search or page offered by the current directory.
    // Keep configured paths and opaque search cursors on this side of the bridge.
    JSONObject search(String thread,String key,String value,String kind) throws JSONException {
        if(!scope.equals(thread) || !listingKeys.contains(key)) return null;
        JSONObject op=choices.get(key);
        if(op==null || !"searchPlugins".equals(op.optString("method"))) return null;
        if(!Arrays.asList("global","workspace","personal").contains(kind))return null;
        choices.clear();listingKeys.clear();requested=null;
        term=clean(value,100);range=kind;page=0;pages.clear();
        if(!remote() || term.isEmpty())return listing==null?null:plugins(listing);
        pages.add("");
        return searchPage();
    }
    private JSONObject searchPage() throws JSONException {
        String cursor=pages.get(page);
        JSONObject params=obj("cwds",new JSONArray().put(work.getPath()),"scope",range,
            "searchTerm",term,"limit",PAGE_SIZE);
        if(!cursor.isEmpty())params.put("cursor",cursor);
        return rpc("plugin/search",params);
    }
    private JSONObject directory(JSONArray rows,boolean more) throws JSONException {
        JSONObject result=items(rows).put("query",term).put("range",range).put("page",page+1)
            .put("search",register("searchPlugins",obj()));
        if(more)result.put("more",register("pluginPage",obj("index",page+1)));
        if(page>0)result.put("previous",register("pluginPage",obj("index",page-1)));
        return result;
    }
    private JSONObject remember(JSONObject result){
        listingKeys.clear();listingKeys.addAll(choices.keySet());
        return result;
    }
    private static boolean allowed(JSONObject summary) {
        return !"NOT_AVAILABLE".equals(summary.optString("installPolicy"))
            && !"DISABLED_BY_ADMIN".equals(summary.optString("availability")) && summary.isNull("disabledReason")
            && !summary.optBoolean("mustShowInstallationInterstitial");
    }
    private void pluginRow(JSONArray rows,JSONObject plugin,String source,String path) throws JSONException {
        String name=plugin.getString("name");
        if(name.isEmpty() || source.isEmpty() && path.isEmpty())return;
        JSONObject params=obj("pluginName",name,path.isEmpty()?"remoteMarketplaceName":"marketplacePath",
            path.isEmpty()?source:path);
        String key=register("plugin/read",params);
        choices.get(key).put("pluginId",plugin.getString("id")).put("source",source).put("permitted",allowed(plugin));
        rows.put(obj("name",clean(name,100),"source",clean(source,80),"key",key,"allowed",allowed(plugin),
            "installed",plugin.optBoolean("installed"),"on",plugin.optBoolean("enabled")));
    }
    private JSONObject results(JSONObject reply) throws JSONException {
        if(!remote() || term.isEmpty() || pages.isEmpty())throw new JSONException("Missing search");
        JSONArray data=reply.getJSONArray("data"),rows=new JSONArray();
        for(int i=0;i<data.length() && i<PAGE_SIZE;i++){
            JSONObject match=data.getJSONObject(i);
            pluginRow(rows,match.getJSONObject("plugin"),match.getString("marketplaceName"),
                match.isNull("marketplacePath")?"":match.getString("marketplacePath"));
        }
        while(pages.size()>page+1)pages.remove(pages.size()-1);
        String next=reply.isNull("nextCursor")?"":reply.optString("nextCursor");
        boolean more=!next.isEmpty() && next.length()<=4096 && !pages.contains(next) && pages.size()<100;
        if(more)pages.add(next);
        return remember(directory(rows,more));
    }
    private JSONObject plugins(JSONObject reply) throws JSONException {
        repositories.clear();
        JSONArray rows=new JSONArray(),markets=reply.getJSONArray("marketplaces"),sources=new JSONArray();
        boolean local="plugins".equals(tab),offline=false,project=false;
        int matched=0;
        String needle=term.toLowerCase(Locale.ROOT);
        for(int i=0;i<markets.length();i++){
            JSONObject market=markets.getJSONObject(i);
            String source=market.optString("name"), path=market.isNull("path")?"":market.getString("path");
            if(local && path.isEmpty())continue;
            if(local && OfflineCatalog.NAME.equals(source))offline=true;
            if(local)try {
                if(new File(path).getCanonicalPath().startsWith(work.getCanonicalPath()+File.separator))project=true;
            }catch(IOException ignored){}
            JSONArray list=market.getJSONArray("plugins");
            for(int j=0;j<list.length();j++){
                JSONObject plugin=list.getJSONObject(j);
                if(!needle.isEmpty() && !(plugin.getString("name")+" "+source).toLowerCase(Locale.ROOT).contains(needle))continue;
                if(matched++/PAGE_SIZE==page)pluginRow(rows,plugin,source,path);
            }
            if(local && ServiceAddress.name(source)){
                String remove=register("marketplace/remove",obj("marketplaceName",source));
                JSONObject controls=obj("name",source,"remove",remove);
                if(home!=null && MarketZip.managed(home,path)!=null){
                    controls.put("archive",true);
                    choices.get(remove).put("removeAfter",path);
                    GitHubMarket repo=GitHubMarket.existing(home,path,source);
                    if(repo!=null)controls.put("repo",repo.repo).put("github",repositoryKey(repo));
                }else if(OfflineCatalog.NAME.equals(source))controls.put("refresh",register("offlineMarket",obj("refresh",true)));
                else controls.put("refresh",register("marketplace/upgrade",obj("marketplaceName",source)));
                sources.put(controls);
            }
        }
        JSONObject result=directory(rows,matched>(page+1)*PAGE_SIZE).put("sources",sources)
            .put("partial",count(reply,"marketplaceLoadErrors")>0);
        if(local){
            result.put("archive",register("importArchive",obj()));
            result.put("github",repositoryKey(new GitHubMarket("")));
            if(!offline)result.put("pack",register("offlineMarket",obj()));
            File manifest=new File(work,".agents/plugins/marketplace.json");
            try {
                if(!project && manifest.isFile() && manifest.getCanonicalPath().startsWith(work.getCanonicalPath()+File.separator))
                    result.put("add",register("marketplace/add",obj("source",work.getPath())));
            } catch(IOException ignored){}
        }
        return remember(result);
    }
    private JSONObject plugin(JSONObject reply) throws JSONException {
        JSONObject info=reply.getJSONObject("plugin"),summary=info.getJSONObject("summary");
        String id=summary.getString("id"), name=summary.getString("name");
        boolean on=summary.optBoolean("enabled"),installed=summary.optBoolean("installed");
        JSONObject expected=requested;
        requested=null;
        if(expected==null || !id.equals(expected.getString("pluginId"))
                || !expected.getString("source").equals(info.getString("marketplaceName")))throw new JSONException("Wrong plugin");
        JSONObject route=expected.getJSONObject("params");
        if(!name.equals(route.getString("pluginName")))throw new JSONException("Wrong plugin");
        if(route.has("marketplacePath") && !route.getString("marketplacePath").equals(info.getString("marketplacePath")))
            throw new JSONException("Wrong local marketplace");
        boolean allowed=expected.getBoolean("permitted") && allowed(summary);
        JSONObject page=screen("plugin").put("name",clean(name,100)).put("source",clean(info.optString("marketplaceName"),80))
            .put("skills",count(info,"skills")).put("hooks",count(info,"hooks")).put("servers",count(info,"mcpServers"))
            .put("apps",count(info,"apps")).put("scheduled",count(info,"scheduledTasks"))
            .put("description",clean(info.isNull("description")?"":info.optString("description"),320))
            .put("version",clean(summary.isNull("version")?"":summary.optString("version"),50))
            .put("installed",installed).put("on",on).put("allowed",allowed);
        if(installed){
            page.put("remove",register("plugin/uninstall",obj("pluginId",id)));
            if(allowed && !version.isEmpty() && id.matches("[A-Za-z0-9_-]+@[A-Za-z0-9_-]+"))
                page.put("toggle",register("config/value/write",obj("keyPath","plugins."+id+".enabled","value",!on,"mergeStrategy","upsert","expectedVersion",version)));
        }else if(allowed) {
            page.put("install",register("plugin/install",route));
        }
        return page;
    }

    private JSONObject status(String cursor) throws JSONException {
        JSONObject params=obj("threadId",scope,"detail","toolsAndAuthOnly","limit",80);
        if(cursor!=null) params.put("cursor",cursor);
        return rpc("mcpServerStatus/list",params);
    }

    private JSONObject configuration(JSONObject result) throws JSONException {
        JSONArray layers=result.getJSONArray("layers");
        version=""; servers.clear();reserved.clear();cursors.clear();active=new JSONArray();
        for(int i=0;i<layers.length();i++){
            JSONObject layer=layers.getJSONObject(i);
            boolean user="user".equals(layer.getJSONObject("name").optString("type"));
            if(user) version=layer.optString("version");
            JSONObject data=layer.optJSONObject("config");
            if(data!=null) data=data.optJSONObject("mcp_servers");
            if(data==null) continue;
            for(Iterator<String> it=data.keys();it.hasNext();){
                String name=it.next();reserved.add(name);
                if(!user || !ServiceAddress.name(name))continue;
                JSONObject server=data.optJSONObject(name);
                if(server==null || ServiceAddress.authority(server.optString("url")).isEmpty())continue;
                // Keep only the fields needed by the controls. Never copy headers or secrets.
                servers.put(name,obj("url",server.optString("url"),"enabled",server.optBoolean("enabled",true)));
            }
        }
        if(!"mcp".equals(tab)){
            active=null;
            JSONObject params=obj("cwds",new JSONArray().put(work.getPath()));
            if("installed".equals(tab))return rpc("plugin/installed",params);
            JSONArray kinds=new JSONArray();
            if(remote()) kinds.put("vertical").put("workspace-directory").put("shared-with-me").put("created-by-me-remote");
            else kinds.put("local");
            return rpc("plugin/list",params.put("marketplaceKinds",kinds));
        }
        return status(null);
    }
    private JSONObject writeServer(String path,Object value,String merge) throws JSONException {
        if(version.isEmpty()) throw new JSONException("No writable layer");
        return obj("keyPath","mcp_servers."+path,"value",value,"mergeStrategy",merge,"expectedVersion",version);
    }
    JSONObject add(String thread,String name,String address) throws JSONException {
        if(!"mcp".equals(tab) || !scope.equals(thread) || version.isEmpty() || !ServiceAddress.name(name)
                || reserved.contains(name) || ServiceAddress.authority(address).isEmpty()) return null;
        choices.clear();
        return rpc("config/value/write",writeServer(name,obj("url",address,"default_tools_approval_mode","prompt",
            "startup_timeout_sec",12,"tool_timeout_sec",60),"upsert"));
    }
    String serverHost(String name) {
        JSONObject server=servers.get(name);
        return server==null?"":ServiceAddress.authority(server.optString("url"));
    }
    private JSONObject server(String name,JSONObject state) throws JSONException {
        String host=serverHost(name);
        JSONObject conf=servers.get(name);
        boolean managed=conf!=null && !version.isEmpty() && (state==null ||
            state.isNull("pluginId") && (state.isNull("httpUrl") || conf.getString("url").equals(state.optString("httpUrl"))));
        boolean enabled=conf==null || conf.optBoolean("enabled",true);
        String auth=state==null?"unknown":state.optString("authStatus","unknown");
        JSONObject tools=state==null?null:state.optJSONObject("tools");
        JSONArray list=new JSONArray();
        if(tools!=null) for(Iterator<String> it=tools.keys();it.hasNext() && list.length()<100;) list.put(clean(it.next(),104));
        JSONObject row=obj("name",clean(name,90),"host",host,"on",enabled,"auth",auth,
            "ready",enabled && state!=null && state.isNull("toolsError") && !"notLoggedIn".equals(auth),
            "tools",tools==null?0:tools.length(),"names",list);
        if(managed){
            row.put("toggle",register("config/value/write",writeServer(name+".enabled",!enabled,"upsert")));
            if(enabled && "notLoggedIn".equals(auth)) row.put("login",register("mcpServer/oauth/login",
                obj("name",name,"timeoutSecs",100)));
            row.put("remove",register("removeServer",obj("name",name)));
            if("oAuth".equals(auth))row.put("logout",register("logoutServer",obj("name",name)));
        }
        return row;
    }
    JSONObject remove(String name) throws JSONException {
        if(!servers.containsKey(name)) return null;
        return rpc("config/value/write",writeServer(name,JSONObject.NULL,"replace"));
    }
    private JSONObject mcp(JSONObject reply) throws JSONException {
        JSONArray data=reply.getJSONArray("data");
        for(int i=0;i<data.length() && active.length()<240;i++) active.put(data.getJSONObject(i));
        String cursor=reply.isNull("nextCursor")?"":reply.optString("nextCursor");
        if(!cursor.isEmpty() && active.length()<240 && cursors.size()<5 && cursors.add(cursor))return status(cursor);
        JSONArray rows=new JSONArray();
        Set<String> seen=new HashSet<>();
        for(int i=0;i<active.length();i++){
            JSONObject item=active.getJSONObject(i);
            String name=item.getString("name");
            if(seen.add(name))rows.put(server(name,item));
        }
        active=null;
        for(String name:servers.keySet()) if(seen.add(name))rows.put(server(name,null));
        return items(rows).put("canAdd",!version.isEmpty());
    }
    JSONObject result(String method,JSONObject r) throws JSONException {
        switch(method){
            case "skills/list":return skills(r);
            case "plugin/list":case "plugin/installed":
                listing=r;
                return plugins(r);
            case "plugin/search":return results(r);
            case "plugin/read":return plugin(r);
            case "config/read":return configuration(r);
            case "mcpServerStatus/list":return mcp(r);
            case "config/value/write":
                if(!"ok".equals(r.optString("status"))) throw new JSONException("Overridden");
                return rpc("config/mcpServer/reload",obj());
            case "plugin/install":case "plugin/uninstall":
                return rpc("config/mcpServer/reload",obj());
            default:return screen("catalogChanged");
        }
    }
}
