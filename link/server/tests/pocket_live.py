"""Send from the browser to a real desktop Core while the model stream is open.

Run from the repository root on Windows with the path to codex-link-server.exe.
Only the model HTTP endpoint is simulated. Isolated local data is mandatory.
"""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import secrets
import socket
import subprocess
import sys
import tempfile
import threading
import time

from playwright.sync_api import sync_playwright
from pin_latency import rpc, test_binary
from upgrade import boot, FLAGS, HOST, PORT


class Model(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_POST(self):
        data = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        assert data["model"] == "mock-v1"
        received = [text["text"] for item in data["input"] if item.get("role") == "user"
                    for text in item["content"] if text.get("type") == "input_text"]
        self.server.inputs.append(received)
        index = len(self.server.inputs)
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()

        def event(name, **fields):
            payload = json.dumps(dict(type=name, **fields))
            self.wfile.write(f"event: {name}\ndata: {payload}\n\n".encode())
            self.wfile.flush()

        base = dict(id=f"resp_{index}", status="in_progress")
        event("response.created", response=base)
        count = received.count("mobile follow-up")
        assert count <= 3
        item = dict(id=f"msg_{index}", type="message", role="assistant", content=[])
        text = "Live stream" if count < 3 else "Follow-ups received"
        if self.server.stream:
            event("response.output_item.added", output_index=0, item=item)
            event("response.output_text.delta", item_id=item["id"], output_index=0,
                  content_index=0, delta=text)
        self.server.opened.set()
        # After a visible delta, a steer can cancel this HTTP response and
        # start a new request inside the same turn. Hold every request, not
        # just the first. Test both before and after the first visible delta.
        assert self.server.release.wait(60)
        try:
            item["content"] = [dict(type="output_text", text=text)]
            event("response.output_item.done", output_index=0, item=item)
            event("response.completed", response=dict(base, status="completed", output=[item]))
        except ConnectionError:
            if count == 3:
                raise


def send_while_busy(page, password, model):
    # Keep the actual relay CSP in force. WebKit's wait_for_function
    # internally uses eval for string predicates.
    def until(condition, arg=None, timeout=10):
        deadline = time.monotonic() + timeout
        while not page.evaluate(condition, arg):
            if time.monotonic() >= deadline:
                state = page.evaluate("""() => ({active,connected,busy:view.busy,
                    pending:!!pending, steer:canFollow('steer'), sent:window.sent?.length,
                    phase:view.phase, available:view.steerSupported,
                    rows:view.rows?.map(r=>r.text)})""")
                raise TimeoutError(condition, state, errors)
            page.wait_for_timeout(12)

    errors = []
    page.on("pageerror", lambda exc: errors.append(str(exc)))
    page.set_default_timeout(10000)
    page.goto(f"http://{HOST}:{PORT}/app/")
    page.fill("#user", "alex")
    page.fill("#pass", password)
    page.tap("#login")
    page.tap('#homeTabs [data-tab="devices"]')
    page.get_by_text("Studio PC", exact=False).first.tap()
    until("() => active && connected && !!pin && canFollow('steer')")
    # Hold the sender's POST response past the next tap. Only the relay poll
    # can unblock a second send while this request still has no response.
    page.evaluate("""() => {
        const real=window.fetch;
        window.sent=[];
        window.fetch=async (url,opts) => {
            const body=JSON.parse(opts?.body||'{}');
            if(body.op!=='send')return real(url,opts);
            sent.push(body.action);
            await real(url,opts);
            await new Promise(resolve=>setTimeout(resolve,4500));
            throw new TypeError('simulated response loss');
        };
    }""")
    for i in range(3):
        assert not model.release.is_set()
        page.fill("#prompt", "mobile follow-up")
        until("() => !document.getElementById('send').disabled")
        start = page.evaluate("performance.now()")
        page.tap("#send")
        until("n => window.sent.length===n && !pending", arg=i+1, timeout=4)
        delta = round(page.evaluate("performance.now()") - start)
        assert page.input_value("#prompt") == ""
        assert page.evaluate("view.busy && !view.queuedCount")
        print(page.context.browser.browser_type.name, "receipt", i+1, delta, "ms", flush=True)
        if i == 0:
            page.evaluate("refresh(true)")
    assert page.evaluate("""sent.every(a => a.steer && !a.queue && a.messageId &&
        !a.preferences && a.turn === sent[0].turn && a.thread === sent[0].thread)
        && new Set(sent.map(a=>a.messageId)).size===3""")
    model.release.set()
    until("() => !view.busy && view.rows.some(r=>r.text==='Follow-ups received')")
    until("() => view.rows.filter(r=>r.user && r.text==='mobile follow-up').length===3")
    assert page.locator("#pending article, .confirmed article").count() == 0
    # The menu is populated by the host, not by a separate mocked API.
    assert page.evaluate("typeof revision === 'string' && currentProject().name==='project'")
    page.tap("#create")
    page.locator(".projectRow[aria-current=true]").get_by_text("project",exact=True).wait_for()
    assert page.locator(".projectRow").count() == 2
    if os.getenv("POCKET_SCREENS"):
        page.screenshot(animations="disabled", path=str(Path(os.environ["POCKET_SCREENS"]) /
            f"projects-{page.context.browser.browser_type.name}.png"))
    page.locator(".projectRow").filter(has_text="notes").tap()
    until("() => active && connected && pin.startsWith('draft-') && !view.thread && currentProject()?.name==='notes'")
    assert page.evaluate("pin.endsWith('_p-'+view.projectId) && !view.rows.length")
    assert not errors, errors
    counts = [items.count("mobile follow-up") for items in model.inputs]
    assert counts[0] == 0 and counts[-1] == 3 and sorted(set(counts)) == counts, counts
    print("All receipts before model completion. Follow-ups by request", counts, flush=True)


def trial(engine, cmd, binary, park):
    with tempfile.TemporaryDirectory(prefix="isolated-pocket-", ignore_cleanup_errors=True) as home:
        key, password = secrets.token_hex(20), secrets.token_hex(10)
        subprocess.run([binary, "init-admin"], input=key.encode(), cwd=home,
                       creationflags=FLAGS, check=True)
        with boot(binary, home), ThreadingHTTPServer((HOST, 0), Model) as model:
            admin = rpc(None, "login", admin=True, user="admin", password=key, label="QA")
            pc = rpc(None, "register", user="alex", email="alex@example.com", label="Studio PC", password=password,
                     invite=rpc(admin, "invite")["code"])
            model.opened = threading.Event()
            model.release = threading.Event()
            model.stream = not park
            model.inputs = []
            threading.Thread(target=model.serve_forever, daemon=True).start()
            env = {k:v for k,v in os.environ.items()
                   if not k.startswith(("OPENAI_", "CHATGPT_", "CODEX_"))}
            env.update(LOCALAPPDATA=home, APPDATA=home, LINK_QA_DESKTOP=json.dumps(pc),
                       LINK_QA_MODEL_PORT=str(model.server_port), LINK_QA_PARK=str(park))
            browser = engine.launch()
            output = (Path(home) / "host-check.log").open("w+b")
            child = subprocess.Popen(cmd + ["--ignored", "--nocapture"], env=env,
                                     stdout=output, stderr=subprocess.STDOUT, creationflags=FLAGS)
            try:
                assert model.opened.wait(40) and child.poll() is None
                page = browser.new_page(locale="zh-CN", is_mobile=True, has_touch=True,
                                        viewport=dict(width=393, height=852))
                send_while_busy(page, password, model)
                (Path(home) / "checked").touch()
                assert child.wait(timeout=18) == 0
            finally:
                model.release.set()
                if child.poll() is None:
                    child.kill()
                    child.wait()
                output.seek(0)
                text = output.read().decode("utf-8", "replace")
                output.close()
                print(text, flush=True)
                browser.close()
                model.shutdown()
            assert "1 passed;" in text


if __name__ == "__main__":
    command = [test_binary(desktop=True), "loopback_phone_to_core"]
    with socket.socket() as probe:
        probe.bind((HOST, PORT))
    with sync_playwright() as pw:
        for idx, engine in enumerate((pw.webkit, pw.chromium)):
            trial(engine, command, Path(sys.argv[1]).resolve(), idx)
