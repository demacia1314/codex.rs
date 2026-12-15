"""Optional offline UI test. Accepts a locally installed font path, never a URL."""
import functools
import http.server
from pathlib import Path
import sys
import threading
from playwright.sync_api import sync_playwright

class Quiet(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *args):
        pass

def check(engine, root, font):
    browser = engine.launch()
    page = browser.new_page(viewport={"width":375, "height":812},locale="zh-CN",
                            is_mobile=True, has_touch=True, service_workers="block")
    errors, posts = [], []
    page.on("pageerror",lambda err:errors.append(str(err)))
    page.on("console",lambda msg:print("console",msg.text[:240]) if msg.type == "error" else None)
    page.on("request",lambda req:posts.append(req.method) if req.method != 'GET' else None)
    page.goto(root)
    assert not page.locator('#chooseFont,#importFont,#restoreFont').count()
    # Seed the exact former storage format. The local file is attached to a
    # test-only input. No font asset is copied into the project or uploaded.
    def seed(valid):
        page.evaluate("""() => {
            const input=document.createElement('input');
            input.type='file'; input.id='fixture'; input.hidden=true;
            document.body.append(input);
        }""")
        if valid:
            page.locator('#fixture').set_input_files(font)
        page.evaluate("""async valid => {
            const key='pocket-face:'+location.pathname;
            let bytes=new ArrayBuffer(0);
            if(valid){
                const raw=await document.querySelector('#fixture').files[0].arrayBuffer();
                bytes=await new Promise((resolve,reject)=>{
                    const job=new Worker('typeface.js');
                    job.onmessage=e=>{job.terminate();resolve(e.data);};
                    job.onerror=reject;
                    job.postMessage(raw,[raw]);
                });
                if(!bytes?.byteLength)throw Error('font extraction');
            }
            await new Promise((resolve,reject)=>{
                const open=indexedDB.open(key,1);
                open.onerror=reject;
                open.onupgradeneeded=()=>open.result.createObjectStore('face');
                open.onsuccess=()=>{
                    const db=open.result;
                    const tx=db.transaction('face','readwrite');
                    tx.objectStore('face').put(bytes,0);
                    tx.oncomplete=()=>{db.close();localStorage.setItem(key,'on');resolve();};
                    tx.onabort=reject;
                };
            });
        }""",valid)
        page.reload()
    def active():
        return page.evaluate("""()=>document.documentElement.classList.contains('custom-face') &&
            Array.from(document.fonts).some(f=>f.family.includes('Pocket YaHei')&& f.status==='loaded')""")
    assert not active()
    seed(False)
    page.wait_for_function("!localStorage.getItem('pocket-face:'+location.pathname)")
    assert not active()
    seed(True)
    page.locator('html.custom-face').wait_for(timeout=8000)
    assert active() and not errors
    assert page.locator('#welcome').evaluate('x=>x.scrollWidth<=x.clientWidth+1')
    page.reload()
    page.locator('html.custom-face').wait_for(timeout=8000)
    assert active()
    print(engine.name, page.locator("body").evaluate("n=>getComputedStyle(n).fontFamily"),flush=True)
    page.evaluate("localStorage.removeItem('pocket-face:'+location.pathname)")
    page.reload()
    page.wait_for_timeout(300)
    assert not active() and not errors and not posts, (errors, posts)
    browser.close()
    print(engine.name, "bad file, valid face, reload, reset, zero uploads OK",flush=True)

if __name__ == "__main__":
    font=Path(sys.argv[1]).resolve(strict=True)
    source=Path(__file__).resolve().parents[2]/'pocket'
    server=http.server.ThreadingHTTPServer(("127.0.0.1",0),functools.partial(Quiet,directory=source))
    threading.Thread(target=server.serve_forever,daemon=True).start()
    try:
        with sync_playwright() as pw:
            for engine in [pw.webkit,pw.chromium]:
                check(engine,f"http://127.0.0.1:{server.server_port}/",font)
    finally:
        server.shutdown()
        server.server_close()
