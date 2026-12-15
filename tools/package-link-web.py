"""Build the browser shell and the two-host static archive from public files."""
import argparse
import gzip
import hashlib
import io
import pathlib
import tarfile
import tempfile
import zipfile


ROOT = pathlib.Path(__file__).resolve().parents[1] / "link"
PUBLIC = (
    "app.css", "app.js", "font.js", "home.js", "icon.png", "index.html",
    "manifest.webmanifest", "pixels.svg", "sw.js", "theme.js", "touch.png",
    "typeface.js", "voice.js",
)


def source(path):
    if path.is_symlink() or not path.is_file() or not path.resolve().is_relative_to(ROOT):
        raise ValueError(f"Expected a regular project file at {path}")
    return path.read_bytes()


def prepare():
    ios = {key: source(ROOT / "pocket" / key) for key in PUBLIC}
    files = {"cms/index.html": source(ROOT / "server" / "admin.html")}
    files.update({"ios/" + name: data for name, data in ios.items()})
    manifest = "".join(
        f"{hashlib.sha256(data).hexdigest()}  {name}\n" for name, data in files.items()
    ).encode("ascii")

    # No filesystem metadata, account state, credentials, logs or local paths.
    archive = io.BytesIO()
    with gzip.GzipFile(filename="", fileobj=archive, mode="wb", mtime=0) as compressed:
        with tarfile.open(fileobj=compressed, mode="w", format=tarfile.USTAR_FORMAT) as tar:
            for name, data in files.items():
                entry = tarfile.TarInfo(name)
                entry.size = len(data)
                entry.mode = 0o644
                tar.addfile(entry, io.BytesIO(data))

    pwa = io.BytesIO()
    with zipfile.ZipFile(pwa, "w") as z:
        for name, data in [("README.md", source(ROOT / "POCKET.md"))] + [
            ("app/" + name, data) for name, data in ios.items()
        ]:
            entry = zipfile.ZipInfo(name)
            entry.create_system = 3
            entry.external_attr = 0o100644 << 16
            z.writestr(entry, data, compress_type=zipfile.ZIP_DEFLATED, compresslevel=9)
    return {
        "codex-link-web.tar.gz": archive.getvalue(),
        "codex-link-web.sha256": manifest,
        "codex-pocket-ios-pwa.zip": pwa.getvalue(),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=pathlib.Path)
    parser.add_argument("--check", action="store_true", help="Compare without writing")
    args = parser.parse_args()
    files = prepare()
    if not args.check:
        args.directory.mkdir(exist_ok=True, parents=True)
    for name, data in files.items():
        path = args.directory / name
        if args.check:
            if not path.is_file() or path.read_bytes() != data:
                raise SystemExit(f"{name} is missing or out of date")
        else:
            with tempfile.NamedTemporaryFile(dir=args.directory, delete=False) as temp:
                temp.write(data)
            pathlib.Path(temp.name).replace(path)
        print(hashlib.sha256(data).hexdigest(), name, sep="  ")


if __name__ == "__main__":
    main()
