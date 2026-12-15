"""Run the desktop restart regression in independent, disposable user homes.

Pass the Rust test executable built with cargo test --locked --release -p
codex-rs --no-run. One engine is launched per lane. Each cold run uses an
empty runtime cache, later runs reuse the verified binaries. No live account,
API key, desktop home or global environment modifications are needed.
"""
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import argparse
import json
import math
import os
import subprocess
import tempfile
import time

CASE = "tests::interrupted_turn_survives_engine_restart_and_requires_explicit_send"


def run(test, root, lane, batch):
    folder = root / ("worker-%02d" % lane)
    folder.mkdir(exist_ok=True)
    env = os.environ.copy()
    for key in list(env):
        if key.startswith(("CODEX_", "OPENAI_", "CHATGPT_")):
            del env[key]
    env.update(LOCALAPPDATA=str(folder), APPDATA=str(folder), RUST_BACKTRACE="1")
    started = time.monotonic()
    result = subprocess.run([str(test), "--exact", CASE, "--nocapture"], env=env,
                            stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                            creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0), timeout=160)
    elapsed = time.monotonic() - started
    output = result.stdout.decode(errors="replace")
    ok = result.returncode == 0 and "1 passed;" in output
    stages = [line.strip() for line in output.splitlines() if line.startswith("restart ")]
    return {"batch": batch, "lane": lane, "cold": batch == 0, "elapsed": round(elapsed, 3),
            "ok": ok, "stages": stages, "failure": "" if ok else output[:1500]}


def report(results):
    for cold in (True, False):
        group = [r for r in results if r["cold"] is cold]
        if not group:
            continue
        ready = sorted(int(stage.split()[2]) for r in group for stage in r["stages"]
                       if stage.startswith("restart first-ready "))
        passed = sum(r["ok"] for r in group)
        prefix = "cold" if cold else "warm"
        timing = ""
        if ready:
            timing = (f", first-ready p95={ready[math.ceil(len(ready) * .95) - 1]} ms, "
                      f"max={ready[-1]} ms")
        print(f"{prefix}: {passed}/{len(group)} passed, {len(group)-len(ready)} missing first-ready"
              f"{timing}", flush=True)


def main():
    args = argparse.ArgumentParser()
    args.add_argument("executable", type=Path)
    args.add_argument("--lanes", type=int, default=3, choices=range(2, 7))
    args.add_argument("--batches", type=int, default=4, choices=range(1, 51))
    args.add_argument("--scratch-root", type=Path, default=Path("target"),
                      help="Existing folder for isolated runtime caches on the volume under test")
    conf = args.parse_args()
    exe = conf.executable.resolve(strict=True)
    results = []
    with tempfile.TemporaryDirectory(dir=conf.scratch_root.resolve(strict=True), prefix="restart-pressure-",
                                     ignore_cleanup_errors=True) as temp:
        with ThreadPoolExecutor(max_workers=conf.lanes) as pool:
            for batch in range(conf.batches):
                jobs = [pool.submit(run, exe, Path(temp), lane, batch) for lane in range(conf.lanes)]
                for job in jobs:
                    result = job.result()
                    print(json.dumps(result), flush=True)
                    results.append(result)
    report(results)
    if not all(r["ok"] for r in results):
        raise SystemExit("at least one isolated restart failed")


if __name__ == "__main__":
    main()
