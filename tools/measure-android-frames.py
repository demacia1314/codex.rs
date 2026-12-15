"""Read Android compositor presentation times during a manual scroll.

Does not start apps, inject input, capture pixels or clear shared statistics.
NativeActivity uses a native surface, so gfxinfo can report zero app frames.
This measures intervals only. Inspect a separate recording for blank frames.
"""
import argparse
import json
import math
import re
import shlex
import subprocess
import time
from pathlib import Path


def read_layer(adb, package, activity="LinkActivity"):
    found = []
    for line in adb("dumpsys SurfaceFlinger --list").splitlines():
        # Android 15 wraps layer names in RequestedLayerState.
        match = re.match(r"RequestedLayerState\{(.*?)(?: parentId=.*)?\}$", line)
        layer = match[1] if match else line
        if package + "/" not in layer or activity not in layer:
            continue
        if "ActivityRecord" in layer or "leash" in layer:
            continue
        if layer.startswith(package + "/") or "SurfaceView" in layer:
            found.append(layer)
    if not found:
        raise RuntimeError("Open the native LinkActivity and start scrolling first")
    return max(found, key=lambda name: ("SurfaceView" in name, "BLAST" in name))


def sample(adb, layer):
    lines = adb("dumpsys SurfaceFlinger --latency " + shlex.quote(layer)).splitlines()
    if not lines or not lines[0].isdigit() or int(lines[0]) <= 0:
        raise RuntimeError("No usable display period")
    # AOSP FrameTracker::dumpStats writes desired, actual and ready times (ns).
    times = [int(fields[1]) for line in lines[1:] if len(fields := line.split()) == 3
             and fields[1].isdigit() and 0 < int(fields[1]) < 2**63 - 1]
    if not times:
        raise RuntimeError("Missing presentation timestamps or the surface changed")
    return int(lines[0]), sorted(set(times))


def report(frames, period):
    intervals = sorted((b - a) / 1e6 for a, b in zip(frames, frames[1:]))
    if len(intervals) < 2:
        raise RuntimeError("Insufficient motion for a measurement")

    def percentile(fraction):
        return round(intervals[math.ceil(len(intervals) * fraction) - 1], 3)

    seconds = (frames[-1] - frames[0]) / 1e9
    return dict(seconds=round(seconds, 3), frames=len(frames),
                display_hz=round(1e9 / period, 2), presented_hz=round(len(intervals) / seconds, 2),
                p50_ms=percentile(.5), p95_ms=percentile(.95), p99_ms=percentile(.99),
                worst_ms=percentile(1),
                within_20_ms_percent=round(100 * sum(i <= 20 for i in intervals) / len(intervals), 2))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--adb", default="adb")
    parser.add_argument("--serial", required=True)
    parser.add_argument("--package", default="icu.demacia1314.codex")
    parser.add_argument("--activity", default="LinkActivity")
    parser.add_argument("--seconds", type=float, default=30)
    parser.add_argument("--output", type=Path)
    options = parser.parse_args()
    if not 2 <= options.seconds <= 600:
        parser.error("Use a duration between 2 and 600 seconds")

    def adb(command):
        return subprocess.run([options.adb, "-s", options.serial, "shell", command],
                              timeout=5, check=True, encoding="utf-8", capture_output=True).stdout

    layer = read_layer(adb, options.package, options.activity)
    period, initial = sample(adb, layer)
    watermark = initial[-1]
    frames = []
    start = time.monotonic()
    while time.monotonic() - start < options.seconds + 6:
        time.sleep(.40)
        current, snapshot = sample(adb, layer)
        if abs(period - current) > period * .01:
            raise RuntimeError("Display refresh rate changed, repeat at a fixed rate")
        if watermark not in snapshot:
            raise RuntimeError("Missed frames or changed surfaces, discard this recording")
        frames.extend(t for t in snapshot if t > watermark)
        watermark = snapshot[-1]
        if frames and frames[-1] - frames[0] >= options.seconds * 1e9:
            break
    else:
        raise RuntimeError("Keep the same view moving for the full sample duration")
    stats = report(frames, period)
    print(json.dumps(stats))
    if options.output:
        options.output.write_text(json.dumps(dict(summary=stats,
                                                  timestamps_ns=[t - frames[0] for t in frames])),
                                  encoding="utf-8")


if __name__ == "__main__":
    main()
