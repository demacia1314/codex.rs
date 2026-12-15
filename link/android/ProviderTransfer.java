package icu.demacia1314.codex;

import java.util.*;
import org.json.*;
import static icu.demacia1314.codex.CoreProcess.obj;

/** Local-only, one-use conversion. This class has no network or file access. */
final class ProviderTransfer {
    private ProviderTransfer(){}
    static final class Result{
        final String status,data;
        final int count;
        Result(String status,String data,int count){this.status=status;this.data=data;this.count=count;}
        Result(String status){this(status,null,0);}
    }
    static Result perform(ModelPool pool,JSONObject job,String blank){
        try{
            if(job.has("expires") && android.os.SystemClock.elapsedRealtime()>=job.optLong("expires"))return new Result("expired");
            if(!job.has("document")){
                List<ModelPool.Profile> entries=pool.list();
                if(entries.isEmpty())return new Result("empty");
                JSONArray rows=new JSONArray();
                Map<ModelPool.Origin,JSONArray> grouped=new IdentityHashMap<>();
                for(ModelPool.Profile p:entries){
                    ModelPool.Origin source=p.source;
                    JSONArray keys=grouped.get(source);
                    if(keys!=null){keys.put(p.secret);continue;}
                    keys=new JSONArray().put(p.secret);
                    JSONArray models;
                    if(source!=null){
                        grouped.put(source,keys);
                        models=new JSONArray(source.mappings);
                    }else{
                        models=new JSONArray();
                        for(String name:p.choices){
                            models.put(obj("alias",name,"upstream",name,"enabled",true,"preferred",name.equals(p.model)));
                        }
                    }
                    rows.put(obj("name",source==null?p.label:source.name,"base",p.base,"chat_api",p.chat,
                        "weight",source==null?1:source.weight,"keys",keys,"enabled",p.automatic(),"models",models));
                }
                return new Result("ok",obj("version",1,"providers",rows).toString(),rows.length());
            }
            if(!(job.opt("replace") instanceof Boolean))return new Result("invalid");
            JSONObject doc=new JSONObject(job.getString("document"));
            if(doc.getInt("version")!=1)return new Result("invalid");
            JSONArray rows=doc.getJSONArray("providers");
            if(rows.length()==0)return new Result("empty");
            if(rows.length()>256)return new Result("capacity");
            List<ModelPool.Profile> incoming=new ArrayList<>();
            for(int i=0;i<rows.length();i++){
                JSONObject row=rows.getJSONObject(i);
                if(!(row.opt("base") instanceof String) || !(row.opt("chat_api") instanceof Boolean))return new Result("invalid");
                String base=row.getString("base");
                boolean chat=row.getBoolean("chat_api");
                JSONArray keys=row.getJSONArray("keys"),models=row.getJSONArray("models");
                if(keys.length()==0 || models.length()>256)return new Result("invalid");
                if(row.has("enabled") && !(row.opt("enabled") instanceof Boolean))return new Result("invalid");
                int weight=row.optInt("weight",1);
                if(weight<1 || weight>100)return new Result("invalid");
                Set<String> allowed=new LinkedHashSet<>();
                JSONArray saved=new JSONArray();
                String preferred="";
                for(int j=0;j<models.length();j++){
                    JSONObject mapping=models.getJSONObject(j);
                    if(!(mapping.opt("enabled") instanceof Boolean) || !(mapping.opt("upstream") instanceof String))
                        return new Result("invalid");
                    String model=mapping.getString("upstream");
                    boolean enabled=mapping.getBoolean("enabled"), prefer=mapping.optBoolean("preferred",false);
                    if(model.isEmpty() || !ModelPool.validModel(model) || prefer && (!enabled || !preferred.isEmpty()))
                        return new Result("invalid");
                    saved.put(obj("alias",mapping.optString("alias",model),"upstream",model,"enabled",enabled,"preferred",prefer));
                    if(!enabled)continue;
                    if(prefer)preferred=model;
                    allowed.add(model);
                }
                if(preferred.isEmpty() && !allowed.isEmpty())preferred=allowed.iterator().next();
                ModelPool.Origin metadata=new ModelPool.Origin(row.optString("name",""),saved.toString(),weight,
                        row.optBoolean("enabled",false) && (models.length()==0 || !allowed.isEmpty()));
                for(int k=0;k<keys.length();k++){
                    if(!(keys.opt(k) instanceof String))return new Result("invalid");
                    ModelPool.Profile entry=new ModelPool.Profile(base,keys.getString(k),chat,preferred,allowed,metadata);
                    if(incoming.stream().noneMatch(entry::matches))incoming.add(entry);
                    if(incoming.size()>ModelPool.LIMIT)return new Result("capacity");
                }
            }
            if(job.has("expires") && android.os.SystemClock.elapsedRealtime()>=job.optLong("expires"))return new Result("expired");
            int count=pool.merge(incoming,job.getBoolean("replace"),blank);
            return new Result("ok",null,count);
        }catch(IllegalStateException tooMany){return new Result("capacity");}
        catch(JSONException|IllegalArgumentException invalid){return new Result("invalid");}
    }
}
