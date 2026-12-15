"""Create the small signed update index on the Windows publisher's machine.

Requires Python 3.11+ and cryptography. Distribute the public key in source.
Never upload the DPAPI file, print the seed, or sign a directory of untrusted files.
"""
import argparse
import base64
import ctypes
from ctypes import wintypes
import hashlib
import os
from pathlib import Path
import re
import tomllib

from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

ROOT = Path(__file__).resolve().parents[1]
PUBLIC = ROOT / "link/client/src/publisher.pub"
WIN = "codex-rs-windows-x64.exe"
APK = "codex-rs-android-arm64.apk"
INDEX = "codex-rs-stable.txt"


class Blob(ctypes.Structure):
    _fields_ = [("size", wintypes.DWORD), ("pointer", ctypes.c_void_p)]


def dpapi(data, *, protect):
    """Current-user DPAPI. No UI prompts or machine-wide key."""
    crypt = ctypes.WinDLL("crypt32", use_last_error=True)
    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    func = crypt.CryptProtectData if protect else crypt.CryptUnprotectData
    func.argtypes = [ctypes.POINTER(Blob), ctypes.c_void_p, ctypes.c_void_p,
                     ctypes.c_void_p, ctypes.c_void_p, wintypes.DWORD, ctypes.POINTER(Blob)]
    func.restype = wintypes.BOOL
    kernel.LocalFree.argtypes = [ctypes.c_void_p]
    kernel.LocalFree.restype = ctypes.c_void_p
    buf = ctypes.create_string_buffer(data)
    source = Blob(len(data), ctypes.addressof(buf))
    result = Blob()
    try:
        if not func(ctypes.byref(source), None, None, None, None, 1, ctypes.byref(result)):
            raise ctypes.WinError(ctypes.get_last_error())
        return ctypes.string_at(result.pointer, result.size)
    finally:
        ctypes.memset(ctypes.addressof(buf), 0, len(data))
        if result.pointer:
            ctypes.memset(result.pointer, 0, result.size)
            kernel.LocalFree(result.pointer)


def public(key):
    return base64.b64encode(key.public_key().public_bytes_raw()) + b"\n"


def initialize(path):
    if PUBLIC.exists() or path.exists():
        raise SystemExit("Refusing to replace an existing publisher identity.")
    path.parent.mkdir(parents=True, exist_ok=True)
    key = Ed25519PrivateKey.generate()
    sealed = dpapi(key.private_bytes_raw(), protect=True)
    if dpapi(sealed, protect=False) != key.private_bytes_raw():
        raise SystemExit("DPAPI self-check failed.")
    with path.open("xb") as out:
        out.write(sealed)
    with PUBLIC.open("xb") as out:
        out.write(public(key))
    print("Created a local publisher identity and its public verification key.")


def read_version(file):
    with file.open("rb") as stream:
        return tomllib.load(stream)["package"]["version"]


def signed_data(directory):
    version = read_version(ROOT / "Cargo.toml")
    if (not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", version)
            or any(read_version(ROOT / f"link/{p}/Cargo.toml") != version for p in ["android", "client"])
            or f'android:versionName="{version}"' not in (ROOT / "link/android/AndroidManifest.xml").read_text("utf8")):
        raise SystemExit("Stable Windows and Android version numbers must agree.")
    files = [directory / WIN, directory / APK]
    for item in sorted(directory.glob("*.delta")):
        if item.name != "codex-rs-android-arm64.delta":
            match = re.fullmatch(r"codex-rs-windows-x64-[0-9a-f]+-([0-9]+)\.delta", item.name)
            if not match or int(match[1]) != item.stat().st_size:
                raise SystemExit("Unexpected patch name or size.")
        files.append(item)
    lines = ["codex.rs stable 1", version]
    for path in files:
        if not path.is_file() or path.is_symlink() or path.resolve().parent != directory:
            raise SystemExit("Expected a local release file.")
        with path.open("rb") as file:
            if path.name in [WIN, APK]:
                if file.read(2) != (b"MZ" if path.name == WIN else b"PK"):
                    raise SystemExit("Invalid executable or APK header.")
                file.seek(0)
            digest = hashlib.file_digest(file, "sha256").hexdigest()
        lines.append(f"{digest} {path.stat().st_size} {path.name}")
    return ("\n".join(lines) + "\n").encode("ascii")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    group = parser.add_mutually_exclusive_group(required=True)
    group.add_argument("--initialize", action="store_true", help="Initialize a new fork once, before compiling")
    group.add_argument("--sign", type=Path, metavar="RELEASE_DIR")
    args = parser.parse_args()
    if os.name != "nt":
        raise SystemExit("Signing requires Windows user data protection.")
    path = Path(os.environ["LOCALAPPDATA"]) / "codex.rs" / "publisher" / "stable-ed25519.dpapi"
    if args.initialize:
        initialize(path)
        return
    directory = args.sign.resolve(strict=True)
    data = signed_data(directory)
    key = Ed25519PrivateKey.from_private_bytes(dpapi(path.read_bytes(), protect=False))
    if PUBLIC.read_bytes().strip() != public(key).strip():
        raise SystemExit("The local key does not match the key compiled into the clients.")
    signature = key.sign(data)
    key.public_key().verify(signature, data)
    result = base64.b64encode(signature) + b"\n" + data
    with (directory / INDEX).open("xb") as out:
        out.write(result)
    print(f"Signed {INDEX}, {len(result)} bytes for {data.splitlines()[1].decode()}")


if __name__ == "__main__":
    main()
