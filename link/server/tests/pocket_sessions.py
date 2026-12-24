"""Isolated HTTPS session and device-list tests for the iOS web client.

Run with an absolute or relative Link server executable. Requires Playwright
(WebKit and Chromium) and cryptography. Only loopback addresses are used.
"""
from contextlib import closing, contextmanager
from datetime import datetime, timezone, timedelta
from http.client import HTTPConnection
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from ipaddress import ip_address
import json
import os
from pathlib import Path
import secrets
import socket
import sqlite3
import ssl
import subprocess
import sys
import tempfile
import threading
import time

from cryptography import x509
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import rsa
from playwright.sync_api import sync_playwright, expect

HOST, PORT = "127.0.0.1", 29186
FLAGS = getattr(subprocess, 'CREATE_NO_WINDOW', 0)


class Gateway(BaseHTTPRequestHandler):
    available = True
    calls = []
    cookie_flags = []

    def log_message(self, *args):
        pass

    def forward(self):
        body = self.rfile.read(int(self.headers.get('Content-Length', 0)))
        if self.command == 'POST':
            if self.path != '/api':
                return self.send_error(404)
            if not Gateway.available:
                return self.send_error(503)
            Gateway.calls.append(json.loads(body)["op"])
        with closing(HTTPConnection(HOST, PORT, timeout=20)) as c:
            c.request(self.command, self.path, body, dict(self.headers))
            r = c.getresponse()
            data = r.read()
            self.send_response(r.status)
            for k, v in r.getheaders():
                if k.lower()=='set-cookie':
                    Gateway.cookie_flags.append(set(v.split('; ')[1:]))
                if k.lower() in ('set-cookie','cache-control','content-type','location'):
                    self.send_header(k, v)
            self.send_header('Content-Length', str(len(data)))
            self.end_headers()
            self.wfile.write(data)

    def request_once(self):
        try:
            self.forward()
        except (ConnectionError, TimeoutError, ssl.SSLError):
            self.close_connection = True

    do_GET = do_POST = request_once


@contextmanager
def gateway(folder,handler=Gateway):
    key = rsa.generate_private_key(public_exponent=65537, key_size=2048)
    subject = x509.Name([x509.NameAttribute(x509.NameOID.COMMON_NAME, HOST)])
    now = datetime.now(timezone.utc)
    cert = (x509.CertificateBuilder().subject_name(subject).issuer_name(subject)
            .public_key(key.public_key()).serial_number(x509.random_serial_number())
            .not_valid_before(now - timedelta(minutes=5)).not_valid_after(now + timedelta(hours=2))
            .add_extension(x509.SubjectAlternativeName([x509.IPAddress(ip_address(HOST))]), critical=False)
            .sign(key, hashes.SHA256()))
    path = folder / 'tls.pem'
    path.write_bytes(key.private_bytes(serialization.Encoding.PEM, serialization.PrivateFormat.PKCS8,
                                       serialization.NoEncryption()) + cert.public_bytes(serialization.Encoding.PEM))
    tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    tls.load_cert_chain(path)
    with ThreadingHTTPServer((HOST, 0), handler) as server:
        server.socket = tls.wrap_socket(server.socket, server_side=True)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield f'https://{HOST}:{server.server_port}/app/'
        finally:
            server.shutdown()
            thread.join(5)


@contextmanager
def relay(exe, folder):
    probe = socket.socket()
    with closing(probe):
        probe.bind((HOST, PORT))
    bootstrap = not (folder/'link.sqlite3').exists()
    admin = secrets.token_urlsafe(32)
    if bootstrap:
        subprocess.run([exe, "init-admin"], input=admin.encode(), cwd=folder, creationflags=FLAGS, check=True)
    server = subprocess.Popen([exe], cwd=folder, creationflags=FLAGS)
    try:
        for _ in range(80):
            assert server.poll() is None
            try:
                with socket.create_connection((HOST, PORT), timeout=1):
                    break
            except OSError:
                time.sleep(.05)
        else:
            raise RuntimeError('Local relay is unavailable')
        yield admin
    finally:
        server.terminate()
        server.wait(10)


def rpc(who, op, **fields):
    with closing(HTTPConnection(HOST, PORT, timeout=5)) as c:
        c.request('POST', '/api', json.dumps(dict(op=op, **fields)),
                  {'Content-Type':'application/json', 'Authorization':'Bearer '+who.get('token','')})
        r = c.getresponse()
        assert r.status == 200, (r.status, op)
        return json.loads(r.read())


