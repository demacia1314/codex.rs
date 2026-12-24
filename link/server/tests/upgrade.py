"""Exercise an in-place Link upgrade and rollback using a disposable database.

python upgrade.py path/to/previous/server path/to/new/server

Uses only the loopback listener. Optionally pass --edge to test two local
reverse proxies on 29187 (console) and 29188 (mobile) in a private netns.
"""
import argparse
import base64
import hashlib
import http.client
import json
import os
from pathlib import Path
import secrets
import socket
import sqlite3
import subprocess
import tempfile
import time
from contextlib import contextmanager

PORT = 29186
HOST = "127.0.0.1"
BLOCK = 240 * 1024
FLAGS = getattr(subprocess, "CREATE_NO_WINDOW", 0)


def send(port, path, body=None, headers=None, status=200):
    client = http.client.HTTPConnection(HOST, port, timeout=8)
    try:
        if body is None:
            client.request("GET", path)
        else:
            data = json.dumps(body, separators=(",", ":")).encode()
            client.request("POST", path, data, {"Content-Type": "application/json", **(headers or {})})
        r = client.getresponse()
        payload = r.read()
        assert r.status == status, (path, body and body["op"], status, r.status)
        if body is not None and status == 200:
            payload = json.loads(payload)
        return payload, r.headers
    finally:
        client.close()


@contextmanager
def boot(executable, folder):
    child = subprocess.Popen([executable], cwd=folder, creationflags=FLAGS)
    try:
        for _ in range(100):
            assert child.poll() is None
            try:
                assert send(PORT, "/health")[0] == b"ok"
                break
            except OSError:
                time.sleep(.04)
        else:
            raise TimeoutError("local test relay did not start")
        yield
    finally:
        child.terminate()
        child.wait(10)


