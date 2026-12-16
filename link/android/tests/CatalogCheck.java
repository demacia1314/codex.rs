package icu.demacia1314.codex;

import java.io.*;
import java.net.*;
import java.nio.file.*;
import java.util.zip.*;
import java.nio.charset.StandardCharsets;
import org.json.*;
import static icu.demacia1314.codex.CoreProcess.obj;

/** Android runtime test using private temporary files. No account or external network access. */
public final class CatalogCheck {
    private static final Catalog catalog=new Catalog(null);
    private static final String dir="/data/local/tmp/qa-marketplace", scope="thread-A";
    static void check(boolean ok){if(!ok)throw new AssertionError();}
    static JSONObject query(String tab)throws Exception {
        catalog.query(tab,scope,new File(dir));
        JSONObject layer=obj("name",obj("type","user"),"version","revision");
        return catalog.result("config/read",obj("layers",new JSONArray().put(layer)));
    }
    static JSONObject summary(String name)throws Exception{
        return obj("name",name,"id",name+"@tools","enabled",true,"installed",false,"installPolicy","AVAILABLE");
    }
    static JSONObject details(String name,boolean local) throws Exception {
        JSONObject d=obj("summary",summary(name),"marketplaceName","tools");
        if(local)d.put("marketplacePath",dir);
        return obj("plugin",d);
    }
    static JSONObject select(JSONObject item,String command)throws Exception{
        return catalog.select(item.getString(command),scope);
    }
    static JSONObject row(JSONObject list,int index)throws Exception{
        return list.getJSONArray("items").getJSONObject(index);
    }
    static JSONObject list(boolean local,int count)throws Exception{
        JSONArray plugins=new JSONArray();
        for(int i=0;i<count;i++)plugins.put(summary("demo-"+i));
        JSONObject s=obj("name","tools","plugins",plugins);
        if(local)s.put("path",dir);
        return obj("marketplaces",new JSONArray().put(s));
    }
    static byte[] archive(String rel, String extra, boolean duplicate) throws Exception {
        return archive(rel,extra,duplicate,"legacy");
    }
    static byte[] archive(String rel, String extra, boolean duplicate,String format) throws Exception {
        JSONArray plugins=new JSONArray().put(obj("name","one","source",obj("source","local","path",rel)));
        if(duplicate)plugins.put(plugins.get(0));
        if(format.startsWith("mixed")){
            if("mixedOnly".equals(format))plugins=new JSONArray();
            else plugins.getJSONObject(0).put("policy",obj("installation","DISABLED_BY_ADMIN"));
            plugins.put(obj("name","mixedDuplicate".equals(format)?"ONE":"two",
                "source",obj("source","url","url","https://example.invalid/2.git")));
            plugins.put(obj("name","three","source",obj("source","mixedUnknown".equals(format)?"other":"git-subdir",
                "url","https://example.invalid/3.git","path","plugin")));
        }
        ByteArrayOutputStream bytes=new ByteArrayOutputStream();
        try(ZipOutputStream zip=new ZipOutputStream(bytes)){
            if("revision".equals(format))zip.setComment(revision('a'));
            zip.putNextEntry(new ZipEntry("folder/.agents/plugins/marketplace.json"));
            zip.write(obj("name","zipped","plugins",plugins).toString().getBytes(StandardCharsets.UTF_8));
            if(!"portable".equals(format)){
                zip.putNextEntry(new ZipEntry("folder/plugins/one/.codex-plugin/plugin.json"));
                zip.write(obj("name","one").toString().getBytes(StandardCharsets.UTF_8));
            }
            if(!"legacy".equals(format)){
                zip.putNextEntry(new ZipEntry("folder/plugins/one/plugin.json"));
                String schema="https://agent-plugins.org/schemas/"+(format.equals("future")?"9.0.0":"1.0.0")+"/plugin.schema.json";
                zip.write(obj("name",format.equals("conflict")?"wrong":"one","$schema",schema).toString().getBytes(StandardCharsets.UTF_8));
            }
            if(extra!=null){
                zip.putNextEntry(new ZipEntry(extra));
                if(extra.endsWith("huge")) for(int i=0;i<769;i++)zip.write(new byte[32768]);
                else zip.write(65);
            }
        }
        return bytes.toByteArray();
    }
    static MarketZip read(File cache,InputStream input) throws Exception {
        return read(cache,input,null);
    }
    static MarketZip read(File cache,InputStream input,String revision) throws Exception {
        return read(cache,input,revision,-1,null);
    }
    static MarketZip read(File cache,InputStream input,String revision,long expected,MarketZip.Progress progress) throws Exception {
        MarketZip bundle=MarketZip.preview(cache,input,revision,expected,progress);
        try {
            bundle.prepare(progress);
            return bundle;
        }catch(Exception failed){bundle.close();throw failed;}
    }

