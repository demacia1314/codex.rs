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
    private static volatile boolean system = true;

    static boolean useSystem(){return system;}

    static String preference(Context owner, String choice) {
        SharedPreferences p = owner.getSharedPreferences("pocket", Context.MODE_PRIVATE);
        if ("direct".equals(choice) || "system".equals(choice)) {
            p.edit().putBoolean("disableProxy","direct".equals(choice)).apply();
        }
        system = !p.getBoolean("disableProxy", false);
        return system ? "system" : "direct";
    }

    static HttpURLConnection open(URL url) throws IOException {
        String host = url.getHost();
        boolean loopback = "localhost".equalsIgnoreCase(host) || "127.0.0.1".equals(host)
                || "[::1]".equals(host);
        return (HttpURLConnection)(system && !loopback ? url.openConnection()
                : url.openConnection(Proxy.NO_PROXY));
    }

    private static String address(String host, int port) {
        if (host == null || host.isEmpty() || port < 1 || port > 65535) return "";
        try {
            return new URI("http", null, host, port, null, null, null).toASCIIString();
        } catch (URISyntaxException invalid) { return ""; }
    }

    static String select(String origin) {
        if (!system) return "";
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
        if (!system) return env;
        StringBuilder bypass = new StringBuilder("localhost,127.0.0.1,::1");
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
