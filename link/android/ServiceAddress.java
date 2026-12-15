package icu.demacia1314.codex;

import java.net.URI;
import java.util.Locale;

/** Validate native inputs before writing any Core config or opening a browser. */
final class ServiceAddress {
    private ServiceAddress() {}
    static boolean name(String name) {
        return name!=null && name.matches("[A-Za-z][a-zA-Z0-9_-]{0,47}");
    }
    static URI parse(String text, boolean authorization) {
        if(text==null || text.length()>(authorization?8192:512) || !text.matches("[!-~]+")) throw new IllegalArgumentException();
        URI uri=URI.create(text);
        String host=uri.getHost(),path=uri.getRawPath();
        if(!"https".equals(uri.getScheme()) || host==null || !host.contains(".") || host.endsWith(".") ||
            host.length()>200 || uri.getRawUserInfo()!=null || uri.getPort()==0 || uri.getPort()>65535 ||
            uri.getRawFragment()!=null || path==null || (path+"/").contains("/../") || !uri.normalize().equals(uri) ||
            (!authorization && (uri.getRawQuery()!=null || !path.matches("[a-zA-Z0-9_./~-]*"))))
            throw new IllegalArgumentException();
        return uri;
    }
    static String authority(String url) {
        try {return parse(url,false).getRawAuthority().toLowerCase(Locale.ROOT);}
        catch(IllegalArgumentException e) {return "";}
    }
}
