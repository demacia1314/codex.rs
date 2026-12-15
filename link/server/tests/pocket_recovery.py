"""Exercise authenticated cold loads from the cached app, with repeated outages."""
import http.server
import json
import threading
from urllib.parse import urlsplit
from playwright.sync_api import sync_playwright, expect
from pocket_offline import Shell


class Origin(Shell):
    online = True
    good = failures = 0

    def do_POST(self):
        assert self.path == "/api"
        assert self.headers['Authorization'] == 'Bearer local-test'
        data = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
        assert data['op'] == "sync" and data["web"]
        ready = Origin.online
        response = json.dumps(dict(devices=[dict(id='test',label='Loopback',online=True,
                              connected=True,level=2,user='test')],revision=1,cursor=1)).encode() if ready else b""
        if ready:
            Origin.good += 1
        else:
            Origin.failures += 1
        try:
            self.send_response(200 if ready else 503)
            self.send_header("Content-Length",str(len(response)))
            self.send_header("Content-Type","application/json")
            self.end_headers()
            self.wfile.write(response)
        except ConnectionError:
            pass

    def do_GET(self):
        if not Origin.online:
            self.send_error(503)
            return
        if self.path.startswith('/app/'):
            self.path=self.path[4:]
        super().do_GET()


def check(engine, url, cycles=12):
    Origin.online=True
    Origin.good=Origin.failures=0
    browser = engine.launch()
    errors=[]
    failures=[]
    try:
        page=browser.new_page(viewport=dict(width=390,height=844),is_mobile=True,has_touch=True,locale='zh-CN')
        page.set_default_timeout(6800)
        page.on('pageerror',lambda exc:errors.append(str(exc)))
        page.on('requestfailed',lambda r: failures.append((urlsplit(r.url).path,r.failure)))
        page.add_init_script("""window.exposedLogin=false;
            window.addEventListener('DOMContentLoaded',()=>{
                const frame=()=>{
                    if(sessionStorage.pocket && document.querySelector('#login')?.getBoundingClientRect().height)
                        window.exposedLogin=true;
                    requestAnimationFrame(frame);
                };
                requestAnimationFrame(frame);
            });""")
        page.goto(url)
        page.evaluate("navigator.serviceWorker.ready.then(()=>true)")
        page.evaluate("sessionStorage.pocket=JSON.stringify({user:'test',token:'local-test',id:'web'})")
        page.reload()
        page.wait_for_selector('#starts button')
        assert page.evaluate('!!navigator.serviceWorker.controller')
        # Navigation can start while document.visibilityState is still visible.
        # Neither a queued heartbeat nor a stale callback may issue another read.
        before=page.evaluate("""async() => {
            let called=0;
            const original=window.fetch, old=generation;
            window.fetch=(...args)=>{called++;return original(...args)};
            dispatchEvent(new Event("beforeunload"));
            await pollOnce(old);
            await new Promise(r=>setTimeout(r,140));
            window.fetch=original;
            return [called,!!navigationTimer,!!session.token];
        }""")
        assert before==[0,True,True],before
        good=Origin.good
        page.wait_for_function("!navigationTimer && connected")
        page.wait_for_function("!poll.signal.aborted")
        assert Origin.good>good
        for n in range(cycles):
            if n%3==1:
                page.evaluate("window.dispatchEvent(new Event('offline'))")
            Origin.online=False
            page.reload()
            expect(page.locator('#subtitle')).to_contain_text('重连中')
            assert page.evaluate("!window.exposedLogin && !!sessionStorage.pocket && !connected")
            Origin.online=True
            if n%4:
                page.evaluate("window.dispatchEvent(new Event('online'))")
            page.wait_for_selector('#starts button')
            assert page.evaluate("!window.exposedLogin && connected && session.user==='test'")
        assert Origin.good>=cycles+1 and Origin.failures>=cycles
        print(engine.name,urlsplit(url).path,cycles,'recoveries',Origin.good,'online',Origin.failures,'offline',
              'transport cancellations',len(failures),'page errors',errors,flush=True)
        assert not errors,errors
    finally:
        browser.close()


if __name__ == '__main__':
    with http.server.ThreadingHTTPServer(('127.0.0.1',0),Origin) as server, sync_playwright() as pw:
        threading.Thread(target=server.serve_forever,daemon=True).start()
        try:
            for runner in (pw.webkit,pw.chromium):
                for path in ('/','/app/'):
                    check(runner,f'http://127.0.0.1:{server.server_port}'+path)
        finally:
            server.shutdown()