def exercise(previous, current, edge=False):
    with socket.socket() as probe:
        probe.bind((HOST, PORT))
    cms, ios = (29187, 29188) if edge else (PORT, PORT)
    session = {"X-Codex-Admin": "1", "Sec-Fetch-Site": "same-origin"}

    def console(op, **fields):
        return send(cms, "/admin/api", dict(op=op, **fields), session)

    def rpc(auth, op, **fields):
        headers = {"Authorization": "Bearer " + auth["token"]} if auth else {}
        return send(ios, "/api", dict(op=op, **fields), headers)[0]

    admin = secrets.token_hex(20)
    user = secrets.token_hex(10)
    with tempfile.TemporaryDirectory() as folder:
        subprocess.run([previous, "init-admin"], cwd=folder, input=admin.encode(),
                       check=True, creationflags=FLAGS)
        with boot(previous, folder):
            res, headers = console("login", user="admin", label="Console", admin=True, password=admin)
            assert res == {"authenticated": True}
            raw = headers["Set-Cookie"]
            assert all(s in raw for s in ("HttpOnly", "Secure", "SameSite=Strict"))
            assert "domain=" not in raw.lower()
            session["Cookie"] = raw.split(";")[0]
            invite = console("invite")[0]["code"]
            pc = rpc(None, "register", user="alex", label="PC", password=user, invite=invite)
            phone = rpc(None, "login", user="alex", label="Phone", password=user)
            legacy=rpc(None,"login",user="alex",label="iPhone",password=user)
            keep = console("invite")[0]["code"]
            assert isinstance(rpc(phone, "sync")["cursor"], int)
        with boot(current, folder):
            assert b"adminPassword" in send(cms, "/" if edge else "/admin")[0]
            assert b"app.js" in send(ios, "/" if edge else "/app/")[0]
            console("admin")
            assert "attachments" in console("metrics")[0]["relay"]
            send(cms, "/admin/api", {"op":"admin"}, {**session, "Sec-Fetch-Site":"cross-site"}, 403)
            rpc(None, "register", user="sam", email="sam@example.com", label="Phone", password=user, invite=keep)
            assert isinstance(rpc(pc, "sync")["cursor"], int)
            assert isinstance(rpc(phone, "sync", web=True)["cursor"], str)
            # Upgrade a live browser bearer without creating another device.
            web={"X-Codex-Pocket":"1","Sec-Fetch-Site":"same-origin"}
            cold=dict(op="pocket_resume",web=True,install=secrets.token_hex(32),previous=legacy["id"])
            mobile, headers=send(ios,"/api",cold,{**web,"Authorization":"Bearer "+legacy["token"]})
            assert "token" not in mobile and mobile["id"]==legacy["id"]
            cookie=headers["Set-Cookie"]
            assert "HttpOnly" in cookie and "Secure" in cookie and "SameSite=Strict" in cookie
            web.update({"Cookie":cookie.split(";")[0],"X-Codex-Device":mobile["id"]})
            assert send(ios,"/api",cold,web)[0]==mobile
            send(ios,"/api",dict(op="sync",web=True),{**web,"X-Codex-Device":pc["id"]},401)
            send(ios,"/api",dict(op="logout",web=True),web)
            send(ios,"/api",cold,web,401)
            db=sqlite3.connect(str(Path(folder)/"link.sqlite3"))
            try:
                assert db.execute("SELECT min(expires) FROM devices WHERE owner='alex'").fetchone()==(2**63-1,)
                assert db.execute("PRAGMA quick_check").fetchone()==("ok",)
                assert not db.execute("PRAGMA foreign_key_check").fetchall()
            finally:
                db.close()
            print("Session, invitation, cookie and web cursor survived upgrade")
            print("Legacy device lifetimes migrated, browser binding, sign-out and database checks OK")
            pin = "chat-a"
            view = dict(independent=True, uploads=True, thread=pin, scope=pin,
                        threads=[{"id":pin, "title":"QA"}], rows=[])
            ref = {"device":pc["id"], "pin":pin}
            rpc(pc, "publish", view=view)
            rpc(phone, "sync", **ref)
            watcher, = rpc(pc, "sync")["watchers"]
            assert watcher["pin"] == pin and watcher["id"] == phone["id"]
            private = {phone["id"]:dict(pin=pin, view=dict(view, rows=[{"text":"X" * 520000}]))}
            rpc(pc, "publish", view=dict(view, private=private))
            data = rpc(phone, "sync", **ref)
            assert "X" * 520000 in json.dumps(data)
            blob = os.urandom(1024 * 1024 + 29)
            attachment = dict(id=secrets.token_hex(16), name="video.mp4", size=len(blob),
                              sha256=hashlib.sha256(blob).hexdigest())
            for pos in range(0, len(blob), BLOCK):
                args = dict(ref, offset=pos, id=attachment["id"], total=len(blob),
                            data=base64.b64encode(blob[pos:pos+BLOCK]).decode())
                out = rpc(phone, "upload", **args)
                if not pos:
                    assert rpc(phone, "upload", **args) == out
                assert out["offset"] == min(len(blob), pos + BLOCK)
            rpc(phone, "send", **ref, action=dict(kind="message", thread=pin, scope=pin, attachment=attachment))
            message, = rpc(pc, "sync")["actions"]
            assert message["action"]["attachment"] == attachment
            download = dict(pin=pin, source=phone["id"], id=attachment["id"])
            incoming = bytearray()
            while len(incoming) < len(blob):
                part = rpc(pc, "download", **download, offset=len(incoming))
                incoming.extend(base64.b64decode(part["data"]))
            assert incoming == blob
            rpc(pc, "discard", **download)
            rpc(pc, "sync", ack=[message["receipt"]])
            assert not console("metrics")[0]["relay"]["attachments"]["used"]
            print("520000 byte view and 1048605 byte file round trip OK, replay and cleanup OK")
        with boot(previous, folder):
            console("admin")
            assert isinstance(rpc(pc, "sync")["cursor"], int)
            print("Rollback preserved credentials and session")


if __name__ == "__main__":
    args = argparse.ArgumentParser(description=__doc__)
    args.add_argument("previous", type=Path)
    args.add_argument("current", type=Path)
    args.add_argument("--edge", action="store_true")
    a = args.parse_args()
    exercise(a.previous.resolve(), a.current.resolve(), a.edge)
