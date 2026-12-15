# codex.rs 0.9.3 · Signed update index and local links

Windows and Android now check a small, signed release index on the [download site](https://ios.codex.rs.demacia1314.icu/downloads/) first. If a previous installation cannot reach GitHub, use the links below to update once.

## Install or upgrade

| Platform | Download | Instructions |
| --- | --- | --- |
| Windows x64, existing installation | [Offline upgrade tool](https://ios.codex.rs.demacia1314.icu/downloads/v0.9.3/codex-rs-windows-x64-upgrade.exe) · 9.82 MiB | Let tasks finish, close codex.rs, then select the original EXE. Supports releases 0.8.0 through 0.8.12 and 0.9.0 through 0.9.2. |
| Windows x64, first install | [Standalone application](https://ios.codex.rs.demacia1314.icu/downloads/v0.9.3/codex-rs-windows-x64.exe) · 187.53 MiB | Use a writable folder. The Windows executable files do not carry Authenticode signatures. |
| Android ARM64 | [Signed APK](https://ios.codex.rs.demacia1314.icu/downloads/v0.9.3/codex-rs-android-arm64.apk) · 77.81 MiB | Install over your current app to keep local data. Do not uninstall first. |
| iPhone or iPad | [Open the PWA](https://ios.codex.rs.demacia1314.icu/) | In Safari, use Share, then Add to Home Screen. Sign in from the installed app. A connected computer is required. |

[File checksums](https://ios.codex.rs.demacia1314.icu/downloads/v0.9.3/SHA256SUMS.txt) · [Signed update index](https://ios.codex.rs.demacia1314.icu/downloads/v0.9.3/codex-rs-stable.txt) · [Offline tour](https://ios.codex.rs.demacia1314.icu/downloads/v0.9.3/Preview.html)

## What changed

- Windows and Android verify the publisher’s Ed25519 signature before offering an update. Each download remains pinned to one version, file size and SHA-256 digest across both sources. If neither index can be verified, settings show a failed check and a manual download link.
- Android can resume a partial file from the other source. Matching installations can reuse the bundled Core with the 9.40 MiB patch. The Windows patch is 9.27 MiB. Patches are for in-app use.
- Local development addresses such as `localhost:3000` and `127.0.0.1:5173` now work without a scheme. Use right-click or long press for link actions. The loopback address always refers to the device where the link opens. On iOS, a computer file path can be copied for use on that computer.
- The hosted iOS app adds a download shortcut for other devices under Me. The web shell is 0.9.3-1.
- Version 0.9.2 introduced paged history, live follow-ups, quick replies, native Android projects and clearer device login recovery. The offline tour uses sample screens from that release.

## Self-hosting

The [Linux x64 relay](https://ios.codex.rs.demacia1314.icu/downloads/v0.9.3/codex-link-server-linux-x64) embeds the new shell. A relay on 0.9.2 is compatible with the separately hosted [web clients](https://ios.codex.rs.demacia1314.icu/downloads/v0.9.3/codex-link-web.tar.gz). [Web checksums](https://ios.codex.rs.demacia1314.icu/downloads/v0.9.3/codex-link-web.sha256) and an [iOS bundle](https://ios.codex.rs.demacia1314.icu/downloads/v0.9.3/codex-pocket-ios-pwa.zip) are available separately.

The [source archive](https://ios.codex.rs.demacia1314.icu/downloads/v0.9.3/codex.rs-v0.9.3-source.zip) contains the publisher guide and review results. [Android component sources](https://ios.codex.rs.demacia1314.icu/downloads/v0.9.3/android-third-party-source.zip) are separate. Verification used isolated desktop and browser sessions, signed packages and local fixtures. No physical phones were tested.
