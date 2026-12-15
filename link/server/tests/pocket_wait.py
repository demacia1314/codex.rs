"""Delayed private subscriptions. No relay, browser account or paid calls."""
import functools
import http.server
import os
from pathlib import Path
import threading
from playwright.sync_api import sync_playwright, expect

from pocket_pressure import Static

BOOT = r"""() => {
  session={token:'local'};
  const seen=window.seen=[], pending=window.requests=[];
  rpc=body=>{
    seen.push(body);
    return new Promise(resolve=>pending.push(view=>resolve({
      device:body.device,pin:body.pin,cursor:'71',revision:42,
      devices:[{id:'desktop',label:'Studio',connected:true,online:true,level:window.level||2}],
      view
    })));
  };
  window.loading = {independent:true,loading:true,threads:[{id:'a',title:'Alpha'},{id:'b',title:'Beta'}]};
  window.complete=id=>({independent:true,thread:id,rows:[{text:'reply-'+id}],threads:loading.threads});
  select('desktop','a');
  pending.shift()(loading);
}"""


def run(browser, base, w, h):
    b = browser.launch()
    try:
        page = b.new_page(viewport={"width":w, "height":h}, has_touch=True, is_mobile=True,
                          locale="zh-CN" if w < h else "en-US", service_workers="block")
        errors = []
        page.on("pageerror", lambda e: errors.append(str(e)))
        page.clock.install()
        page.goto(base)
        page.evaluate(BOOT)
        expect(page.locator("#syncWait")).to_be_visible()
        expect(page.locator("#welcome")).to_be_hidden()
        assert page.evaluate("!active && read.thread==='a' && revision==null")
        for number, advance in [(1,5200),(2,10100)]:
            page.clock.fast_forward(advance)
            assert page.evaluate("seen.filter(x=>x.refresh).length")==number
            assert page.evaluate("seen.at(-1).pin==='a' && seen.at(-1).cursor==null")
            page.evaluate("requests.at(-1)(loading)")
        page.clock.fast_forward(10200)
        expect(page.locator("#retrySync")).to_be_visible()
        assert page.evaluate("""() => {
            const r=retrySync.getBoundingClientRect();
            return r.height>=44 && r.width>=44 && r.bottom<=innerHeight &&
              r.left>=0 && r.right<=innerWidth && document.body.scrollWidth<=innerWidth;
        }""")
        if "POCKET_SCREENS" in os.environ:
            out = Path(os.environ["POCKET_SCREENS"])
            page.screenshot(path=out / f"pocket-{browser.name}-timeout-{w}.png")
        page.clock.fast_forward(30000)
        assert page.evaluate("seen.filter(x=>x.refresh).length===2")
        assert page.evaluate("""$('#title').textContent==='Alpha' &&
             !document.body.classList.contains('running') &&
             $('#state').textContent===t('等待重试','Waiting for retry')""")
        page.tap("#retrySync")
        assert page.evaluate("seen.at(-1).refresh && retrySync.hidden && document.body.classList.contains('running')")
        page.evaluate("requests.at(-1)(complete('a'))")
        expect(page.locator("#rows")).to_contain_text("reply-a")
        assert page.evaluate("!read && syncWait.hidden")
        # Switching away cancels both the current read and its timers.
        page.evaluate("""() => {
          promptBox.value='saved';changeDraft(); select('desktop','b');
          window.old=read; window.late=requests.at(-1);
          select('desktop','a');requests.at(-1)(complete('a'));
        }""")
        page.evaluate("late(complete('b')); scheduleRead(old)")
        page.clock.fast_forward(28000)
        assert page.evaluate("""view.thread==='a' && promptBox.value==='saved' && !read &&
          rows.innerText.includes('reply-a') && seen.filter(x=>x.refresh).length===3""")
        # A manual retry is offered as soon as the host reports unavailability.
        page.evaluate("select('desktop','b');requests.at(-1)({...loading,loading:false,unavailable:true})")
        expect(page.locator("#retrySync")).to_be_visible()
        page.tap("#retrySync")
        page.evaluate("requests.at(-1)(loading)")
        assert page.evaluate("read && read.thread==='b' && !read.attempts")
        page.evaluate("window.dispatchEvent(new Event('pagehide'))")
        page.clock.fast_forward(35000)
        page.evaluate("window.dispatchEvent(new Event('online'))")
        expect(page.locator("#retrySync")).to_be_visible()
        assert page.evaluate("seen.filter(x=>x.refresh).length===4")
        page.evaluate("window.level=1;requests.at(-1)(complete('b'))")
        page.clock.fast_forward(30000)
        assert page.evaluate("""!read && !active && !drafts.size && !rows.innerText &&
              seen.every(x=>x.op==='sync') && seen.filter(x=>x.refresh).length===4""")
        assert not errors,errors
        print(browser.name,w,h,"read retries, timeout, resume, switch and revocation passed",flush=True)
    finally:
        b.close()


if __name__=="__main__":
    root=Path(__file__).resolve().parents[2]/"pocket"
    server=http.server.ThreadingHTTPServer(("127.0.0.1",0),functools.partial(Static,directory=root))
    threading.Thread(target=server.serve_forever,daemon=True).start()
    try:
        with sync_playwright() as pw:
            for browser in (pw.webkit,pw.chromium):
                for w,h in [(320,640),(740,300)]:
                    run(browser,f"http://127.0.0.1:{server.server_port}/",w,h)
    finally:
        server.shutdown()
        server.server_close()
