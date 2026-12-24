"""Upgrade a previously cached bearer-only PWA through an isolated HTTPS relay.

Run pocket_upgrade.py SERVER [previous/pocket] with a saved pre-cookie web
bundle for a full UI run. A minimal cache-first shell exercises the same
login contract if the previous bundle isn't present. To test a signed-in
cookie installation use SERVER previous/pocket --cookie instead.
"""
from contextlib import closing
from pathlib import Path
import secrets
import sqlite3
import sys
import tempfile
import time
from urllib.parse import urlsplit

from playwright.sync_api import sync_playwright
from pocket_sessions import Gateway, gateway, relay, rpc

PREVIOUS=Path(sys.argv[2]).resolve() if len(sys.argv)>2 else None
RETIRE=Path(__file__).resolve().parents[2]/'deploy'/'retire-pocket.js'
SHELL=b"""<!doctype html><meta charset=utf-8>
<meta name=viewport content="width=device-width,initial-scale=1">
<style>input,button{font:16px sans-serif;display:block;height:48px;margin:18px}</style>
<input id=user><input id=pass type=password>
<button id=login>Sign in</button><script src=app.js></script>"""
LEGACY=b"""
let session={},connected=false;
async function rpc(body){
  const r=await fetch('../api',{method:'POST',credentials:'omit',cache:'no-store',redirect:'error',
    headers:{'Authorization':'Bearer '+(session.token||''),'Content-Type':'application/json'},
    body:JSON.stringify({...body,web:true})});
  if(!r.ok)throw new Error(String(r.status));
  return r.json();
}
let since,timer;
async function refresh(){
  clearTimeout(timer);
  since=(await rpc({op:'sync',cursor:since})).cursor;
  connected=true;
  timer=setTimeout(refresh,300);
}
document.querySelector('#login').onclick=async()=>{
  session=await rpc({op:'login',user:user.value,password:pass.value,label:'iPhone'});
  sessionStorage.setItem('pocket',JSON.stringify(session));await refresh();
};
navigator.serviceWorker.register('./sw.js');
"""
OLD_WORKER=b"""
const name='pocket:'+new URL('./',location.href).pathname+':old';
self.oninstall=e=>e.waitUntil(caches.open(name).then(c=>c.addAll(['./','app.js'])));
self.onfetch=e=>{if(e.request.method==='GET')
 e.respondWith(caches.open(name).then(c=>c.match(e.request)).then(r=>r||fetch(e.request)));};
"""


class Site(Gateway):
    mode='old'
    def forward(self):
        path=urlsplit(self.path).path
        if self.command!='GET' or Site.mode=='current' or not path.startswith('/app/'):
            return super().forward()
        name=path[5:] or 'index.html'
        if Site.mode=='retire':
            if name!='sw.js':
                return self.send_error(410)
            data=RETIRE.read_bytes()
        elif PREVIOUS is not None and '/' not in name and '\\' not in name and (PREVIOUS/name).is_file():
            data=(PREVIOUS/name).read_bytes()
        elif PREVIOUS is None and name in ('app.js','sw.js','index.html'):
            data={'app.js':LEGACY,'sw.js':OLD_WORKER,'index.html':SHELL}[name]
        else:
            return self.send_error(404)
        mime={'.js':'application/javascript','.html':'text/html','.css':'text/css',
              '.webmanifest':'application/manifest+json','.png':'image/png','.svg':'image/svg+xml'}[Path(name).suffix]
        self.send_response(200)
        self.send_header('Content-Type',mime)
        self.send_header('Cache-Control','no-store')
        self.send_header('Content-Length',str(len(data)))
        self.end_headers()
        self.wfile.write(data)


