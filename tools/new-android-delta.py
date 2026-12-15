"""Build a SHA-256 verified APK patch that reuses only the compressed Core."""
from pathlib import Path
from hashlib import sha256
import argparse
import struct
import zipfile

APK = 'codex-rs-android-arm64.apk'
PATCH = 'codex-rs-android-arm64.delta'


def make(apk, previous=None):
    data = apk.read_bytes()
    with zipfile.ZipFile(apk) as z:
        core = z.getinfo('lib/arm64-v8a/libcodex_core.so')
    name, extra = struct.unpack_from('<HH', data, core.header_offset + 26)
    start = core.header_offset + 30 + name + extra
    size = core.compress_size
    header = struct.pack('<8sII32s', b'POCKET01', start, size, data[start:start+32])
    patch = header + data[:start] + data[start+size:]
    if len(patch) >= min(24*1024*1024, len(data)) or size < 32:
        raise ValueError('APK has no reusable Core block')
    source = previous.read_bytes() if previous else data
    _, at, count, key = struct.unpack_from('<8sII32s', patch)
    old = source.find(key)
    if old < 0 or patch[48:48+at] + source[old:old+count] + patch[48+at:] != data:
        raise ValueError('Incompatible source APK or invalid reconstructed bytes')
    dest = apk.parent
    (dest/PATCH).write_bytes(patch)
    sums = dest/'SHA256SUMS.txt'
    lines = sums.read_text('utf-8').splitlines() if sums.exists() else []
    lines = [line for line in lines if not line.endswith(('  '+APK, '  '+PATCH))]
    lines.extend([sha256(data).hexdigest()+'  '+APK, sha256(patch).hexdigest()+'  '+PATCH])
    sums.write_text('\n'.join(lines)+'\n', encoding='utf-8', newline='\n')
    print(f'{len(data):,} -> {len(patch):,} bytes, reconstruction verified')


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('directory', type=Path)
    parser.add_argument('--previous', type=Path)
    args = parser.parse_args()
    make(args.directory/APK, args.previous)
