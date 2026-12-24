"""Launch a local-only, disposable server and a simulated PC for pocket_ui.py."""
import base64
import hashlib
import os
from pathlib import Path
import secrets
import socket
import subprocess
import sys
import tempfile
import threading
import time

import requests

HERE = Path(__file__).resolve().parent
SERVER = Path(sys.argv[1]).resolve()
ENDPOINT = "http://127.0.0.1:29186/api"
http = requests.Session()
http.trust_env = False
done = threading.Event()


def rpc(who, op, **fields):
    res = http.post(ENDPOINT, headers={"Authorization":"Bearer " + who.get('token', '')},
                    json={"op":op, **fields}, timeout=8)
    res.raise_for_status()
    return res.json()


def desktop(me):
    model = "gpt-5.4"
    threads = [dict(id="session-a", title="Aurora · Image cache"),
               dict(id="session-b", title="Release notes"),
               dict(id="session-c", title="Build checks", state="running")]
    options = dict(independent=True, threads=threads, uploads=True, messageAckSupported=True,
                   adjustable=True, model=model, busy=False, turn="", stats=dict(speed=36.7, usage=19652, window=165000),
                   prefs=dict(model=model, effort="high", pool=False, plan=False, tier=""),
                   choices=[dict(id=model, levels=['low','medium','high','xhigh'], saved='high'),
                            dict(id='variable', saved='persistent',
                                 levels=['none','minimal','low','medium','high','xhigh','max','ultra','persistent']),
                            dict(id='no-reasoning', levels=[])])
    rows = [dict(user=True,text="用勾股定理说明。"),
            dict(text=r"直角三角形 $a^2+b^2=c^2$，又如 $x=\frac{1}{2}$。"
                 "\n\n$$ \\int_0^1 x^2\\,dx = \\frac{1}{3} $$\n\n"
                 "| 模型 | 首字 |\n|---|---|\n|实验|1.17s|\n\n"
                 "~~~rust\nfn main() { println!(\"Hello!\"); }\n~~~")]
    for r in rows:
        r['turnId']='turn-first'
    chats = {t['id']:dict(options, thread=t['id'], title=t['title'], scope=t['id'],
                          rows=rows if i==0 else []) for i,t in enumerate(threads)}
    title = "先查看哪项内容？"
    answers = ["运行结果", "改动记录与下一步建议"]
    chats["session-b"]["rows"] = [dict(
        turnId="release", questionId="view", questions=[dict(title=title,options=answers)],
        text=title + "".join("\n- " + answer for answer in answers)),
        dict(kind="missing", text="Turn ended without a final reply")]
    chats["session-c"].update(busy=True, turn="running-id", steerSupported=True, queueSupported=True,
                              queuedCount=0, rows=[dict(user=True, text="检查构建结果。"),
                                dict(text="下一步？\n- 继续\n- 换一个",answerable=True,turnId="running-id",questionId="question-id",
                                     questions=[dict(title="下一步？",options=["继续","换一个"])])])
    public = dict(chats["session-a"])
    forks = {}
    ack = []
    previous = None
    while not done.is_set():
        reply = rpc(me, "sync", ack=ack)
        ack = []
        for message in reply.get("actions",[]):
            a, pin = message["action"], message["pin"]
            chat = chats[pin]
            assert a["thread"] == pin and a["scope"] == pin
            if a["kind"]=="fork":
                assert "preferences" not in a and "text" not in a
                rewind=a.get("beforeTurnId")=="turn-first"
                assert rewind != (a.get("afterTurnId")=="turn-first")
                if rewind:assert pin.startswith("branch-")
                key = "branch-"+a["forkId"]
                assert key not in chats
                title="编辑 · Aurora" if rewind else "分支 · Aurora"
                threads.append(dict(id=key,title=title))
                chats[key]=dict(options,thread=key,title=title,scope=key,rows=[] if rewind else rows.copy())
                forks[(message["source"],pin)]=dict(id=a["forkId"],accepted=True,thread=key)
                ack.append(message["receipt"])
                continue
            p = a.get("preferences")
            if pin=="session-c":
                assert a.get("turn") == "running-id"
                assert a.get("steer") is True and "queue" not in a
                if "answerTo" in a:
                    assert a["answerTo"]=="question-id" and a["picks"]==[0] and a["text"]=="继续"
                    assert p is None and "attachment" not in a and chat["rows"][-1].pop("answerable")
                else:
                    # The running turn already owns its model, tier and effort.
                    assert p is None and ("attachment" in a)==a["text"].startswith("Upload ")
            elif a.get("text","").startswith("Automatic "):
                assert p["effort"] == "" and p["model"] == "no-reasoning"
            else:
                assert p["effort"] == "medium" and p["model"] == model
            if "attachment" in a:
                meta = a["attachment"]
                key = dict(source=message["source"],pin=pin,id=meta["id"])
                data = bytearray()
                while len(data)<meta["size"]:
                    chunk = rpc(me,"download",offset=len(data),**key)
                    data.extend(base64.b64decode(chunk["data"]))
                assert hashlib.sha256(data).hexdigest()==meta["sha256"]
                if meta['name'].endswith('.wav'):
                    import io, wave, struct
                    with wave.open(io.BytesIO(data)) as reader:
                        assert reader.getparams()[:3] == (1,2,16000)
                        n=reader.getnframes()
                        assert 3200<=n<=16000*3
                        samples=struct.unpack(f'<{n}h',reader.readframes(n))
                        peak=max(map(abs,samples))
                        assert 12000<=peak<=32000
                        print('voice PCM16 received',n,'samples, peak',peak,flush=True)
                else:
                    assert len(data)==260001
                rpc(me,"discard",**key)
                chat["uploadAck"] = dict(id=meta["id"],accepted=True)
            else:
                chat["messageAck"] = dict(id=a["messageId"],accepted=True)
            files = [a['attachment']['name']] if 'attachment' in a else []
            chat['rows'] = [*chat['rows'],dict(user=True,text=a['text'] or '',files=files),
                            dict(text='工作站已收到。\n\n~~~sh\nsha256sum photo.txt\n~~~' if files and files[0]=='photo.txt' else '工作站已收到。')]
            ack.append(message["receipt"])
        private = {w["id"]:dict(pin=w["pin"],view=dict(chats[w["pin"]],forkSupported=bool(chats[w["pin"]]["rows"]),
                      rewindTurnId="turn-first" if w["pin"].startswith("branch-") and chats[w["pin"]]["rows"] else None,
                      forkAck=forks.get((w["id"],w["pin"])))) for w in reply.get("watchers",[])}
        import json
        current = json.dumps(private)
        if current!=previous:
            rpc(me,"publish",view=dict(public,private=private))
            previous = current
        done.wait(.12)


