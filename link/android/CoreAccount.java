package icu.demacia1314.codex;

import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.util.UUID;
import org.json.JSONArray;
import org.json.JSONObject;

import static icu.demacia1314.codex.CoreProcess.obj;

/** Device login is a capability of one app-server process. No access or
 * refresh token is requested from Core. Only the native dialog sees a code.
 * All methods run on the same actor as the child and the current thread. */
final class CoreAccount {
    static final String ADDRESS="https://auth.openai.com/codex/device";
    interface Host {
        void send(String method,JSONObject params) throws Exception;
        void timeout(int seconds);
        void prompt(String attempt,String code);
        void changed(String status) throws Exception;
    }
    private enum Phase { IDLE, START, WAIT, CHECK, CANCEL, LOGOUT }
    private final Host host;
    private Phase phase=Phase.IDLE;
    private String attempt="", loginId="", owner="", route="", outcome="";
    private boolean cancelled;

    CoreAccount(Host host){this.host=host;}
    boolean pending(){return phase!=Phase.IDLE;}
    String scope(){return owner;}
    boolean active(){return !owner.isEmpty() && !pending();}
    String route(String binding){
        return active() && owner.equals(binding) ? route : "";
    }
    // The API provider for a saved chat is determined by Core, not by the
    // currently visible menu. A missing binding never grants cross-account use.
    boolean visible(String provider,String binding){
        if("pocket".equals(provider))return binding.isEmpty();
        return "openai".equals(provider) && !route(binding).isEmpty();
    }
    // Android optString also accepts numbers and turns JSON null into "null".
    // A missing id must never become a shared account or login capability.
    private static String string(JSONObject o,String key) {
        Object value=o.opt(key);
        return value instanceof String ? (String)value : "";
    }
    static String identity(JSONObject result) throws Exception {
        if(result==null)return "";
        String id=string(result,"activeSessionId");
        JSONArray rows=result.optJSONArray("sessions");
        if(id.isEmpty() || rows==null)return "";
        String match="";
        for(int i=0;i<rows.length();i++){
            JSONObject row=rows.optJSONObject(i);
            if(row==null || !(row.opt("isActive") instanceof Boolean))return "";
            if(!row.getBoolean("isActive"))continue;
            String user=string(row,"userId"), workspace=string(row,"selectedWorkspaceAccountId");
            if(!match.isEmpty() || !id.equals(string(row,"sessionId"))
                || !user.matches("[A-Za-z0-9_:-]{1,256}") || !workspace.matches("[A-Za-z0-9_:-]{1,256}"))return "";
            MessageDigest digest=MessageDigest.getInstance("SHA-256");
            byte[] hash=digest.digest((user+"\n"+workspace).getBytes(StandardCharsets.UTF_8));
            StringBuilder hex=new StringBuilder(64);
            for(byte b:hash)hex.append(Integer.toHexString(0x100|(b&255)).substring(1));
            match=hex.toString();
        }
        return match;
    }
    void start() throws Exception {
        if(pending() || active())return;
        cancelled=false;
        loginId=outcome="";
        attempt=UUID.randomUUID().toString();
        phase=Phase.START;
        host.prompt(attempt,"");
        host.timeout(35);
        host.send("account/login/start",obj("type","chatgptDeviceCode"));
    }
    void cancel(String token) throws Exception {
        if(token.isEmpty() || !attempt.equals(token))return;
        cancelled=true;
        if(phase==Phase.WAIT)cancelRequest("cancelled");
        // During START, consume the server-allocated login id before cancelling.
        // During CHECK, discard the metadata and log out even if login finished.
    }
    private void cancelRequest(String status) throws Exception {
        outcome=status;
        phase=Phase.CANCEL;
        host.timeout(12);
        host.send("account/login/cancel",obj("loginId",loginId));
    }
    void logout() throws Exception {
        if(active())clear("signedOut");
    }
    private void clear(String status) throws Exception {
        outcome=status;
        phase=Phase.LOGOUT;
        owner=route="";
        host.timeout(15);
        host.send("account/logout",obj());
    }
    void completed(JSONObject event) throws Exception {
        if(phase!=Phase.WAIT || !loginId.equals(string(event,"loginId")))return;
        if(!Boolean.TRUE.equals(event.opt("success"))) {clear("failed");return;}
        phase=Phase.CHECK;
        host.timeout(15);
        // account/read describes the *default* model provider (pocket).
        // Use the managed session API to distinguish users and workspaces.
        host.send("accountSession/list",obj("refreshWorkspaceMetadata",false));
    }
    void reply(String method,JSONObject result) throws Exception {
        switch(method){
            case "account/login/start":
                if(phase!=Phase.START)return;
                if(result==null){finish(cancelled?"cancelled":"failed");return;}
                loginId=string(result,"loginId");
                if(loginId.isEmpty()){clear("failed");return;}
                if(cancelled){cancelRequest("cancelled");return;}
                String code=string(result,"userCode");
                if(!"chatgptDeviceCode".equals(string(result,"type"))
                        || !ADDRESS.equals(string(result,"verificationUrl"))
                        || !code.matches("[a-zA-Z0-9-]{6,24}")){
                    cancelRequest("failed");return;
                }
                phase=Phase.WAIT;
                host.prompt(attempt,code);
                host.timeout(10*60);
                break;
            case "accountSession/list":
                if(phase!=Phase.CHECK)return;
                String binding=identity(result);
                if(cancelled || binding.isEmpty()){clear(cancelled?"cancelled":"failed");return;}
                owner=binding;
                route=UUID.randomUUID().toString();
                finish("signedIn");
                break;
            case "account/login/cancel":
                if(phase==Phase.CANCEL)clear(outcome);
                break;
            case "account/logout":
                if(phase==Phase.LOGOUT){
                    if(result==null)throw new java.io.IOException("Core did not confirm sign out");
                    finish(outcome);
                }
                break;
        }
    }
    void timeout() throws Exception {
        if(phase==Phase.WAIT){cancelRequest("expired");return;}
        // Missing cancellation/logout acknowledgements leave the credential
        // state unknown. The actor discards the ephemeral Core entirely.
        if(pending())throw new java.io.IOException("Account operation timed out");
    }
    private void finish(String status) throws Exception {
        phase=Phase.IDLE;
        attempt=loginId=outcome="";
        cancelled=false;
        host.timeout(0);
        host.changed(status);
    }
    void lost() throws Exception {
        if(active()){
            owner=route="";
            finish("lost");
        }
    }
}
