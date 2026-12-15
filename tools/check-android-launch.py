"""Cold launch continuity check for test-android-lifecycle.ps1.

Opt in only on a dedicated, unlocked, portrait emulator with a clean AOSP
launcher. No account or permissions in the sample APK. The short, silent
screen recording is discarded after collecting frame statistics.
"""
import argparse
import json
import re
import secrets
import subprocess
import tempfile
import time
import xml.etree.ElementTree as ET
from pathlib import Path

import cv2
import numpy as np


def analyze(path):
    """Check the transfer from the system icon to the first usable UI.

    Count nearly solid frames of either theme without system bars. Also
    catch the splash disappearing and reappearing over the app. The fixture
    starts in dark mode with an orange terminal icon, then the login form.
    """
    video = cv2.VideoCapture(str(path))
    samples = []
    try:
        while True:
            ok, frame = video.read()
            if not ok:
                break
            t = round(video.get(cv2.CAP_PROP_POS_MSEC))
            edge = frame.shape[0] // 14
            body = frame[edge:-edge]
            gray = cv2.cvtColor(body, cv2.COLOR_BGR2GRAY)
            # At least one high-contrast feature must survive compression.
            base = int(np.median(gray[::8, ::8]))
            contrast = cv2.countNonZero(cv2.inRange(cv2.absdiff(gray, base), 37, 255))
            h, w = body.shape[:2]
            center = body[h // 4:3 * h // 4, w // 5:4 * w // 5]
            # Hue and saturation disambiguate the terminal outline from
            # the default pink Android 12 wallpaper in the launcher.
            hsv = cv2.cvtColor(center, cv2.COLOR_BGR2HSV)
            orange = cv2.countNonZero(cv2.inRange(hsv, (3, 100, 165), (22, 255, 255)))
            samples.append((t, contrast < gray.size * .0001, orange > gray.size * .005))
    finally:
        video.release()
    if len(samples) < 8 or samples[-1][0] < 2200:
        raise RuntimeError("Missing or too short screen recording")
    icons = [i for i, (_, _, icon) in enumerate(samples) if icon]
    if not icons or icons[-1] == len(samples) - 1:
        raise RuntimeError("No complete splash transition to login")
    begin, end = icons[0], icons[-1]
    blanks = [ms for ms, blank, _ in samples[begin:] if blank]
    return dict(frames=len(samples), blank_frames=len(blanks), blank_ms=blanks,
                missing_icon_frames=end - begin + 1 - len(icons),
                icon_exit_ms=samples[end + 1][0] - samples[begin][0])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--adb", default="adb")
    parser.add_argument("--serial", required=True)
    parser.add_argument("--package", required=True)
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--launcher", action="store_true", help="Tap the test icon in a clean AOSP drawer")
    args = parser.parse_args()
    if not (re.fullmatch(r"icu\.demacia1314\.codex\.lifecycle[0-9a-f]{32}", args.package)
            and re.fullmatch(r"emulator-[0-9]+", args.serial) and 1 <= args.runs <= 30):
        parser.error("Use the disposable lifecycle test package on an emulator")
    adb = [args.adb, "-s", args.serial]

    def run(*cmd):
        return subprocess.run([*adb, *cmd], text=True, capture_output=True,
                              timeout=22, check=True).stdout.strip()

    def focus():
        for line in run("shell", "dumpsys", "activity", "activities").splitlines():
            if "topResumedActivity=" in line or "mResumedActivity:" in line:
                return line
        raise RuntimeError("Cannot verify the foreground activity")

    def drawer_icon():
        # Android 12 can show only a solid background for shell starts.
        # Go through its actual launcher and target the unique test label.
        run("shell", "input", "keyevent", "KEYCODE_HOME")
        time.sleep(.55)
        sizes = re.findall(r"(\d+)x(\d+)", run("shell", "wm", "size"))
        w, h = map(int, sizes[-1])
        if h <= w or "com.android.launcher3/" not in focus():
            raise RuntimeError("Use the portrait AOSP launcher")
        run("shell", "input", "swipe", str(w//2), str(h*85//100),
            str(w//2), str(h//6), "340")
        time.sleep(.55)
        label = "QA" + args.package[-7:]
        xml = "/data/local/tmp/pocket-" + secrets.token_hex(12) + ".xml"
        try:
            run("shell", "uiautomator", "dump", xml)
            root = ET.fromstring(run("shell", "cat", xml))
        finally:
            run("shell", "rm", "-f", xml)
        matches = [node.get("bounds") for node in root.iter("node")
                   if node.get("package") == "com.android.launcher3"
                   and node.get("resource-id") == "com.android.launcher3:id/icon"
                   and label in (node.get("text"), node.get("content-desc"))
                   and node.get("clickable") == "true"]
        if len(matches) != 1:
            raise RuntimeError("Expected the unique test app in the AOSP drawer")
        x1, y1, x2, y2 = map(int, re.findall(r"\d+", matches[0]))
        return str((x1+x2)//2), str((y1+y2)//2)

    if (run("shell", "getprop", "ro.kernel.qemu") != "1"
            or not run("shell", "pm", "path", args.package).startswith("package:")):
        raise RuntimeError("Missing lifecycle fixture on the emulator")
    drawer = args.launcher or int(run("shell", "getprop", "ro.build.version.sdk")) < 33
    with tempfile.TemporaryDirectory(prefix="cold-launch-") as folder:
        path = Path(folder) / "video.mp4"
        failures = 0
        for trial in range(args.runs):
            run("shell", "am", "force-stop", args.package)
            time.sleep(.8)
            if "com.android.launcher3/" not in focus():
                raise RuntimeError("A clean AOSP launcher must be in the foreground")
            icon = drawer_icon() if drawer else None
            remote = "/data/local/tmp/start-" + secrets.token_hex(12) + ".mp4"
            try:
                with subprocess.Popen([*adb, "shell", "screenrecord", "--size", "540x1080",
                                       "--bit-rate", "5000000", "--time-limit", "6", remote]) as p:
                    time.sleep(.74)
                    if icon:
                        if "com.android.launcher3/" not in focus():
                            raise RuntimeError("The foreground changed before the icon tap")
                        run("shell", "input", "tap", *icon)
                    else:
                        info = run("shell", "am", "start", "-W", "-n",
                                   args.package + "/icu.demacia1314.codex.LinkActivity",
                                   "--ez", "coldStart", "true")
                        if "LaunchState: COLD" not in info:
                            raise RuntimeError("The app was already running")
                    if (p.wait(timeout=15)
                            or args.package + "/" not in focus()):
                        raise RuntimeError("Cold start did not reach LinkActivity")
                run("pull", remote, str(path))
            finally:
                run("shell", "rm", "-f", remote)
            result = analyze(path)
            print(json.dumps(dict(run=trial + 1, **result)), flush=True)
            failures += bool(result["blank_frames"] or result["missing_icon_frames"]
                             or result["icon_exit_ms"] >= 2000)
        if failures:
            raise SystemExit(f"Interrupted or stalled splash in {failures} of {args.runs} starts")


if __name__ == "__main__":
    main()