def run():
    with tempfile.TemporaryDirectory() as folder:
        with socket.socket() as probe:
            probe.bind(("127.0.0.1",29186))
        admin_key = secrets.token_urlsafe(32)
        user_key = secrets.token_hex(8)
        flags = getattr(subprocess,"CREATE_NO_WINDOW",0)
        subprocess.run([SERVER,"init-admin"],input=admin_key.encode(),cwd=folder,creationflags=flags,check=True)
        server = subprocess.Popen([SERVER],cwd=folder,creationflags=flags)
        try:
            time.sleep(1)
            assert server.poll() is None
            admin = rpc({},"login",admin=True,user="admin",password=admin_key,label="QA")
            pc = rpc({},"register",user="alex",email="alex@example.com",label="Studio PC",invite=rpc(admin,"invite")["code"],password=user_key)
            ally=rpc({},"register",user="morgan",email="morgan@example.com",label="Studio tablet",invite=rpc(admin,"invite")["code"],password=user_key)
            rpc(ally,"logout")
            thread = threading.Thread(target=desktop,args=(pc,),daemon=True)
            thread.start()
            try:
                for test in (["pocket_home.py"] if os.environ.get("POCKET_HOME_ONLY") else ["pocket_ui.py","pocket_home.py"]):
                    subprocess.run([sys.executable,"-u",HERE/test],check=True,timeout=130,
                                   env={**os.environ,"POCKET_TEST_PASSWORD":user_key})
                    assert thread.is_alive()
            finally:
                done.set()
                thread.join(10)
        finally:
            server.terminate()
            server.wait(5)
            http.close()


if __name__=="__main__":
    run()
