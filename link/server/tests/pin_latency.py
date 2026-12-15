"""Compare periodic publishing and readiness wakes on the local Rust relay.

Run from the repository root after building codex-link-server in release mode.
Only disposable accounts are passed to the ignored Rust test.
"""
import os
from pathlib import Path
import secrets
import socket
import subprocess
import sys
import tempfile

from upgrade import boot, send, HOST, PORT, FLAGS


def rpc(auth, op, **fields):
    headers = {"Authorization": "Bearer " + auth["token"]} if auth else {}
    return send(PORT, "/api", dict(op=op, **fields), headers)[0]


def experiment(server, command, rtt):
    with socket.socket() as probe:
        probe.bind((HOST, PORT))
    with tempfile.TemporaryDirectory() as folder:
        admin_key = secrets.token_hex(20)
        password = secrets.token_hex(10)
        subprocess.run([server, "init-admin"], input=admin_key.encode(),
                       cwd=folder, creationflags=FLAGS, check=True)
        with boot(server, folder):
            admin = rpc(None, "login", admin=True, user="admin", password=admin_key, label="QA")
            pc = rpc(None, "register", user="alex", label="PC", password=password,
                     invite=rpc(admin, "invite")["code"])
            phone = rpc(None, "login", user="alex", label="Phone", password=password)
            rpc(pc, "publish", view=dict(independent=True, thread="home", threads=[], rows=[]))
            env = dict(os.environ, LINK_QA_RTT=str(rtt), LINK_QA_DESKTOP=pc["id"],
                       LINK_QA_HOST_TOKEN=pc["token"], LINK_QA_PHONE_TOKEN=phone["token"])
            trial = subprocess.run(command + ["--", "--ignored", "--nocapture"],
                                   env=env, creationflags=FLAGS, timeout=100,
                                   stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
            report = trial.stdout.decode("utf-8", errors="replace")
            print(report, flush=True)
            trial.check_returncode()
            assert report.count("ready_to_phone_ms=") == 24 and "1 passed" in report


if __name__ == "__main__":
    cmd = ["cargo", "test", "--locked", "--release", "--manifest-path", "link/Cargo.toml",
           "-p", "codex-link", "independent_read_to_phone"]
    subprocess.run(cmd + ["--no-run"], creationflags=FLAGS, check=True)
    for delay in (0, 60):
        experiment(Path(sys.argv[1]).resolve(), cmd, delay)
