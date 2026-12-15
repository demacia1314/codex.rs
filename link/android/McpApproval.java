package icu.demacia1314.codex;

import java.util.concurrent.ScheduledFuture;
import org.json.*;

/** A single, turn-bound MCP invocation. No approval is persisted or sent to the web content. */
final class McpApproval {
    final Object id;
    final String thread, turn, server, tool, arguments;
    int lookup;
    ScheduledFuture<?> timeout;

    private McpApproval(Object id,String thread,String turn,String server,String tool,String args) {
        this.id=id; this.thread=thread; this.turn=turn; this.server=server; this.tool=tool; arguments=args;
    }
    static McpApproval from(Object id,JSONObject request) {
        JSONObject meta=request.optJSONObject("_meta"), schema=request.optJSONObject("requestedSchema");
        String name=request.optString("serverName");
        if(!ServiceAddress.name(name) || !request.isNull("environmentId") || !"form".equals(request.optString("mode"))
                || meta==null || !"mcp_tool_call".equals(meta.optString("codex_approval_kind"))
                || schema==null || !"object".equals(schema.optString("type"))
                || schema.optJSONObject("properties")==null || schema.optJSONObject("properties").length()!=0
                || (!schema.isNull("required") && (schema.optJSONArray("required")==null || schema.optJSONArray("required").length()!=0))) return null;
        String tool=meta.optString("tool_name");
        if(!tool.matches("[a-zA-Z0-9_.-]{1,128}")) return null;
        // Never approve a truncated preview or an ambiguous right-to-left override.
        JSONObject args=meta.optJSONObject("tool_params");
        if(args==null) return null;
        String text=args.toString();
        if(text==null || text.length()>4096 || text.matches("(?s).*[\\p{Cc}\\p{Cf}].*"))return null;
        return new McpApproval(id,request.optString("threadId"),request.optString("turnId"),name,tool,text);
    }
    String host(JSONObject reply) {
        JSONArray result=reply==null?null:reply.optJSONArray("data");
        if(result==null || result.length()!=1 || !reply.isNull("nextCursor")) return "";
        JSONObject item=result.optJSONObject(0);
        if(item==null || !server.equals(item.optString("name")) || !item.isNull("pluginId")
                || !item.isNull("environmentId") || !item.isNull("toolsError")
                || item.optJSONObject("tools")==null || !item.optJSONObject("tools").has(tool)) return "";
        return ServiceAddress.authority(item.optString("httpUrl"));
    }
}
