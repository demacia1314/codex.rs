package icu.demacia1314.codex;

import java.io.*;
import java.net.*;
import java.nio.charset.StandardCharsets;

// Two simultaneous model requests: one stays healthy while Core drops
// successive streams before headers or during a long gap between events.
final class ResponsesCheck {
    private static final InetAddress LOCAL=InetAddress.getLoopbackAddress();
    private static void send(Socket s,String text)throws IOException{
        s.getOutputStream().write(text.getBytes(StandardCharsets.US_ASCII));
        s.getOutputStream().flush();
    }
    private static BufferedReader headers(Socket s,String status)throws IOException{
        s.setSoTimeout(4500);
        BufferedReader in=new BufferedReader(new InputStreamReader(s.getInputStream(),StandardCharsets.US_ASCII));
        String first=in.readLine();
        if(first==null || !first.startsWith(status))throw new AssertionError("Missing "+status);
        while(!in.readLine().isEmpty()){}
        return in;
    }
    private static Socket start(Responses proxy,boolean chunked)throws IOException {
        String config=proxy.provider().split("127\\.0\\.0\\.1:")[1];
        int port=Integer.parseInt(config.substring(0,config.indexOf('/')));
        Socket client=new Socket("127.0.0.1",port);
        send(client,"POST /v1/responses HTTP/1.1\r\nAuthorization: Bearer "+proxy.token+"\r\n"+
            (chunked?"Transfer-Encoding: chunked\r\n\r\n2\r\n{}\r\n0\r\n\r\n":"Content-Length: 2\r\n\r\n{}"));
        return client;
    }
    private static InputStream receive(Socket upstream,Socket client,boolean stream)throws IOException{
        BufferedReader body=headers(upstream,"POST /v1/responses ");
        if(body.read()!='{' || body.read()!='}')throw new AssertionError("Request body changed");
        if(stream){
            send(upstream,"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n: open\n\n");
            BufferedReader events=headers(client,"HTTP/1.1 200 ");
            if(!": open".equals(events.readLine()))throw new AssertionError("Stream stalled");
        }
        return upstream.getInputStream();
    }
    static void run()throws Exception{
        try(ServerSocket model=new ServerSocket(0,4,LOCAL);
            Responses proxy=new Responses(url->(HttpURLConnection)
                new URL("http",LOCAL.getHostAddress(),model.getLocalPort(),url.getFile()).openConnection(Proxy.NO_PROXY))) {
            proxy.route=new ModelPool.Profile("https://qa.invalid/v1","not-a-real-key");
            model.setSoTimeout(4500);
            // Retain a live request while abandoning more than the pool limit.
            try(Socket first=start(proxy,false);Socket keep=model.accept()){
                receive(keep,first,true);
                for(int i=0;i<10;i++){
                    try(Socket client=start(proxy,i%2==0);Socket upstream=model.accept()){
                        InputStream in=receive(upstream,client,i%4>=2);
                        client.shutdownOutput();
                        try {
                            if(in.read()!=-1)throw new AssertionError("Extra request data");
                        } catch(SocketException reset){/* reset also releases the stream */}
                    }
                }
                send(keep,": surviving\n\n");
                first.setSoTimeout(4500);
                if(first.getInputStream().read()!=':')throw new AssertionError("Unrelated stream was cancelled");
            }
        }
        System.out.println("Silent response cancellation and concurrent stream isolation OK");
    }
}
