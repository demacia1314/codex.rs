package icu.demacia1314.codex;

import android.content.Context;
import android.content.SharedPreferences;
import android.net.ConnectivityManager;
import android.net.ProxyInfo;
import java.io.IOException;
import java.net.*;
import java.util.HashMap;
import java.util.Map;

// The Android proxy selector applies network-specific exclusions and PAC rules.
// Only consult it off the UI thread, and never hand it a bearer token or query.
final class NetworkRoute {
    private static volatile String current = "system";
    static boolean useSystem(){return current.equals("system");}

    static synchronized String preference(Context owner,String choice) {
        SharedPreferences p=owner.getSharedPreferences("pocket",Context.MODE_PRIVATE);
        if("system".equals(choice) || "direct".equals(choice) || choice.startsWith("http://")){
            boolean custom=choice.startsWith("http://");
            SharedPreferences.Editor edit=p.edit().putBoolean("disableProxy","direct".equals(choice))
                .putBoolean("useCustomProxy",custom);
            if(custom)edit.putString("customProxy",choice);
            edit.apply();
        }
        current=p.getBoolean("disableProxy",false)?"direct":
            p.getBoolean("useCustomProxy",false)?p.getString("customProxy","system"):"system";
        return current;
    }

    private static boolean local(String host) {
        if (host.endsWith("."))host=host.substring(0,host.length()-1);
        if ("localhost".equalsIgnoreCase(host))return true;
        // Parse literal IPs only. Looking up an arbitrary host could bypass
        // the proxy's DNS resolution and would block on a network change.
        if (host.indexOf(':')<0 && !host.startsWith("127."))return false;
        for(int i=0;i<host.length();i++)
            if("0123456789abcdefABCDEF.:[]".indexOf(host.charAt(i))<0)return false;
        if(host.indexOf(':')<0 && !host.matches("[0-9.]+"))return false;
        try {return InetAddress.getByName(host).isLoopbackAddress();}
        catch(UnknownHostException invalid){return false;}
    }

    static HttpURLConnection open(URL url) throws IOException {
        String setting=current;
        if (setting.equals("direct") || local(url.getHost()))
            return (HttpURLConnection)url.openConnection(Proxy.NO_PROXY);
        if(setting.equals("system"))return (HttpURLConnection)url.openConnection();
        URI origin=URI.create(setting);
        String host=origin.getHost();
        if(host.startsWith("["))host=host.substring(1,host.length()-1);
        Proxy proxy=new Proxy(Proxy.Type.HTTP,InetSocketAddress.createUnresolved(host,origin.getPort()));
        return (HttpURLConnection)url.openConnection(proxy);
    }

    private static String address(String host, int port) {
        if (host == null || host.isEmpty() || port < 1 || port > 65535) return "";
        try {
            return new URI("http", null, host, port, null, null, null).toASCIIString();
        } catch (URISyntaxException invalid) { return ""; }
    }

    static String select(String origin) {
        if (!useSystem()) return "";
        try {
            ProxySelector selector = ProxySelector.getDefault();
            if (selector == null) return "";
            for (Proxy proxy : selector.select(URI.create(origin))) {
                if (proxy.type() == Proxy.Type.DIRECT) break;
                if (proxy.type() == Proxy.Type.HTTP && proxy.address() instanceof InetSocketAddress) {
                    InetSocketAddress address = (InetSocketAddress)proxy.address();
                    return address(address.getHostString(), address.getPort());
                }
            }
        } catch (RuntimeException unavailable) { /* No per-network proxy. */ }
        return "";
    }

    // Core's own MCP subprocesses use process-level settings. Keep the private
    // model relay on loopback. The model and transcription use open() above.
    static Map<String,String> core(Context owner) {
        Map<String,String> env = new HashMap<>();
        // The child has an empty inherited environment. No static proxy
        // and Direct have the same effect and need no child replacement.
        env.put("NO_PROXY","*,0.0.0.0/0,::/0");
        String setting=current;
        if ("direct".equals(setting))return env;
        StringBuilder bypass = new StringBuilder("localhost,127.0.0.0/8,127.0.0.1,::1");
        if(!"system".equals(setting)){
            env.put("HTTP_PROXY",setting);
            env.put("HTTPS_PROXY",setting);
            env.put("ALL_PROXY",setting);
            env.put("NO_PROXY",bypass.toString());
            return env;
        }
        try {
            ConnectivityManager cm = owner.getSystemService(ConnectivityManager.class);
            ProxyInfo p = cm == null ? null : cm.getDefaultProxy();
            if (p != null && android.net.Uri.EMPTY.equals(p.getPacFileUrl())) {
                String proxy = address(p.getHost(),p.getPort());
                if (!proxy.isEmpty()) {
                    env.put("HTTP_PROXY", proxy);
                    env.put("HTTPS_PROXY", proxy);
                    for (String name : p.getExclusionList()) {
                        if (name != null && !name.isEmpty())
                            bypass.append(',').append(name.startsWith("*.") ? name.substring(2) : name);
                    }
                }
            }
        } catch (RuntimeException unavailable) { /* No direct static proxy. */ }
        if (env.containsKey("HTTP_PROXY")) env.put("NO_PROXY", bypass.toString());
        return env;
    }
}
