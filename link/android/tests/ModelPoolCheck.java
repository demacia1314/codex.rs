package icu.demacia1314.codex;

public final class ModelPoolCheck {
    private static void check(boolean good){ if(!good) throw new AssertionError(); }
    public static void main(String[] args) {
        ModelPool p=new ModelPool();
        ModelPool.Profile a=new ModelPool.Profile("https://Some.Example:443/","fixture-a");
        ModelPool.Profile b=new ModelPool.Profile("https://other.example:8443/vendor/v1/","fixture-b");
        check(!a.chat && a.model.isEmpty());
        ModelPool.Profile chat=new ModelPool.Profile("https://other.example:8443/vendor/v1","fixture-chat",true," vendor/demo-3.2:free ");
        check(chat.chat && chat.model.equals("vendor/demo-3.2:free") && !chat.summary().contains(chat.secret));
        check(!ModelPool.validModel("../bad") && !ModelPool.validModel("model x") && !ModelPool.validModel("https://x.y"));
        check(a.base.equals("https://some.example/v1"));
        check(b.base.equals("https://other.example:8443/vendor/v1"));
        for(String address:new String[]{"http://bad.example","https://host.example:0",
                "https://foo.example@y.example","https://bad.example#host","https://hidden.example?q",
                "https://test.example/../service","https://bad.example/%2f",
                "https://lo cal.example/","file:///sdcard/"}) {
            try {new ModelPool.Profile(address,"fixture-key");throw new AssertionError(address);}
            catch(IllegalArgumentException expected){}
        }
        try {new ModelPool.Profile(ModelPool.DEFAULT,"key\nline2");throw new AssertionError();}
        catch(IllegalArgumentException expected){}
        p.select(a,"a");p.select(b,"b");p.rotate(true);
        check(p.resume("older-conversation",false)==null);
        check(p.resume("new",true)==a && p.resume("new",true)==a);
        check(p.resume("new2",true)==b && p.resume("a",false)==a);
        check(p.resume("b",false).secret.equals("fixture-b"));
        check(!p.moveBlank("new","b") && p.resume("new",false)==a);
        check(p.moveBlank("new","replaced") && p.resume("new",false)==null);
        check(p.resume("replaced",false)==a && p.resume("new3",true)==a);
        check(p.moveBlank("unbound","blank") && p.resume("blank",false)==null);
        p.remove(a);
        check(p.resume("replaced",false)==null);
        check(!p.rotation() && p.resume("new",false)==null && p.resume("a",false)==null);
        check(p.resume("b",false)==b);
        p.select(chat,"bound");check(p.resume("bound",false)==chat && p.resume("b",false)==b);
        check(!chat.summary().equals(b.summary()) && chat.label.equals(b.label));
        check(p.transcriptionLabel(b).equals("#1  ·  "+b.label));
        check(p.transcriptionLabel(chat).equals("#2  ·  "+chat.label));
        ModelPool.Profile voice=new ModelPool.Profile(b.base,"voice-test");
        check(p.transcriptionLabel(voice).equals("#3  ·  "+voice.label));
        check(p.transcriptionLabel(null).isEmpty());
        p.remove(chat);
        check(p.transcriptionLabel(b).equals(b.label));
        p.clear();
        check(p.resume("b",false)==null && p.resume("next",true)==null && p.list().isEmpty());
        System.out.println("Provider selection, rotation, URL validation and revocation passed");
    }
}