def check(engine,url,folder,when):
    secret=secrets.token_hex(12)
    opts=dict(is_mobile=True,has_touch=True,viewport={'width':402,'height':874},
              locale='zh-CN',ignore_https_errors=True)
    if engine.name=='chromium':
        opts['args']=['--ignore-certificate-errors']
    profile=folder/'profile'
    errors=[]
    with relay(Path(sys.argv[1]).resolve(),folder) as admin_secret:
        admin=rpc({},'login',user='admin',password=admin_secret,admin=True,label='Test admin')
        pc=rpc({},'register',user='alex',password=secret,label='Studio',invite=rpc(admin,'invite')['code'])
        Site.mode='old'
        context=engine.launch_persistent_context(profile,**opts)
        try:
            p=context.pages[0] if context.pages else context.new_page()
            p.on('pageerror',lambda e:errors.append(str(e)))
            p.set_default_timeout(11000)
            p.goto(url)
            assert p.evaluate("""()=>Promise.race([navigator.serviceWorker.ready.then(()=>true),
                new Promise(resolve=>setTimeout(()=>resolve(false),9000))])"""),'Old worker not active'
            p.reload()
            p.wait_for_function('!!navigator.serviceWorker.controller')
            def login():
                p.fill('#user','alex')
                p.fill('#pass',secret)
                p.tap('#login')
                p.wait_for_function("!!(session.token || session.cookie) && connected",timeout=8000)
                if when=='cold':
                    print(engine.name,'launch loaded',p.evaluate("typeof pocketBuild==='undefined'?'previous':pocketBuild"),flush=True)
            if when=='before':
                login()
            if when=='cold':
                context.close()
            Site.mode='retire' if when=='retire' else 'current'
            if when=='cold':
                context=engine.launch_persistent_context(profile,**opts)
                p=context.pages[0] if context.pages else context.new_page()
                p.on('pageerror',lambda e:errors.append(str(e)))
                p.goto(url)
                # No manual update request or forced refresh. This path starts
                # with only the cache-first worker from the older app.
                p.wait_for_function("!!navigator.serviceWorker.controller")
                login()
            else:
                assert p.evaluate("""async()=>{
                    const swarm=navigator.serviceWorker;
                    const prior=swarm.controller;
                    const registration=await swarm.getRegistration();
                    await registration.update();
                    for(let j=0;j<120;j++){
                      const now=swarm.controller;
                      const keys=(await caches.keys()).filter(k=>k.startsWith('pocket:'));
                      if(!await swarm.getRegistration() && !keys.length)return true;
                      if(now && now!==prior && now.state==='activated' && keys.length===1 &&
                          !keys[0].endsWith('-7') && !keys[0].endsWith('old'))return true;
                      await new Promise(r=>setTimeout(r,80));
                    }
                    return false;
                }"""),'Worker did not activate'
            if when=='retire':
                assert p.evaluate("async()=>!(await navigator.serviceWorker.getRegistration())")
                assert p.evaluate("async()=>!(await caches.keys()).some(k=>k.startsWith('pocket:/app/'))")
                print(engine.name,'old origin worker + cache retired',flush=True)
                return
            if when=='after':
                login()
            elif when=='before':
                p.evaluate("()=>{refresh();}")
            prior=p.evaluate('session.id')
            started=time.monotonic()
            for _ in range(65 if when=='cold' else 22):
                if context.cookies():break
                p.wait_for_timeout(100)
            elapsed=round((time.monotonic()-started)*1000)
            if not context.cookies():
                print(engine.name,when,Gateway.calls[:12],p.evaluate("() => caches.keys()"),flush=True)
            assert any(c['name']=='__Host-codex-rs-pocket' for c in context.cookies()),'Cookie handoff failed'
            assert not errors,errors
        finally:
            context.close()
        ctx=engine.launch_persistent_context(profile,**opts)
        try:
            p=ctx.pages[0] if ctx.pages else ctx.new_page()
            p.on('pageerror',lambda e:errors.append(str(e)))
            p.goto(url)
            p.wait_for_function('typeof signedIn==="function" && connected && session.cookie',timeout=9000)
            assert p.evaluate("!sessionStorage.pocket && !session.token && session.id") == prior
            assert Gateway.calls.count('login')==1
            with closing(sqlite3.connect(folder/'link.sqlite3')) as db:
                assert db.execute("select count(*),count(binding) from devices d join device_profiles p on p.device=d.id where owner='alex'").fetchone()==(2,1)
            assert not errors,errors
            assert len(rpc(pc,'sync')['devices'])==2
            print(engine.name,'login',when,'cookie delay after connected (ms)',elapsed,'stable device after process restart, 0 extra registrations',flush=True)
        finally:
            ctx.close()


