package icu.demacia1314.codex;
public final class ServiceAddressCheck {
    public static void main(String[] args) {
        String good="https://alpha.example.org:8443/v1/mcp";
        if(!ServiceAddress.authority(good).equals("alpha.example.org:8443")) throw new AssertionError();
        for(String s:new String[]{"file:///data/config.toml","https://user:pass@alpha.example.org/mcp",
            "https://alpha.example.org:0","https://alpha.example.org:81000","https://a.b./mcp",
            "https://a.b/?bad=key","https://a.b/path#fragment","http://a.b/","https://a.b/..",
            "https://a.b/foo/../baz","https://a.b/g\\bad","https://a.b/%00","https://a.b/\tuser"}) {
            if(!ServiceAddress.authority(s).isEmpty()) throw new AssertionError("invalid address accepted");
        }
        if(!ServiceAddress.name("service_42") || ServiceAddress.name("app.enabled") ||
            ServiceAddress.name("../a") || ServiceAddress.name("ab\nc") || ServiceAddress.name("")) throw new AssertionError();
        ServiceAddress.parse("https://auth.example.net/sign-in?state=abc&redirect_uri=test",true);
        System.out.println("Service addresses passed");
    }
}
