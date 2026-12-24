"""Compare periodic publishing and readiness wakes on the local Rust relay.

Run from the repository root after building codex-link-server in release mode.
Only disposable accounts are passed to the ignored Rust test.
"""
import json
import os
from pathlib import Path
import secrets
import socket
import subprocess
import sys
import tempfile

from upgrade import boot, send, HOST, PORT, FLAGS


def test_binary(desktop=False):
    # Do not wait on a cross-compilation lock after starting the relay's
    # short-lived sessions or while measuring a command round trip.
    target = "codex-rs" if desktop else "codex_link"
    cmd = ["cargo", "test", "--locked", "--release", "--no-run", "--message-format=json"]
    cmd += (["-p", "codex-rs", "--bin", target] if desktop else
            ["--manifest-path", "link/Cargo.toml", "-p", "codex-link", "--lib"])
    build = subprocess.run(cmd, creationflags=FLAGS, stdout=subprocess.PIPE)
    binaries = []
    for item in map(json.loads, build.stdout.splitlines()):
        if item["reason"] == "compiler-message" and item["message"].get("rendered"):
            print(item["message"]["rendered"], file=sys.stderr)
        if (item["reason"] == "compiler-artifact" and item["target"]["name"] == target
                and item["profile"]["test"] and item.get("executable")):
            binaries.append(item["executable"])
    build.check_returncode()
    assert len(binaries) == 1
    return binaries[0]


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
            pc = rpc(None, "register", user="alex", email="alex@example.com", label="PC", password=password,
                     invite=rpc(admin, "invite")["code"])
            phone = rpc(None, "login", user="alex", label="Phone", password=password)
            rpc(pc, "publish", view=dict(independent=True, thread="home", threads=[], rows=[]))
            env = dict(os.environ, LINK_QA_RTT=str(rtt), LINK_QA_DESKTOP=pc["id"],
                       LINK_QA_HOST_TOKEN=pc["token"], LINK_QA_PHONE_TOKEN=phone["token"])
            trial = subprocess.run(command + ["--ignored", "--nocapture"],
                                   env=env, creationflags=FLAGS, timeout=100,
                                   stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
            report = trial.stdout.decode("utf-8", errors="replace")
            print(report, flush=True)
            trial.check_returncode()
            if "steer_during_streaming_publish" in command:
                assert report.count("host_ms=")==5 and "1 passed" in report
            else:
                assert report.count("ready_to_phone_ms=") == 24 and "1 passed" in report


if __name__ == "__main__":
    cmd = [test_binary(), "independent_read_to_phone"]
    for delay in (0, 60):
        experiment(Path(sys.argv[1]).resolve(), cmd, delay)
        experiment(Path(sys.argv[1]).resolve(), cmd[:-1]+["steer_during_streaming_publish"], delay)