    static void reject(File cache,byte[] bytes)throws Exception{
        try(MarketZip bad=read(cache,new ByteArrayInputStream(bytes))){
            throw new AssertionError("Accepted invalid package "+bad.name);
        }catch(IOException|JSONException|IllegalArgumentException expected){}
        check(cache.list().length==0);
    }
    private static void remove(File home,String path,File cache)throws Exception{
        MarketZip.remove(home,path,cache);
        for(int i=0;i<300 && cache.list().length>0;i++)Thread.sleep(25);
        check(cache.list().length==0);
    }
    static void checkArchive()throws Exception{
        Path base=Files.createTempDirectory(Paths.get("/data/local/tmp"),"catalog-test-");
        File cache=base.resolve("cache").toFile();check(cache.mkdir());
        byte[] good=archive("./plugins/one",null,false);
        try(MarketZip portable=read(cache,new ByteArrayInputStream(archive("plugins/one",null,false,"portable")))){
            check(portable.plugins.size()==1 && portable.plugins.get(0).equals("one"));
        }
        reject(cache,archive("plugins/one",null,false,"conflict"));
        reject(cache,archive("plugins/one",null,false,"future"));
        reject(cache,archive("../plugins/one",null,false));
        reject(cache,archive("plugins/one","../unsafe",false));
        reject(cache,archive("plugins/one","/unsafe",false));
        reject(cache,archive("plugins/one","huge",false));
        reject(cache,archive("plugins/one",null,true));
        reject(cache,java.util.Arrays.copyOf(good,good.length/2));
        for(String format:new String[]{"mixedOnly","mixedDuplicate","mixedUnknown"})
            reject(cache,archive("./plugins/one",null,false,format));
        reject(cache,archive("./plugins/one","folder/unlisted/../bad",false,"mixed"));
        reject(cache,archive("./plugins/one","folder/unlisted/.agents/plugins/marketplace.json",false,"mixed"));
        byte[] mixed=archive("./plugins/one","folder/unlisted/secret",false,"mixed");
        for(String revision:new String[]{null,revision('a')}){
            try(MarketZip partial=read(cache,new ByteArrayInputStream(mixed),revision)){
                check(partial.plugins.size()==1 && partial.plugins.get(0).equals("one"));
                check(partial.skipped.size()==2 && partial.skipped.get(1).equals("three"));
                JSONObject data=MarketZip.manifest(partial.source.resolve(MarketZip.MANIFEST));
                check(!data.toString().contains("example.invalid") && data.getJSONArray("plugins").length()==1);
                check(data.getJSONArray("plugins").getJSONObject(0).getJSONObject("policy")
                    .getString("installation").equals("DISABLED_BY_ADMIN"));
                check(!Files.exists(partial.source.resolve("unlisted")));
            }
        }
        try(MarketZip bad=read(cache,new ByteArrayInputStream(mixed),revision('b'),mixed.length-1,null)){
            throw new AssertionError("Incorrect transfer size "+bad.name);
        }catch(IOException expected){}
        try(MarketZip bad=read(cache,new ByteArrayInputStream(mixed),revision('a'),mixed.length,
            (unpacking,done,total)->{if(unpacking && done==1)Thread.currentThread().interrupt();})){
            throw new AssertionError("Interrupted transfer "+bad.name);
        }catch(IOException expected){}
        finally{Thread.interrupted();}
        check(cache.list().length==0);
        byte[] lazy=archive("./plugins/one","folder/plugins/one/asset",false,"mixed");
        try(MarketZip bundle=MarketZip.preview(cache,new ByteArrayInputStream(lazy),revision('c'),lazy.length,null)){
            check(!Files.exists(bundle.source.resolve("plugins/one/asset")));
            try{bundle.activate(base.toFile());throw new AssertionError("Activated a partial preview");}
            catch(IOException expected){}
            try{new GitHubMarket("team/one").apply(base.toFile(),bundle,revision('c'));throw new AssertionError();}
            catch(IOException expected){}
            bundle.prepare(null);
            check(Files.size(bundle.source.resolve("plugins/one/asset"))==1);
        }
        try(MarketZip bundle=MarketZip.preview(cache,new ByteArrayInputStream(lazy),revision('c'),lazy.length,null)){
            check(!Files.exists(bundle.source.resolve("plugins/one/asset")));
        }
        check(cache.list().length==0);
        for(int repeat=0;repeat<36;repeat++){
            try(MarketZip bundle=MarketZip.preview(cache,new ByteArrayInputStream(lazy),null,-1,null)){
                check(!Files.exists(bundle.source.resolve("plugins/one/asset")));
                if(repeat%2==0)bundle.prepare(null);
            }
        }
        check(cache.list().length==0);
        byte[] annotated=archive("./plugins/one",null,false,"revision");
        try(MarketZip bad=read(cache,new ByteArrayInputStream(annotated),revision('b'))){
            throw new AssertionError("Wrong GitHub revision "+bad.name);
        }catch(IOException expected){}
        check(cache.list().length==0);
        try(MarketZip current=read(cache,new ByteArrayInputStream(annotated),revision('a'))){
            Path old=Files.createDirectory(cache.toPath().resolve("market-preview-"+java.util.UUID.randomUUID()));
            Files.write(old.resolve(".pocket-preview"),java.util.UUID.randomUUID().toString().getBytes(StandardCharsets.US_ASCII));
            Files.write(old.resolve("source.zip"),good);
            Path keep=Files.createDirectory(cache.toPath().resolve("market-preview-"+java.util.UUID.randomUUID()));
            Files.write(keep.resolve(".pocket-preview"),new byte[36]);
            MarketZip.recover(cache);
            check(!Files.exists(old) && Files.isDirectory(current.source) && Files.exists(keep));
            Files.delete(keep.resolve(".pocket-preview"));Files.delete(keep);
        }
        try(MarketZip cancelled=read(cache,new ByteArrayInputStream(good))){
            check(cancelled.plugins.size()==1 && cancelled.name.equals("zipped"));
        }
        check(cache.list().length==0);
        query("plugins");
        JSONObject page=catalog.result("plugin/list",list(true,3));
        String key=page.getString("archive");
        check(!catalog.acceptArchive(scope,key,"tools"));
        check(!catalog.acceptArchive("other",key,"zipped"));
        check(catalog.acceptArchive(scope,key,"zipped"));
        check(!catalog.acceptArchive(scope,key,"zipped"));
        File source;
        try(MarketZip file=read(cache,new ByteArrayInputStream(good))){
            source=file.activate(base.toFile());
        }
        check(cache.list().length==0 && source.exists());
        remove(base.toFile(),cache.getPath(),cache);check(cache.isDirectory());
        remove(base.toFile(),new File(source,"plugins/one").getPath(),cache);
        check(new File(source,"plugins/one").isDirectory());
        remove(base.toFile(),new File(source,".agents/plugins/marketplace.json").getPath(),cache);
        check(!source.exists());Files.delete(source.getParentFile().toPath());
        Files.delete(cache.toPath());Files.delete(base);
        System.out.println("Package import, mixed sources, cancellation, scope, duplicate, traversal, size, integrity and cleanup passed.");
    }
    private static void repositories()throws Exception {
        String repo="pocket-labs/mini.git-project",key="https://github.com/"+repo+".git";
        check(repo.equals(GitHubMarket.parse(" "+repo+" ")));
        check(repo.equals(GitHubMarket.parse(key+"/")));
        for(String id:new String[]{"http://github.com/o/p","https://github.com@a.example/o/p",
            "https://name@github.com/o/p","me/..","./p","o/test.git.git","o/../p","o/repo?q","./",
            "o/repo#dev","o/r%0atest","o/abc\n","o/p\\q","o/abc.git/other","https://github.com/o/p?key=abcdef"})
            check(GitHubMarket.parse(id).isEmpty());
        String a=revision('a'),b=revision('b'),c=revision('c');
        String direct="https://codeload.github.com/"+repo+"/zip/";
        GitHubMarket source=new GitHubMarket(repo);
        check(source.commit(direct+a).equals(a));
        for(String redirect:new String[]{direct+a+"?x",direct+a+"#x",direct+"HEAD",direct+"../"+a,
            direct.replace("github.com","github.com.invalid")+b,direct.replace(repo,"other/repo")+b,
            direct.replace("https","http")+b,direct+"abc",null}){
            try{source.commit(redirect);throw new AssertionError();}
            catch(IOException expected){}
        }
        Path base=Files.createTempDirectory(Paths.get("/data/local/tmp"),"github-test-");
        File cache=base.resolve("cache").toFile();check(cache.mkdir());
        File home=base.toFile();
        Catalog sample=new Catalog(home);
        sample.query("plugins",scope,cache);
        JSONObject page=sample.result("plugin/list",list(true,3));
        check(sample.repository("wrong",page.getString("github"))==null);
        check(sample.repository(scope,page.getString("archive"))==null);
        check(!sample.acceptArchive(scope,page.getString("github"),"zipped"));
        check(!sample.acceptArchive(scope,page.getString("archive"),"zipped",source));
        check(!sample.acceptArchive(scope,page.getString("github"),"TOOLS",source));
        check(sample.acceptArchive(scope,page.getString("github"),"zipped",source));
        check(!sample.acceptArchive(scope,page.getString("github"),"zipped",source));
        byte[] good=archive("./plugins/one",null,false);
        File directory;
        try(MarketZip bundle=read(cache,new ByteArrayInputStream(good))){
            directory=source.apply(home,bundle,a);
        }
        Path root=directory.toPath(),index=root.resolve(MarketZip.MANIFEST);
        check(Files.isRegularFile(root.resolve("rev-"+a+"/plugins/one/.codex-plugin/plugin.json")));
        check(GitHubMarket.existing(home,index.toString(),"changed")==null);
        check(GitHubMarket.existing(home,cache.toString(),"zipped")==null);
        JSONObject reply=list(true,1);
        reply.getJSONArray("marketplaces").getJSONObject(0).put("name","zipped").put("path",index.toString());
        sample.query("plugins",scope,cache);
        page=sample.result("plugin/list",reply);
        check(!page.toString().contains(root.toString()));
        JSONObject controls=page.getJSONArray("sources").getJSONObject(0);
        check(controls.getString("repo").equals(repo));
        String token=controls.getString("github");
        GitHubMarket update=sample.repository(scope,token);
        check(update.updating() && update.revision.equals(a));
        check(!sample.acceptArchive(scope,token,"zipped",source));
        check(!sample.acceptArchive(scope,token,"other",update));
        check(sample.acceptArchive(scope,token,"zipped",update));
        check(sample.repository(scope,token)==null);
        Path conflict=Files.createDirectory(root.resolve("rev-"+b));
        try(MarketZip bundle=read(cache,new ByteArrayInputStream(good))){
            check(update.added(bundle).isEmpty() && update.removed(bundle).isEmpty());
            try{update.apply(home,bundle,b);throw new AssertionError();}
            catch(IOException expected){}
            check(GitHubMarket.existing(home,index.toString(),"zipped").revision.equals(a));
            check(Files.isDirectory(conflict));Files.delete(conflict);
            check(update.apply(home,bundle,b).equals(directory));
        }
        check(GitHubMarket.existing(home,index.toString(),"zipped").revision.equals(b));
        check(!Files.exists(root.resolve("rev-"+a)));
        try(MarketZip bundle=read(cache,new ByteArrayInputStream(good))){
            try{update.apply(home,bundle,c);throw new AssertionError();}
            catch(IOException expected){}
        }
        check(!Files.exists(root.resolve("rev-"+c)));
        check(MarketZip.manifest(index).getJSONArray("plugins").getJSONObject(0).getJSONObject("source")
            .getString("path").equals("./rev-"+b+"/plugins/one"));
        remove(home,directory.getPath(),cache);
        check(!directory.exists() && cache.list().length==0);
        Files.delete(root.getParent());Files.delete(cache.toPath());Files.delete(base);
        System.out.println("GitHub source, redirect binding, duplicate, preview scope, atomic refresh, conflict, stale version and cleanup passed.");
    }
    private static String revision(char digit){
        char[] digits=new char[40];java.util.Arrays.fill(digits,digit);
        return new String(digits);
    }
    private static void modelChecks()throws Exception {
        ModelCatalog catalog=new ModelCatalog();
        JSONArray legacy=new JSONArray().put("priority");
        JSONArray levels=new JSONArray().put(obj("reasoningEffort","none")).put(obj("reasoningEffort","high"));
        JSONObject a=obj("model","a","supportedReasoningEfforts",levels,"defaultReasoningEffort","high",
            "serviceTiers",new JSONArray().put(obj("id","quick","name","Fast")).put(obj("id","full","name","Ultrafast")));
        JSONObject b=obj("model","b","isDefault",true,"additionalSpeedTiers",legacy);
        JSONObject first=obj("data",new JSONArray().put(a).put(obj("model","hidden","hidden",true)),"nextCursor","more");
        check(catalog.add(first).equals("more"));
        check(catalog.add(obj("data",new JSONArray().put(a).put(b),"nextCursor","more")).isEmpty());
        check(catalog.choices.length()==2 && catalog.preferred.equals("b") && catalog.effort.isEmpty());
        ModelPool.Profile qa=new ModelPool.Profile("https://service.test","fixture-key",true,"custom/one");
        JSONArray selected=catalog.offered(qa);
        check(selected.length()==1 && selected.getJSONObject(0).getString("id").equals("custom/one"));
        check(selected.getJSONObject(0).getJSONArray("levels").length()==0 && !selected.getJSONObject(0).getBoolean("fast"));
        check(catalog.offered(null).length()==2);
        check(catalog.offered(new ModelPool.Profile("https://service.test","fixture-key",false,"a"))
            .getJSONObject(0).getBoolean("ultra"));
        check(catalog.choices.getJSONObject(0).getBoolean("fast") && catalog.choices.getJSONObject(0).getBoolean("ultra"));
        JSONObject auto=catalog.turn("t","a","","",false,new JSONArray());
        check(!auto.has("effort") && auto.isNull("serviceTier") && auto.has("serviceTier"));
        check(auto.getJSONObject("collaborationMode").getJSONObject("settings").isNull("reasoning_effort"));
        JSONObject plan=catalog.turn("t","a","none","fast",true,new JSONArray());
        check(plan.getString("serviceTier").equals("quick") && plan.getString("effort").equals("none"));
        check(plan.getJSONObject("collaborationMode").getJSONObject("settings").getString("reasoning_effort").equals("none"));
        check(catalog.turn("t","a","high","ultra",false,new JSONArray()).getString("serviceTier").equals("full"));
        check(catalog.turn("t","b","","fast",false,new JSONArray()).getString("serviceTier").equals("priority"));
        try {
            catalog.turn("t","b","","ultra",false,new JSONArray());
            throw new AssertionError();
        } catch(JSONException expected) {}
        System.out.println("Model controls passed. Auto, None, paging, duplicate ID, hidden model and tier mapping.");
    }
    // Optional offline exercise against a pinned operator-supplied Git archive.
    // Only stage, validate and discard it. Never start Core or install a plugin.
    private static void fixture(String path,String revision)throws Exception {
        Path base=Files.createTempDirectory(Paths.get("/data/local/tmp"),"catalog-fixture-");
        File file=new File(path);
        long start=System.nanoTime();
        try(InputStream input=new FileInputStream(file);
            MarketZip bundle=MarketZip.preview(base.toFile(),input,revision,file.length(),null)){
            JSONObject data=MarketZip.manifest(bundle.source.resolve(MarketZip.MANIFEST));
            JSONArray items=data.getJSONArray("plugins");
            check(items.length()==bundle.plugins.size());
            for(int i=0;i<items.length();i++)check("local".equals(items.getJSONObject(i)
                .getJSONObject("source").getString("source")));
            System.out.println("Offline Git preview. Entries "+items.length()+", skipped "+bundle.skipped.size()+
                ", bytes "+bundle.bytes+", preview ms "+(System.nanoTime()-start)/1000000);
            bundle.prepare(null);
            System.out.println("Extracted ms "+(System.nanoTime()-start)/1000000);
        }finally{Files.delete(base);}
        System.out.println("Preview released. Total ms "+(System.nanoTime()-start)/1000000);
    }
    private static void providerExchange()throws Exception{
        ModelPool pool=new ModelPool();
        ModelPool.Profile local=new ModelPool.Profile("https://local.example/v1","local-key");
        pool.select(local,"old");
        JSONArray models=new JSONArray().put(obj("upstream","one","enabled",true,"preferred",false))
            .put(obj("upstream","two","enabled",true,"preferred",true));
        JSONObject row=obj("base","https://peer.example/v1","keys",new JSONArray().put("sample-key"),
            "chat_api",true,"enabled",true,"weight",7,"name","Imported","models",models);
        JSONObject doc=obj("version",1,"providers",new JSONArray().put(row));
        JSONObject job=obj("replace",false,"document",doc.toString());
        check(ProviderTransfer.perform(pool,job,"").count==1);
        check(ProviderTransfer.perform(pool,job,"").count==0);
        check(pool.list().size()==2 && pool.resume("old",false)==local);
        ModelPool.Profile remote=pool.list().get(1);
        check(remote.chat && remote.model.equals("two") && remote.supports("one") && !remote.supports("three"));
        check(new ModelCatalog().offered(remote).length()==2);
        job.put("replace",true);
        check(ProviderTransfer.perform(pool,job,"blank").count==1);
        check(pool.list().size()==1 && pool.resume("old",false)==null && pool.resume("blank",false).matches(remote));
        ProviderTransfer.Result exported=ProviderTransfer.perform(pool,obj(),"");
        check(exported.status.equals("ok") && exported.count==1);
        ModelPool copy=new ModelPool();
        check(ProviderTransfer.perform(copy,obj("document",exported.data,"replace",true),"").count==1);
        check(copy.list().get(0).matches(remote));
        ModelPool sample=new ModelPool();
        models.getJSONObject(0).put("alias","public-name");
        JSONObject disabled=new JSONObject(row.toString()).put("enabled",false).put("keys",new JSONArray().put("sample-disabled").put("sample-disabled-2"));
        JSONObject more=new JSONObject(row.toString()).put("base","https://second.example/v1");
        JSONObject mixed=obj("version",1,"providers",new JSONArray().put(disabled).put(row).put(more));
        check(ProviderTransfer.perform(sample,obj("document",mixed.toString(),"replace",true),"fresh").count==4);
        check(sample.resume("fresh",false).matches(remote));
        sample.rotate(true);
        for(int i=0;i<9;i++)check(sample.resume("rotation-"+i,true).automatic());
        JSONObject returned=new JSONObject(ProviderTransfer.perform(sample,obj(),"").data);
        JSONArray entries=returned.getJSONArray("providers");
        check(entries.length()==3 && !entries.getJSONObject(0).getBoolean("enabled") && entries.getJSONObject(0).getJSONArray("keys").length()==2);
        check(entries.getJSONObject(0).getInt("weight")==7 && entries.getJSONObject(0).getString("name").equals("Imported"));
        check(entries.getJSONObject(0).getJSONArray("models").getJSONObject(0).getString("alias").equals("public-name"));
        mixed.put("providers",new JSONArray().put(disabled));
        check(ProviderTransfer.perform(sample,obj("document",mixed.toString(),"replace",true),"new").count==2);
        check(sample.resume("new",true)==null && sample.resume("fresh",false)==null && !sample.rotation());
        doc.getJSONArray("providers").put(obj("base","http://untrusted.example","keys",new JSONArray().put("sample-key"),"chat_api",true,"models",models));
        check(ProviderTransfer.perform(pool,job.put("document",doc.toString()),"").status.equals("invalid"));
        check(pool.list().size()==1 && pool.resume("blank",false).matches(remote));
        for(int i=0;i<ModelPool.LIMIT;i++)row.getJSONArray("keys").put("sample-key-"+i);
        check(ProviderTransfer.perform(pool,job.put("document",doc.toString()),"").status.equals("capacity"));
        check(pool.list().size()==1 && pool.resume("blank",false).matches(remote));
        System.out.println("Provider transfer checked. Replace, append, round trip, models and failure atomicity.");
    }
    private static void networkRoutes() throws Exception {
        // The test runs as an isolated app_process, without access to the
        // installed app's preferences. Both HTTP endpoints are loopback-only.
        java.lang.reflect.Field field=NetworkRoute.class.getDeclaredField("current");
        field.setAccessible(true);
        Object previous=field.get(null);
        InetAddress local=InetAddress.getByName("127.0.0.1");
        try(ServerSocket proxy=new ServerSocket(0,2,local);
                ServerSocket gateway=new ServerSocket(0,2,local)) {
            String origin="http://127.0.0.1:"+proxy.getLocalPort();
            field.set(null,origin);
            java.util.Map<String,String> env=NetworkRoute.core(null);
            for(String key:new String[]{"HTTP_PROXY","HTTPS_PROXY","ALL_PROXY"})check(origin.equals(env.get(key)));
            check(env.get("NO_PROXY").contains("127.0.0.1") && !NetworkRoute.useSystem());
            for(int i=0;i<3;i++) {
                if(i==2)field.set(null,"direct");
                String target=i==0?"http://qa.invalid/probe":"http://127.0.0.1:"+gateway.getLocalPort()+"/probe";
                ServerSocket expected=i==0?proxy:gateway;
                expected.setSoTimeout(3500);
                HttpURLConnection request=NetworkRoute.open(new URL(target));
                request.setConnectTimeout(3500);request.setReadTimeout(3500);
                java.util.concurrent.FutureTask<String> receiver=new java.util.concurrent.FutureTask<>(()->{
                    try(Socket s=expected.accept()) {
                        s.setSoTimeout(3500);
                        BufferedReader in=new BufferedReader(new InputStreamReader(s.getInputStream(),StandardCharsets.US_ASCII));
                        String line=in.readLine(),header;
                        while((header=in.readLine())!=null && !header.isEmpty()){}
                        s.getOutputStream().write("HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n".getBytes(StandardCharsets.US_ASCII));
                        return line;
                    }
                });
                new Thread(receiver).start();
                try {
                    check(request.getResponseCode()==204);
                    check(receiver.get(5,java.util.concurrent.TimeUnit.SECONDS).startsWith("GET "+(i==0?target:"/probe")+" "));
                } finally {request.disconnect();}
            }
            check(!NetworkRoute.core(null).containsKey("HTTP_PROXY"));
            field.set(null,"system");
            check(NetworkRoute.useSystem());
        } finally {field.set(null,previous);}
    }
    private static void curvedScreens(){
        for(int radius: new int[]{0,1,6,21,45,70,111,184,375}){
            for(int x=0;x<=radius+8;x+=2)for(int y=0;y<=radius+8;y+=3){
                int v=Math.max(y,CurveInsets.clearance(radius,x));
                int h=Math.max(x,CurveInsets.clearance(radius,v));
                check(Math.pow(Math.max(0,radius-h),2)+Math.pow(Math.max(0,radius-v),2)<=radius*radius);
                if(x>=radius || y>=radius)check(h==x && v==y);
            }
        }
    }
    public static void main(String[] args)throws Exception{
        JSONObject ask=obj("answerable",true,"turnId","turn","questionId","id","questions",
            new JSONArray().put(obj("options",new JSONArray().put("One").put("Two"))));
        JSONObject pick=obj("answerTo","id","picks",new JSONArray().put(1),"turn","turn","text","Two");
        check(CoreProcess.matchesAnswer(ask,pick));
        check(!CoreProcess.matchesAnswer(ask,pick.put("text","One")));
        check(!CoreProcess.matchesAnswer(ask,pick.put("text","Two").put("turn","another")));
        check(!CoreProcess.matchesAnswer(ask,pick.put("turn","turn").put("answerTo","other")));
        check(!CoreProcess.matchesAnswer(ask,pick.put("answerTo","id").put("token","file")));
        providerExchange();
        networkRoutes();
        ProjectImportCheck.run();
        ResponsesCheck.run();
        curvedScreens();
        if(args.length==2)fixture(args[0],args[1]);
        AccountCheck.run();
        PhoneCheck.run();
        check(TurnFailure.classify(null,true)==TurnFailure.PARTIAL);
        check(TurnFailure.classify(obj("codexErrorInfo","unauthorized"),false)==TurnFailure.AUTH);
        check(TurnFailure.classify(obj("codexErrorInfo","contextWindowExceeded"),false)==TurnFailure.LENGTH);
        check(TurnFailure.classify(obj("codexErrorInfo","rateLimitExceeded"),false)==TurnFailure.RATE);
        check(TurnFailure.classify(obj("codexErrorInfo",obj("httpConnectionFailed",obj("httpStatusCode",403))),false)==TurnFailure.ACCESS);
        check(TurnFailure.classify(obj("codexErrorInfo",obj("responseStreamDisconnected",obj())),true)==TurnFailure.PARTIAL);
        check(TurnFailure.classify(obj("message","unauthorized: token"),false)==TurnFailure.UNKNOWN);
        {
            Path mp3=Files.createTempFile(Paths.get("/data/local/tmp"),"picked-",".mp3");
            try {
                Files.write(mp3,new byte[]{'I','D','3',3,0,0,0,0,0,0,0,0});
                JSONArray ev=new JSONArray().put(1).put("ready").put(mp3.toString()).put("sample.mp3").put(12).put("audio/mpeg").put(0);
                LocalMedia lm=new LocalMedia(ev,"t1","tok1");
                check(lm.isAudio() && !lm.isVideo() && "audio/mpeg".equals(lm.mime));
                JSONArray ins=new JSONArray();
                check("listen".equals(lm.prepare(ins,"listen")));
                check(ins.length()==1 && "localAudio".equals(ins.getJSONObject(0).getString("type")));
                JSONArray vev=new JSONArray().put(2).put("ready").put(mp3.toString()).put("clip.mp4").put(12).put("").put(0);
                LocalMedia vm=new LocalMedia(vev,"t1","tok2");
                check(vm.isVideo() && !vm.isAudio() && "video/mp4".equals(vm.mime));
            } finally { Files.deleteIfExists(mp3); }
        }
        modelChecks();
        checkArchive();
        repositories();
        check(query("plugins").getJSONObject("params").getJSONArray("marketplaceKinds").length()==1);
        JSONObject reply=list(true,85), first=catalog.result("plugin/list",reply);
        check(first.getJSONArray("items").length()==40 && first.has("more") && !first.has("previous"));
        check(!first.toString().contains(dir));
        JSONObject one=row(first,0),two=row(first,1);
        check(catalog.select(one.getString("key"),"other")==null);
        check(select(one,"key").getJSONObject("params").getString("marketplacePath").equals(dir));
        JSONObject old=catalog.result("plugin/read",details("demo-0",true));
        check(old.has("install"));
        check(select(two,"key").has("params"));
        check(select(old,"install")==null);
        JSONObject secondDetail=catalog.result("plugin/read",details("demo-1",true));
        check(select(one,"key").getString("method").equals("plugin/read"));
        check(select(secondDetail,"install")==null);
        try{catalog.result("plugin/read",details("demo-1",true));throw new AssertionError();}
        catch(JSONException expected){}
        JSONObject next=select(first,"more");
        check(row(next,0).getString("name").equals("demo-40") && select(first,"more")==null);
        JSONObject last=select(next,"more");
        check(last.getJSONArray("items").length()==5 && last.has("previous") && !last.has("more"));
        JSONObject back=select(last,"previous");
        JSONObject filtered=catalog.search(scope,back.getString("search"),"DeMo-84","global");
        check(!filtered.has("method") && filtered.getJSONArray("items").length()==1);
        check(row(filtered,0).getString("name").equals("demo-84"));
        check(query("installed").getString("method").equals("plugin/installed"));
        check(select(row(filtered,0),"key")==null);
        check(query("market").getJSONObject("params").getJSONArray("marketplaceKinds").length()>1);
        JSONObject remote=catalog.result("plugin/list",list(false,3));
        JSONObject read=select(row(remote,0),"key");
        check(read.getJSONObject("params").getString("remoteMarketplaceName").equals("tools"));
        check(!read.getJSONObject("params").has("marketplacePath"));
        JSONObject disabled=details("demo-0",false);
        disabled.getJSONObject("plugin").getJSONObject("summary").put("availability","DISABLED_BY_ADMIN");
        JSONObject blocked=catalog.result("plugin/read",disabled);
        check(!blocked.getBoolean("allowed") && !blocked.has("install"));
        check(catalog.search("other",remote.getString("search"),"fixture","workspace")==null);
        JSONObject search=catalog.search(scope,remote.getString("search"),"sample","workspace");
        check(search.getString("method").equals("plugin/search"));
        check(search.getJSONObject("params").getString("scope").equals("workspace"));
        JSONObject match=obj("marketplaceName","tools","plugin",summary("sample"));
        JSONObject result=obj("data",new JSONArray().put(match),"nextCursor","opaque-1");
        JSONObject found=catalog.result("plugin/search",result);
        check(!found.toString().contains("opaque-1"));
        check(select(found,"more").getJSONObject("params").getString("cursor").equals("opaque-1"));
        JSONObject end=catalog.result("plugin/search",result);
        check(!end.has("more") && end.has("previous"));
        select(row(end,0),"key");
        JSONObject page=catalog.result("plugin/read",details("sample",false));
        JSONObject install=select(page,"install");
        check(install.getString("method").equals("plugin/install"));
        check(install.getJSONObject("params").getString("remoteMarketplaceName").equals("tools"));
        check(select(page,"install")==null);
        check(select(row(end,0),"key")==null);
        System.out.println("Catalog checks passed. Lists, detail, scope, pagination, policy and single-use installation.");
    }
}
