package icu.demacia1314.codex;

import org.json.JSONArray;
import org.json.JSONObject;
import java.util.ArrayDeque;
import static icu.demacia1314.codex.CoreProcess.obj;
import static icu.demacia1314.codex.CatalogCheck.check;

/** Protocol checks, no browser, account, secrets, disk or external requests. */
final class AccountCheck implements CoreAccount.Host {
    final CoreAccount state = new CoreAccount(this);
    final ArrayDeque<String> calls = new ArrayDeque<>();
    String last = "", attempt = "";
    int seconds, prompts;
    public void send(String method, JSONObject params) throws Exception {
        if(method.equals("account/login/start"))
            check(params.length()==1 && "chatgptDeviceCode".equals(params.optString("type")));
        if(method.equals("account/login/cancel"))check("test".equals(params.optString("loginId")));
        calls.add(method);
    }
    public void timeout(int s) {seconds=s;}
    public void prompt(String id,String code) {
        if(!code.isEmpty()){
            check("DEMO-0001".equals(code) && id.equals(attempt));
            prompts++;
        }
        attempt=id;
    }
    public void changed(String status){last=status;}
    void reply(String method,JSONObject result) throws Exception {
        check(method.equals(calls.remove()));
        state.reply(method,result);
    }
    static JSONObject challenge(String address) throws Exception {
        return obj("type","chatgptDeviceCode","loginId","test","verificationUrl",address,"userCode","DEMO-0001");
    }
    static JSONObject row(String workspace) throws Exception {
        return obj("sessionId","session","isActive",true,"userId","user","selectedWorkspaceAccountId",workspace);
    }
    static JSONObject session(String workspace)throws Exception {
        return obj("activeSessionId","session","sessions",new JSONArray().put(row(workspace)));
    }
    void cancelled(String expected)throws Exception{
        reply("account/login/cancel",obj("status","notFound"));
        state.completed(obj("loginId","test","success",true));
        reply("account/logout",obj());
        check(expected.equals(last) && seconds==0 && !state.active() && calls.isEmpty());
    }
    void start() throws Exception{
        state.start();
        reply("account/login/start",challenge(CoreAccount.ADDRESS));
        check(seconds>100 && state.pending());
    }
    void accept() throws Exception {
        state.completed(obj("loginId","foreign","success",true));
        check(calls.isEmpty() && !state.active());
        state.completed(obj("loginId","test","success",true));
        reply("accountSession/list",session("work"));
    }
    static void run()throws Exception{
        AccountCheck a=new AccountCheck();
        for(String url:new String[]{"http://auth.openai.com/codex/device","https://auth.openai.com.evil.invalid/codex/device",
                CoreAccount.ADDRESS+"?x=untrusted","https://auth.openai.com@invalid.local/codex/device"}){
            a.state.start();
            a.reply("account/login/start",challenge(url));
            a.cancelled("failed");
        }
        a.state.start();
        a.reply("account/login/start",challenge(CoreAccount.ADDRESS).put("userCode","INVALID\nCODE"));
        a.cancelled("failed");
        a.state.start();
        a.state.cancel(a.attempt);
        a.reply("account/login/start",challenge(CoreAccount.ADDRESS));
        a.cancelled("cancelled");
        for(Object bad:new Object[]{JSONObject.NULL,123456,true}) {
            a.state.start();
            a.reply("account/login/start",challenge(CoreAccount.ADDRESS).put("loginId",bad));
            a.reply("account/logout",obj());
            check(a.last.equals("failed") && a.calls.isEmpty() && !a.state.active());
            a.state.start();
            a.reply("account/login/start",challenge(CoreAccount.ADDRESS).put("userCode",bad));
            a.cancelled("failed");
        }
        check(a.prompts==0);
        a.start();
        String old=a.attempt;
        a.state.timeout();
        a.cancelled("expired");
        a.start();
        a.state.cancel(old);
        check(a.calls.isEmpty());
        a.state.cancel(a.attempt);
        a.cancelled("cancelled");
        a.start();
        a.state.completed(obj("loginId","test","success",true));
        a.state.cancel(a.attempt);
        a.reply("accountSession/list",session("work"));
        a.reply("account/logout",obj());
        check(!a.state.active() && a.last.equals("cancelled"));
        JSONObject ambiguous=session("work");
        ambiguous.getJSONArray("sessions").put(row("another"));
        check(CoreAccount.identity(ambiguous).isEmpty());
        check(CoreAccount.identity(session("")).isEmpty());
        for(Object bad:new Object[]{JSONObject.NULL,123456,true}){
            for(String field:new String[]{"userId","selectedWorkspaceAccountId","sessionId"}) {
                JSONObject invalid=session("work");
                invalid.getJSONArray("sessions").getJSONObject(0).put(field,bad);
                if(field.equals("sessionId"))invalid.put("activeSessionId",bad);
                check(CoreAccount.identity(invalid).isEmpty());
            }
        }
        JSONObject malformed=session("work");
        malformed.getJSONArray("sessions").getJSONObject(0).put("isActive","true");
        check(CoreAccount.identity(malformed).isEmpty());
        a.start();
        a.state.completed(obj("loginId","test","success","true"));
        a.reply("account/logout",obj());
        check("failed".equals(a.last) && !a.state.active());
        a.start(); a.accept();
        check(a.state.active() && a.last.equals("signedIn"));
        String owner=a.state.scope(),cap=a.state.route(owner);
        check(!cap.isEmpty() && owner.length()==64 && a.state.visible("openai",owner));
        check(a.state.route(CoreAccount.identity(session("personal"))).isEmpty());
        check(!a.state.visible("pocket",owner) && !a.state.visible("openai",""));
        check(a.state.visible("pocket","") && !a.state.visible("other",""));
        a.state.logout();
        check(a.state.route(owner).isEmpty());
        a.reply("account/logout",obj());
        check(a.last.equals("signedOut") && a.calls.isEmpty());
        a.start();a.accept();
        check(owner.equals(a.state.scope()) && !cap.equals(a.state.route(owner)));
        a.state.lost();
        check(a.last.equals("lost") && !a.state.active() && a.state.route(owner).isEmpty());
        System.out.println("Device code checks passed. Origin, expiry, cancellation races, ambiguous accounts, workspace and session isolation.");
    }
}
