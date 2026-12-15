# codex.rs 0.9.2 · Faster chat switching and live replies

This release fixes a stall when adding messages to a running task. The phone shows your message immediately and uses a separate receipt to confirm that Core accepted it. If the connection drops before confirmation, check the conversation before resending.

## Install or update

| Platform | Download | Instructions |
| --- | --- | --- |
| Windows x64, existing installation | [Offline upgrade tool](https://github.com/demacia1314/codex.rs/releases/download/v0.9.2/codex-rs-windows-x64-upgrade.exe) · 9.81 MiB | Let active tasks finish, close codex.rs and select the existing executable. Supports the original 0.8.0 through 0.8.12, 0.9.0 and 0.9.1 release files. |
| Windows x64, first install | [Standalone app](https://github.com/demacia1314/codex.rs/releases/download/v0.9.2/codex-rs-windows-x64.exe) · 187.49 MiB | Run the executable from a writable folder. The Windows files are unsigned. |
| Android ARM64 | [Signed native APK](https://github.com/demacia1314/codex.rs/releases/download/v0.9.2/codex-rs-android-arm64.apk) · 77.8 MiB | Install over the existing app to keep your data. This build replaces the bundled Core and requires the full APK. It fits the 96 MiB limit of older updaters. |
| iPhone and iPad | [Open the iOS web app](https://ios.codex.rs.demacia1314.icu/) | Open in Safari, choose Share, then Add to Home Screen. Open the installed app to sign in. The web app uses a connected computer. |

[Verify downloads with SHA-256](https://github.com/demacia1314/codex.rs/releases/download/v0.9.2/SHA256SUMS.txt) · [Download the offline interface tour](https://github.com/demacia1314/codex.rs/releases/download/v0.9.2/Preview.html) · [Open the administrator console](https://cms.codex.rs.demacia1314.icu/)

The Windows in-app updater can reuse compatible local components with a 9.26 MiB patch. The updater verifies the assembled program before switching. It defers cleanup of files still in use. The Android installer distinguishes download, storage, permission and installation errors. Future Android updates can reuse a compatible Core. Neither client deletes personal downloads.

## Conversations and files

- Open recent messages first and load earlier history on demand. Jump back with the arrow centered above the composer. The task list distinguishes a pending reply from active work.
- Answer an active single-choice question with one tap. For multiple selections, filter the options, select all visible entries or clear the selection before sending. Your draft and attachments stay separate.
- Open project links at a file or line range. Right-click a link for its destination, label or Markdown. In the Windows image viewer, Ctrl+C copies the image pixels.
- Choose a local folder or another computer from either Windows workspace selector. Import a device folder into a separate Android project. The original folder stays unchanged.
- Windows saves new pasted images, recorded notes and incoming attachments in the project's `.codex.rs/media` directory. Manually saved drafts use Windows user encryption under `.codex.rs/drafts`. Existing files remain where they are. Avoid sharing private attachments through shared or synchronized project folders.
- Automatic titles favor the subject and action. Placeholder prompts can pick up a better title from a later message. This runs locally without an extra model request.

## Phones and connected devices

- Use Chat, Devices, Friends and Me in the bottom bar. Switch themes under Me. Turn on fast mode from the effort slider when the selected model supports it.
- With an empty composer, stop the running task. Enter text or attach a file to send a follow-up. Choose system routing, a direct connection or a custom HTTP proxy on Windows and Android. The web app uses browser networking.
- Transfer model provider settings between your own online native devices. Compare the confirmation code on both devices. Replace is the default. Append keeps existing entries. The iOS app can coordinate the exchange without receiving provider secrets.
- Android Phone Use opens the relevant system settings. Android requires the user to enable accessibility and confirm individual actions.
- Pocket 0.9.2-2 keeps the signed-in device across supported restarts. Ordinary device sessions have no fixed 30-day cutoff. You can still revoke a device. Deleting site data can require signing in again.

## Deployment and verification

For self-hosting, update the [Linux x64 relay](https://github.com/demacia1314/codex.rs/releases/download/v0.9.2/codex-link-server-linux-x64), [web bundle](https://github.com/demacia1314/codex.rs/releases/download/v0.9.2/codex-link-web.tar.gz) and native clients together. [Web checksums](https://github.com/demacia1314/codex.rs/releases/download/v0.9.2/codex-link-web.sha256) and the [standalone iOS PWA bundle](https://github.com/demacia1314/codex.rs/releases/download/v0.9.2/codex-pocket-ios-pwa.zip) are included.

The [source archive](https://github.com/demacia1314/codex.rs/releases/download/v0.9.2/codex.rs-v0.9.2-source.zip) includes the test protocol and [review results](https://github.com/demacia1314/codex.rs/blob/v0.9.2/REVIEW-0.9.2.md). [Android component sources](https://github.com/demacia1314/codex.rs/releases/download/v0.9.2/android-third-party-source.zip) are separate.

Twenty-two of 30 review areas cleared the existing threshold. Evidence is incomplete for physical phone installation and performance, hardware audio, mobile network changes, input methods and third-party authorization. The previews use isolated fixtures, emulators and simulated responses.