def check_signed_in(engine, url, folder):
    """Upgrade a signed-in HTTPS installation, preserving its cookie and ID."""
    opts = dict(is_mobile=True, has_touch=True, viewport={"width": 402, "height": 874},
                ignore_https_errors=True, locale="zh-CN")
    if engine.name == "chromium":
        opts["args"] = ["--ignore-certificate-errors"]
    password = secrets.token_hex(16)
    with relay(Path(sys.argv[1]).resolve(), folder) as secret:
        operator = rpc({}, "login", user="admin", password=secret, admin=True, label="Upgrade QA")
        Site.mode = "old"
        ready = "session.cookie && !!session.id && connected && devices.length===1"
        for phase in ("register", "update", "restart", "restart_again"):
            ctx = engine.launch_persistent_context(folder / "profile", **opts)
            try:
                page = ctx.pages[0] if ctx.pages else ctx.new_page()
                page.set_default_timeout(18000)
                page.goto(url, wait_until="domcontentloaded")
                if phase == "register":
                    original = page.evaluate("pocketBuild")
                    page.tap("#register")
                    page.fill("#user", "testmember")
                    if page.locator("#email").is_visible():
                        page.fill("#email", "testmember@example.com")
                    page.fill("#pass", password)
                    page.fill("#invite", rpc(operator, "invite")["code"])
                    page.tap("#login")
                    page.wait_for_function(ready)
                    identity = page.evaluate("[session.id,storage.get('install')]")
                    page.evaluate("async()=>!!(await navigator.serviceWorker.ready).active")
                    Site.mode = "current"
                    continue
                page.wait_for_function(ready)
                assert page.evaluate("[session.id,storage.get('install')]") == identity
                if phase == "update":
                    # A cache can exist before addAll has finished. Wait until the
                    # active controller itself reports the replacement version.
                    replacement = page.evaluate("""async original=>{
                      const sw=navigator.serviceWorker;
                      const reg=await sw.ready;
                      await reg.update();
                      let confirmed;
                      function identify(e){
                        if(e.source===sw.controller && e.data?.newBuild && e.data.newBuild!==original)
                          confirmed=e.data.newBuild;
                      }
                      sw.addEventListener('message',identify);
                      try{
                        const start=performance.now();
                        while(performance.now()-start<15000){
                          if(sw.controller?.state==='activated' && !reg.installing && !reg.waiting)
                            sw.controller.postMessage({checkBuild:original});
                          await new Promise(done=>setTimeout(done,50));
                          if(confirmed)return confirmed;
                        }
                      }finally{sw.removeEventListener('message',identify);}
                    }""", original)
                    assert replacement and replacement != original
                else:
                    assert page.evaluate("pocketBuild") == replacement
            finally:
                ctx.close()
        assert Gateway.calls.count("register") == 1 and "login" not in Gateway.calls
        with closing(sqlite3.connect(folder / "link.sqlite3")) as db:
            assert db.execute("SELECT count(*) FROM devices WHERE owner='testmember'").fetchone() == (1,)
        print(engine.name, original, "to", replacement, "two restarts, same device, no sign-in", flush=True)


if __name__=='__main__':
    with sync_playwright() as pw:
        for engine in (pw.webkit,pw.chromium):
            if '--cookie' in sys.argv[3:]:
                assert PREVIOUS is not None and (PREVIOUS/'sw.js').is_file()
                Gateway.calls.clear()
                with tempfile.TemporaryDirectory() as directory:
                    folder=Path(directory)
                    with gateway(folder,Site) as url:
                        check_signed_in(engine,url,folder)
                continue
            for when in ('cold','before','after','retire'):
                Gateway.calls.clear()
                with tempfile.TemporaryDirectory() as directory:
                    folder=Path(directory)
                    with gateway(folder,Site) as url:
                        check(engine,url,folder,when)
