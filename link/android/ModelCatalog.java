package icu.demacia1314.codex;

import java.util.*;
import org.json.*;
import static icu.demacia1314.codex.CoreProcess.obj;

/** Preserve service IDs from Core. An empty effort in the picker means Auto,
 *  distinct from the explicit "none" level on models that advertise it. */
final class ModelCatalog {
    private final Map<String,JSONObject> models=new LinkedHashMap<>();
    private final Set<String> cursors=new HashSet<>();
    final JSONArray choices=new JSONArray();
    String preferred="", effort="";

    String add(JSONObject page) throws JSONException {
        JSONArray data=page.getJSONArray("data");
        for(int i=0;i<data.length() && models.size()<256;i++){
            JSONObject item=data.getJSONObject(i);
            String id=item.getString("model");
            if(item.optBoolean("hidden") || id.isEmpty() || models.containsKey(id)) continue;
            models.put(id,item);
            Set<String> offered=new LinkedHashSet<>();
            JSONArray levels=item.optJSONArray("supportedReasoningEfforts");
            if(levels!=null)for(int j=0;j<levels.length();j++){
                String level=levels.getJSONObject(j).getString("reasoningEffort");
                if(!level.isEmpty())offered.add(level);
            }
            String saved=item.optString("defaultReasoningEffort","");
            if(!offered.contains(saved))saved="";
            choices.put(obj("id",id,"levels",new JSONArray(offered),"saved",saved,"tier","",
                "fast",speed(item,false)!=null,"ultra",speed(item,true)!=null));
            if(item.optBoolean("isDefault") || preferred.isEmpty()){
                preferred=id;effort=saved;
            }
        }
        String cursor=page.isNull("nextCursor")?"":page.getString("nextCursor");
        return !cursor.isEmpty() && models.size()<256 && cursors.size()<16 && cursors.add(cursor)?cursor:"";
    }

    boolean known(String id){return models.containsKey(id);}
    JSONArray offered(ModelPool.Profile profile)throws JSONException{
        if(profile==null || profile.choices.isEmpty())return choices;
        Map<String,JSONObject> byId=new HashMap<>();
        for(int i=0;i<choices.length();i++){
            JSONObject option=choices.getJSONObject(i);
            byId.put(option.getString("id"),option);
        }
        JSONArray offered=new JSONArray();
        for(String name:profile.choices){
            JSONObject option=byId.get(name);
            // Unknown models have no inferred speed or effort settings.
            offered.put(option!=null?option:obj("id",name,"levels",new JSONArray(),"saved","","tier","","fast",false,"ultra",false));
        }
        return offered;
    }
    private static boolean matches(String label,boolean ultra) {
        return ultra?"ultrafast".equalsIgnoreCase(label)
                :"fast".equalsIgnoreCase(label) || "priority".equalsIgnoreCase(label);
    }
    private static String speed(JSONObject model,boolean ultra) {
        if(model==null)return null;
        JSONArray tiers=model.optJSONArray("serviceTiers");
        if(tiers!=null && tiers.length()>0){
            for(int i=0;i<tiers.length();i++){
                JSONObject tier=tiers.optJSONObject(i);
                if(tier==null || tier.isNull("id"))continue;
                String id=tier.optString("id").trim();
                if(!id.isEmpty() && (matches(id,ultra) || matches(tier.optString("name"),ultra)))return id;
            }
        }else{
            tiers=model.optJSONArray("additionalSpeedTiers");
            if(tiers!=null)for(int i=0;i<tiers.length();i++){
                String id=tiers.optString(i);
                if(matches(id,ultra))return id;
            }
        }
        return null;
    }
    JSONObject turn(String thread,String model,String level,String tier,boolean plan,JSONArray input) throws JSONException {
        JSONObject settings=obj("model",model,"developer_instructions",JSONObject.NULL,
            "reasoning_effort",level.isEmpty()?JSONObject.NULL:level);
        JSONObject params=obj("threadId",thread,"model",model,"input",input,
            "collaborationMode",obj("mode",plan?"plan":"default","settings",settings));
        if(!level.isEmpty()) params.put("effort",level);
        String service=null;
        if("default".equals(tier)) service=tier;
        else if("fast".equals(tier) || "ultra".equals(tier)) {
            service=speed(models.get(model),"ultra".equals(tier));
            if(service==null)throw new JSONException("Unavailable service tier");
        }
        // Explicit null clears an earlier turn's override on a model change.
        params.put("serviceTier",service==null?JSONObject.NULL:service);
        return params;
    }
}
