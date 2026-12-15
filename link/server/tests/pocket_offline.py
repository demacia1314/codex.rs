"""Exercise home-screen launches after a real server outage, without request interception."""
import hashlib
import http.server
import threading
from pathlib import Path
from playwright.sync_api import sync_playwright


PUBLIC = Path(__file__).resolve().parents[2] / 'pocket'
ASSETS = ('', 'app.js', 'home.js', 'app.css', 'voice.js', 'typeface.js', 'font.js',
          'pixels.svg', 'theme.js', 'manifest.webmanifest', 'icon.png', 'touch.png')


class Shell(http.server.SimpleHTTPRequestHandler):
    def __init__(self, *args, **kwargs):
        super().__init__(*args, directory=str(PUBLIC), **kwargs)

    def log_message(self, *args):
        pass

    def end_headers(self):
        # Force a service worker cache hit instead of an HTTP cache hit.
        self.send_header('Cache-Control', 'no-store')
        super().end_headers()


def check(browser):
    context = browser.new_context(viewport={'width':393, 'height':852}, is_mobile=True, has_touch=True)
    page = context.new_page()
    page.set_default_timeout(12000)
    errors = []
    page.on('pageerror', lambda e: errors.append(str(e)))
    with http.server.ThreadingHTTPServer(('127.0.0.1', 0), Shell) as server:
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        url = f'http://127.0.0.1:{server.server_port}/'
        try:
            page.goto(url, wait_until='domcontentloaded')
            # The registration can exist while install is still fetching the
            # shell. Wait for the active worker, then verify every cached byte.
            scope = page.evaluate("""() => Promise.race([
                navigator.serviceWorker.ready.then(registration => registration.scope),
                new Promise(resolve => setTimeout(() => resolve(null), 12000))
            ])""")
            assert scope == url, (scope, url)
            page.reload(wait_until='domcontentloaded')
            page.wait_for_function("!!navigator.serviceWorker.controller")
            cache = page.evaluate("""async() => {
                const names = (await caches.keys()).filter(x => x.startsWith('pocket:'));
                if (names.length !== 1) throw new Error('Unexpected cache count');
                const c = await caches.open(names[0]), hashes = {};
                for (const r of await c.keys()) {
                    const digest = await crypto.subtle.digest('SHA-256', await (await c.match(r)).arrayBuffer());
                    hashes[r.url] = [...new Uint8Array(digest)].map(x => x.toString(16).padStart(2, '0')).join('');
                }
                return hashes;
            }""")
            expected = {url + name: hashlib.sha256((PUBLIC / (name or 'index.html')).read_bytes()).hexdigest()
                        for name in ASSETS}
            assert cache == expected, cache
            print(browser.browser_type.name, 'verified', len(cache), 'cached shell files')
        finally:
            server.shutdown()
            thread.join(5)
    try:
        assert not page.evaluate("""async()=>{try{await fetch('/not-cached');return true}catch{return false}}""")
        page.reload(wait_until='domcontentloaded')
        page.locator('#login').wait_for(state='visible')
        page.close()
        cold = context.new_page()
        cold.on('pageerror', lambda e: errors.append(str(e)))
        cold.set_default_timeout(12000)
        cold.goto(url, wait_until='domcontentloaded')
        cold.locator('#login').wait_for(state='visible')
        cold.wait_for_function("!!navigator.serviceWorker.controller")
        assert not errors, errors
        print(browser.browser_type.name, 'offline PWA shell and API isolation passed')
    finally:
        context.close()


if __name__ == '__main__':
    with sync_playwright() as pw:
        for driver in (pw.webkit, pw.chromium):
            b=driver.launch()
            try:
                check(b)
            finally:
                b.close()
