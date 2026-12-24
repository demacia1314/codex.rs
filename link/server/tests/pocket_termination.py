"""End isolated Playwright browsers without a graceful cookie-store flush.

Run on Windows with Python psutil and the prerequisites of pocket_sessions.py.
This tests process loss on the host, not a real iPhone or a Safari lifecycle.
"""
import argparse
from contextlib import closing, suppress
import os
from pathlib import Path
import secrets
import sqlite3
import tempfile

from playwright.sync_api import Error, expect, sync_playwright
import psutil

from pocket_sessions import Gateway, gateway, relay, rpc


def stop_profile(profile):
    """Only stop the new browser under this test runner, with this exact profile."""
    cache = Path(os.environ.get("PLAYWRIGHT_BROWSERS_PATH",
                                Path.home() / "AppData/Local/ms-playwright")).resolve()
    assert profile.name == "crash-profile" and profile.parent.name.startswith("pocket-crash-")
    candidates = []
    for process in psutil.Process().children(recursive=True):
        with suppress(psutil.NoSuchProcess):
            if (Path(process.exe()).resolve().is_relative_to(cache)
                    and process.name() in ("Playwright.exe", "chrome-headless-shell.exe", "chrome.exe")
                    and process.parent().name() == "node.exe"
                    and any(arg.split("=", 1)[-1] == str(profile) for arg in process.cmdline())):
                candidates.append(process)
    if len(candidates) != 1:
        raise RuntimeError("Couldn't identify exactly one disposable Playwright instance")
    browser, = candidates
    workers = []
    for child in browser.children(recursive=True):
        with suppress(psutil.NoSuchProcess):
            if Path(child.exe()).resolve().is_relative_to(cache):
                workers.append(child)
    for process in workers + [browser]:
        with suppress(psutil.NoSuchProcess):
            process.kill()
    _, alive = psutil.wait_procs(workers + [browser], timeout=5)
    assert not alive


def test_case(engine, root, url, exe, mode, delay_ms=0):
    profile = root / "crash-profile"
    username = "qa_" + engine.name
    password = secrets.token_hex(12)
    Gateway.available = True
    Gateway.calls.clear()
    contexts = []

    def launch():
        ctx = engine.launch_persistent_context(profile, viewport={"width": 402, "height": 874},
                                               is_mobile=True, has_touch=True,
                                               ignore_https_errors=True, locale="zh-CN")
        contexts.append(ctx)
        ctx.set_default_timeout(18000)
        page = ctx.pages[0] if ctx.pages else ctx.new_page()
        page.add_init_script("""Object.defineProperty(navigator,'standalone',{value:true});
          window.sawForm=false;
          document.addEventListener('DOMContentLoaded',()=>{
            function frame(){
              if(document.querySelector('#auth')?.offsetHeight)window.sawForm=true;
              requestAnimationFrame(frame);
            }
            frame();
          });""")
        page.goto(url, wait_until="domcontentloaded")
        return ctx, page

    def close_forcibly(ctx):
        stop_profile(profile)
        with suppress(Error):
            ctx.close()

    ready = "connected && session.cookie && !!session.id && devices.length>0"
    signed_out = mode in ("logout", "offline_logout", "revoke")
    try:
        with relay(exe, root) as admin_key:
            admin = rpc({}, "login", admin=True, user="admin", password=admin_key, label="Crash QA")
            invite = rpc(admin, "invite")["code"]
            ctx, page = launch()
            page.tap("#register")
            if page.locator("#email").is_visible():
                page.fill("#email", "member@example.com")
            page.fill("#invite", invite)
            page.fill("#user", username)
            page.fill("#pass", password)
            page.tap("#login")
            page.wait_for_function(ready)
            device, install = page.evaluate("[session.id,storage.get('install')]")
            assert page.evaluate("""async()=>{const row=await startStore(row=>row);
                return !!row.privateKey && !row.privateKey.extractable &&
                    row.privateKey.usages.join(',')==='sign' && !session.token &&
                    !document.cookie.includes('__Host-codex-rs-pocket=')}""")
            if mode == "reload":
                page.reload(wait_until="domcontentloaded")
                page.wait_for_function(ready)
            elif mode == "tab":
                other = ctx.new_page()
                other.goto(url, wait_until="domcontentloaded")
                other.wait_for_function(ready)
            elif mode == "repeat":
                for _ in range(3):
                    close_forcibly(ctx)
                    ctx, page = launch()
                    page.wait_for_function(ready)
                    assert page.evaluate("id => session.id===id && !sawForm", device)
            elif mode in ("logout", "offline_logout"):
                Gateway.available = mode == "logout"
                page.tap('#homeTabs [data-tab="me"]')
                page.locator("#starts .roster").filter(has_text="退出登录").tap()
                page.tap("#applyAction")
                expect(page.locator("#auth")).to_be_visible()
            elif mode == "revoke":
                rpc(admin, "adminRevoke", device=device)
            elif delay_ms:
                page.wait_for_timeout(delay_ms)
            close_forcibly(ctx)
            Gateway.available = True
            ctx, page = launch()
            if signed_out:
                expect(page.locator("#auth")).to_be_visible()
                page.wait_for_function("!restoring && !signedIn() && !storage.get('signout') && !storage.get('device')")
                assert page.evaluate("""async()=>{const row=await startStore(row=>row);
                    return !!row && !row.id && !row.privateKey && !row.signout;}""")
            else:
                page.wait_for_function(ready)
                assert page.evaluate("""([id, install])=>session.id===id && !sawForm &&
                    storage.get('install')===install && storage.get('device')===id""", [device, install])
            with closing(sqlite3.connect(root / "link.sqlite3")) as db:
                count = db.execute("SELECT count(*) FROM devices WHERE owner=?", (username,)).fetchone()[0]
                assert count == (0 if signed_out else 1), (count, mode)
            assert Gateway.calls.count("register") == 1 and "login" not in Gateway.calls
            print(engine.name, mode, delay_ms, "ms", "device count", count, flush=True)
    finally:
        Gateway.available = True
        for ctx in reversed(contexts):
            with suppress(Error):
                ctx.close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path)
    parser.add_argument("--delays", type=int, nargs="+", default=[0, 500, 3000])
    args = parser.parse_args()
    if os.name != "nt":
        parser.error("The process and profile guards in this test require Windows")
    cases = [("interrupt", ms) for ms in args.delays] + [
        (name, 0) for name in ("reload", "tab", "repeat", "logout", "offline_logout", "revoke")
    ]
    with sync_playwright() as pw:
        for engine in (pw.webkit, pw.chromium):
            for mode, delay in cases:
                with tempfile.TemporaryDirectory(prefix="pocket-crash-") as tmp:
                    folder = Path(tmp)
                    with gateway(folder) as url:
                        test_case(engine, folder, url, args.server.resolve(), mode, delay)
