"""Prepare an offline upgrade from verified, local Windows release artifacts.

The recipe carries no old executable bytes. Resolve all component offsets at
build time. Never search or patch arbitrary installed binaries at run time.
"""
import argparse
import gzip
import hashlib
import json
import mmap
from pathlib import Path
import re
import struct
import zlib

EXE = "codex-rs-windows-x64.exe"
MAX_PATCH = 64 << 20
MAX_FILE = 384 << 20


def require(expression, reason):
    if not expression:
        raise ValueError(reason)


def digest(data):
    return hashlib.sha256(data).hexdigest()


def published(folder, filename):
    lines = (folder / "SHA256SUMS.txt").read_text(encoding="utf-8-sig").splitlines()
    matches = [line[:64].lower() for line in lines if line[64:] == "  " + filename]
    require(len(matches) == 1 and re.fullmatch("[a-f0-9]{64}", matches[0]),
            f"Missing or ambiguous digest for {filename}")
    return matches[0]


def meta(folder, data):
    name = re.fullmatch(r"codex\.rs-v(\d+\.\d+\.\d+)(?:-published)?", folder.name)
    require(name and 2 < len(data) <= MAX_FILE and data[:2] == b"MZ", f"Invalid release {folder}")
    sha = published(folder, EXE)
    require(digest(data) == sha, f"Changed input {folder}")
    return dict(version=name[1], size=len(data), sha256=sha)


def gzip_len(data, offset):
    decoder = zlib.decompressobj(31)
    cursor = offset
    total = 0
    while not decoder.eof:
        chunk = data[cursor:cursor + 65536]
        require(chunk, "Incomplete component")
        block = decoder.decompress(chunk, 8 << 20)
        total += len(block)
        require(total < 1024 ** 3, "Unexpectedly large component")
        cursor += len(chunk) - len(decoder.unconsumed_tail)
    return cursor - offset - len(decoder.unused_data)


def components(data, patch):
    spans = {}
    cursor = 0
    with gzip.open(patch, "rb") as recipe:
        require(recipe.read(4) == b"CRD1", "Unknown Windows delta format")
        for _ in range(64):
            key = recipe.read(1)
            if not key:
                break
            i = key[0]
            if i == 255:
                n, = struct.unpack("<I", recipe.read(4))
                require(0 < n <= len(data) - cursor, "Invalid literal")
                require(recipe.read(n) == data[cursor:cursor + n], "Literal mismatch")
            else:
                require(i < 64 and i not in spans, "Repeated or unknown component")
                n = gzip_len(data, cursor)
                sample = memoryview(data)[cursor:cursor + n]
                spans[i] = (n, sample[:64].tobytes(), digest(sample))
            cursor += n
        require(cursor == len(data) and not recipe.read(1), "Truncated or oversized delta")
    require(spans and set(spans) == set(range(len(spans))), "Missing component")
    return [spans[i] for i in range(len(spans))]


def prepare(release, previous, output):
    candidates = list(release.glob("codex-rs-windows-x64-*.delta"))
    require(len(candidates) == 1, "Select one Windows delta")
    patch, = candidates
    require(0 < patch.stat().st_size <= MAX_PATCH, "Invalid delta size")
    payload = patch.read_bytes()
    require(digest(payload) == published(release, patch.name), "Changed delta")
    with (release / EXE).open("rb") as handle, mmap.mmap(handle.fileno(), 0, access=mmap.ACCESS_READ) as data:
        target = meta(release, data)
        parts = components(data, patch)

    def version(info):
        return tuple(map(int, info["version"].split(".")))

    bases = []
    for folder in previous:
        with (folder / EXE).open("rb") as handle, mmap.mmap(handle.fileno(), 0, access=mmap.ACCESS_READ) as data:
            source = meta(folder, data)
            require(version(source) < version(target), "Source must be an older version")
            offsets = []
            for n, prefix, sha in parts:
                at = data.find(prefix)
                require(at >= 0 and digest(memoryview(data)[at:at + n]) == sha,
                        f"Incompatible source {folder}")
                offsets.append(at)
            require(all(old["image"]["sha256"] != source["sha256"] for old in bases), "Duplicate base")
            bases.append(dict(image=source, offsets=offsets))
            print(f"Verified {source['version']} ({len(offsets)} components)", flush=True)
    require(bases, "No compatible source")
    index = dict(target=target, delta=digest(payload), lengths=[part[0] for part in parts], bases=bases)
    output.mkdir(parents=True, exist_ok=True)
    (output / "upgrade.delta").write_bytes(payload)
    (output / "upgrade.json").write_text(json.dumps(index, sort_keys=True), encoding="utf-8", newline="\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("release", type=Path)
    parser.add_argument("previous", type=Path, nargs="+")
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    prepare(args.release, args.previous, args.output)