def check(engine, url, exe, folder):
    user='member_' + engine.name
    password=secrets.token_hex(12)
    dbpath=folder/'link.sqlite3'
    profile=folder/'browser'
    errors=[]
    metrics=[]
    Gateway.calls.clear()

    def count():
        with closing(sqlite3.connect(dbpath)) as db:
            return db.execute("SELECT count(*) FROM devices WHERE owner=?", (user,)).fetchone()[0]

    @contextmanager
    def open_browser(width=390):
        ctx=engine.launch_persistent_context(profile, viewport={'width':width,'height':805},
                    is_mobile=True,has_touch=True,ignore_https_errors=True,locale='zh-CN')
        try:
            p=ctx.pages[0] if ctx.pages else ctx.new_page()
            ctx.set_default_timeout(8000)
            p.on('pageerror',lambda error:errors.append(str(error)))
            p.add_init_script("""window.sawLogin=false;
            document.addEventListener('DOMContentLoaded',()=>{
              const step=()=>{
                if(document.querySelector('#auth')?.offsetHeight)window.sawLogin=true;
                requestAnimationFrame(step);
              };step();
            });""")
            p.goto(url,wait_until='domcontentloaded')
            yield ctx,p
        finally:
            ctx.close()

    def ready(p, device=None):
        p.wait_for_function("connected && session.cookie && !!session.id && devices.length>0")
        assert p.evaluate("!session.token && !sessionStorage.getItem('pocket') && !document.cookie.includes('codex-rs-pocket')")
        if device:
            assert p.evaluate("session.id") == device
            assert not p.evaluate("window.sawLogin"), "Login form flashed during automatic resume"
        return p.evaluate("session.id")

    def do_login(p):
        p.fill('#user',user)
        p.fill('#pass',password)
        p.tap('#login')
        return ready(p)

    def sign_out(p):
        p.tap('#homeTabs [data-tab="me"]')
        p.locator('#starts .roster').filter(has_text='退出登录').tap()
        p.tap('#applyAction')
        expect(p.locator('#auth')).to_be_visible()

    with relay(exe,folder) as admin_key:
        admin=rpc({},'login',admin=True,user='admin',password=admin_key,label='Session QA')
        invite=rpc(admin,'invite')['code']
        with open_browser() as (context,p):
            p.tap('#register')
            if p.locator('#email').is_visible():
                p.fill('#email', 'member@example.com')
            p.fill('#invite',invite)
            device=do_login(p)
            assert count()==1
            cookies=[c for c in context.cookies() if c['name']=='__Host-codex-rs-pocket']
            assert len(cookies)==1 and cookies[0]['secure'] and cookies[0]['httpOnly']
            assert cookies[0]['expires'] > time.time()+60*86400
            print(engine.name,'reported SameSite',cookies[0]['sameSite'],flush=True)
            assert 'SameSite=Strict' in Gateway.cookie_flags[-1]
            if engine.name=='chromium':
                assert cookies[0]['sameSite']=='Strict'
            assert not p.evaluate("v=>JSON.stringify(localStorage).includes(v)",cookies[0]['value'])
            # Close immediately after the server confirmed the first sync.
    print(engine.name,'registration, HttpOnly and browser storage isolation passed',flush=True)
    with relay(exe,folder):
        for i in range(3):
            with open_browser() as (context,p):
                ready(p,device)
                metrics.append(round(p.evaluate('performance.now()')))
                assert count()==1
                assert not errors,errors
        assert Gateway.calls.count("register")==1 and "login" not in Gateway.calls
        print(engine.name,'relay restart + 3 cold browser resumes (ms)',metrics,flush=True)
        Gateway.available=False
        with open_browser() as (context,p):
            p.wait_for_timeout(1250)
            assert p.is_hidden('#auth')
            Gateway.available=True
            p.evaluate("dispatchEvent(new Event('online'))")
            ready(p,device)
            # Losing only the browser cookie requires fresh credentials.
            # Reuse the same installation slot even after losing that cookie.
            context.clear_cookies()
            p.reload()
            previous=device
            device=do_login(p)
            assert previous!=device and count()==1
        for _ in range(3):
            rpc({},'login',user=user,password=password,label='iPhone')
        assert count()==4
        with open_browser(320) as (context,p):
            ready(p,device)
            assert p.locator('#starts .offlineGroup').count()==1
            p.tap('#starts .offlineGroup')
            expect(p.locator('.offlinePick')).to_have_count(3)
            for row in p.locator('.offlinePick').all():
                row.tap()
            assert p.evaluate("[...document.querySelectorAll('.offlinePick, .offlinePick small, #contents')].every(b=>b.scrollWidth<=b.clientWidth+1)")
            if os.environ.get('POCKET_SCREENS'):
                p.screenshot(path=Path(os.environ['POCKET_SCREENS'])/(engine.name+'-offline.png'))
            p.tap('#reviewOffline')
            assert count()==4
            p.tap('#applyAction')
            p.wait_for_function("devices.length===1 && connected")
            assert count()==1
            Gateway.available=False
            sign_out(p)
            p.wait_for_timeout(270)
            assert count()==1
        Gateway.available=True
        with open_browser() as (context,p):
            expect(p.locator('#auth')).to_be_visible()
            p.wait_for_function("!localStorage.getItem('pocket.signout')")
            assert count()==0
            device=do_login(p)
            sign_out(p)
            p.wait_for_function("!localStorage.getItem('pocket.signout')")
            assert count()==0
        with open_browser() as (context,p):
            expect(p.locator('#auth')).to_be_visible()
            assert not p.evaluate("signedIn()")
            device=do_login(p)
            rpc(admin,'adminRevoke',device=device)
            expect(p.locator('#auth')).to_be_visible()
            assert count()==0
        assert not errors,errors
    print(engine.name,'recovery, reinstall selector, duplicate cleanup, offline/online sign-out and admin revocation passed')


if __name__=='__main__':
    exe=Path(sys.argv[1]).resolve()
    with sync_playwright() as pw:
        for engine in (pw.webkit,pw.chromium):
            if len(sys.argv)>2 and engine.name not in sys.argv[2:]:
                continue
            with tempfile.TemporaryDirectory() as tmp:
                folder=Path(tmp)
                with gateway(folder) as url:
                    check(engine,url,exe,folder)
