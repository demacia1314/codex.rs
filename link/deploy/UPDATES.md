# Native releases

The [public download page](https://ios.codex.rs.demacia1314.icu/downloads/) hosts Windows x64 and Android ARM64 builds. The iOS application uses its own service worker. Its cache allowlist excludes the downloads directory and the API.

## Clients

From 0.9.3, Windows and Android query `codex-rs-stable.txt` on the download site. If that fails, the clients resolve the exact GitHub repository's latest stable tag and verify the index attached to that tag. Both paths use HTTPS, the device’s proxy selection and the same embedded Ed25519 public key. Requests contain no codex.rs login token, device label or account ID. The server can observe ordinary connection information, platform and app version.

A check reads at most 8 KiB per index. The signature covers the complete payload, including the channel, stable version, filenames, lengths and SHA-256 digests. Each client rejects a version below its installed version. A failed check does not mean that the application is current. An unavailable site can still delay discovery of a new version. A signature authenticates the published data, without guaranteeing its freshness.

A download is a separate user action. Only the two fixed download origins may be selected. GitHub asset redirects stay restricted to the existing asset hosts. The candidate must pass the original signed digest and size checks even after a change of source. A failed patch is never installed. The client can try the full file instead. Android checks the package and signing certificate before handoff to its system installer. On Windows the signed index is separate from Authenticode. The EXE files are unsigned.

Versions through 0.9.2 only check GitHub. If the repository is unavailable, use the Windows offline upgrade utility or install the signed Android APK over the existing app once.

## Publisher

- Keep the private signing key off the web server, source tree and release directory. The Windows publisher stores it under the current account's `%LOCALAPPDATA%\codex.rs\publisher\stable-ed25519.dpapi`. The APK certificate is separate. Keep access to the publisher's Windows profile. Losing the key requires distributing a new trust anchor to clients.
- The existing project has a pinned key in `link/client/src/publisher.pub`. Never replace it to sign a routine update. An independent fork should set its own two download origins, remove the upstream public key in its own source tree and run `python tools/sign-updates.py --initialize` once, on a separate publisher profile, before building. Python 3.11+ and the cryptography package with raw Ed25519 serialization are required.
- Match the Windows, Android and shared client versions. Finalize both release binaries, including Android signing, and verify their version numbers and certificate. Run `tools/new-release-delta.ps1` and, when the previous APK has a compatible Core, `tools/new-android-delta.py`. Verify the resulting patches. Do not include unrelated files in the release directory.
- Run `python tools/sign-updates.py --sign RELEASE_DIR` after finalizing the artifacts. This creates `codex-rs-stable.txt` once. Recompute `SHA256SUMS.txt` for all public assets except the checksum list itself. Include the signed index and both full applications when publishing on GitHub. Older clients still use the checksum file.
- To use the optional static host, include [downloads.inc](downloads.inc) in the iOS HTTPS server only. Validate nginx before reloading. Serve [downloads.html](downloads.html) as `/srv/codex-rs-downloads/downloads/index.html`. Edit the versioned URLs, notes and sizes for each release. Provide only immutable public files under `downloads/vX.Y.Z/`. Stage outside the served directory. Validate each file, then rename the entire version directory into place. Use ordinary read-only files, never symlinks. Confirm HTTPS, file sizes and byte ranges from outside the server.
- Atomically replace the top-level `downloads/codex-rs-stable.txt` with the exact bytes from the verified version directory, then publish the index page. Keep older directories available for downloads already in progress. Check the signed index with `cargo test --release --locked -p codex-rs public_updater_without_rest_or_auth -- --ignored --nocapture`. Set `CODEX_RS_VERIFY_PUBLIC_PACKAGE` to the full Windows EXE path to check it against the published digest.
