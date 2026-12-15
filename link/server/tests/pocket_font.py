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
    def choose(file):
        page.click('#chooseFont')
        with page.expect_file_chooser() as wait:
            page.click('#importFont')
        wait.value.set_files(file)
    def active():
        return page.evaluate("""()=>document.documentElement.classList.contains('custom-face') &&
            Array.from(document.fonts).some(f=>f.family.includes('Pocket YaHei')&& f.status==='loaded')""")
    choose({"name":"bad.ttc","mimeType":"font/collection","buffer":b"ttcf"+bytes(96)})
    page.locator('#notice').filter(has_text="32 MiB").wait_for(timeout=4000)
    assert not active()
    choose(font)
    page.wait_for_timeout(1000)
    print(engine.name, "font result",page.locator("#notice").text_content(),errors,flush=True)
    page.locator('html.custom-face').wait_for(timeout=8000)
    assert active() and not errors
    assert page.locator('#welcome').evaluate('x=>x.scrollWidth<=x.clientWidth+1')
    page.reload()
    page.locator('html.custom-face').wait_for(timeout=8000)
    assert active()
    print(engine.name, page.locator("body").evaluate("n=>getComputedStyle(n).fontFamily"),flush=True)
    page.click('#chooseFont')
    page.click('#restoreFont')
    page.locator('html:not(.custom-face)').wait_for(timeout=4000)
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
