# codex.rs 0.9.1 · On-device Core, conversation branches and smaller updates

## Choose your download

- **Windows x64, first installation** — Run [codex-rs-windows-x64.exe](https://github.com/demacia1314/codex.rs/releases/download/v0.9.1/codex-rs-windows-x64.exe) (186.5 MiB). It includes the engine.
- **Windows x64, existing installation** — Finish active tasks and exit codex.rs. Run [codex-rs-windows-x64-upgrade.exe](https://github.com/demacia1314/codex.rs/releases/download/v0.9.1/codex-rs-windows-x64-upgrade.exe) (9.34 MiB), select the old application, review the version and path, then confirm. Reopen it from its original location. The offline helper recognizes the exact 0.8.0 through 0.8.12 and 0.9.0 builds used to prepare it. Use the full executable for a different base.
- **Android ARM64** — Install [codex-rs-android-arm64.apk](https://github.com/demacia1314/codex.rs/releases/download/v0.9.1/codex-rs-android-arm64.apk) (119.1 MiB) over your existing app. Version 0.8.11 has a 96 MiB download cap and lacks the bundled Core. A manual installation is required once. Keep your existing app installed to preserve its data.
- **iPhone and iPad** — Open [Codex Pocket](https://ios.codex.rs.demacia1314.icu/) in Safari and choose Share, then Add to Home Screen. Open the Home Screen app and sign in to Link there. Replace any icon for the previous address. This PWA connects to an authorized desktop.
- **Link administrators** — Open the [new console](https://cms.codex.rs.demacia1314.icu/). Sign in again at the new origin. Self-hosters can use `codex-link-server-linux-x64`, the static clients in `codex-link-web.tar.gz` and the examples under `link/deploy/`. The separate `codex-pocket-ios-pwa.zip` contains the browser app and its setup guide.

Use the versioned links above for this release. The shared automatic channel stays on 0.8.11 to keep older Android clients within their download limit.

Check [SHA256SUMS.txt](https://github.com/demacia1314/codex.rs/releases/download/v0.9.1/SHA256SUMS.txt) before installing a download. The two delta files are inputs for compatible updaters. To save space, they reuse unchanged components and reconstruct the full target locally. Incompatible bases and invalid deltas fall back to a complete download. Keep enough space for the staged app and the previous version during installation. The desktop client removes its verified backup after Core is ready and retries busy files. Files you downloaded separately remain yours to remove.

## Highlights

- Pocket on HTTPS restores its signed-in device when reopened. Link removes the 30-day deadline for active ordinary devices. Review older offline devices by ID and sign-in date before removing them. Home Screen navigation fills the lower edge while keeping taps above the gesture area. Check the version in Me. Old cached pages need one online launch to switch. Temporary sharing limits still apply. Self-hosters should upgrade the relay first and forward the Pocket session cookie at the HTTPS proxy.

- Choose **Settings → General → Network → Use system proxy** in Windows. The default follows manual Windows proxy settings and inherited proxy variables. Turn it off for direct connections. Android offers the same choice under General. Requests already underway can finish on the old route. Core waits for active work before switching. The PWA uses browser networking.
- Find the current task in the project list, preview a conversation link, fork at a reply, return to the newest message and choose from suggested replies. Rewinding a prompt brings its content back without elevating access or overwriting the original draft. A branch starts read-only on Windows.
- Read compact, color-coded command and output sections. Distinguish a successful command that printed nothing from an interrupted turn or a missing final reply. Context usage reflects reported values.
- Start desktop recording with one click. On phones, hold to record and slide up to cancel. Review, play or remove a note before sending. Use the camera for photos or video, or pick a file.
- Android keeps native Link and adds local Codex Core, projects, Git, a terminal, extensions, a provider pool and a reviewable Phone Use overlay. Phone Use requires local permission and individual confirmations. A network model service is still required. Local video input uses four stills. Link transfers the original file.
- Preview a local plugin catalog or a public GitHub revision before adding it to Android. For mixed catalogs, the preview names skipped external plugins. Updating a catalog leaves installed versions in place.
- Mobile clients show a pending message immediately, reconcile duplicate acknowledgments, and keep recent drafts in memory across temporary disconnects. The desktop wakes the relay when an independent conversation is ready. The dashboard adds disk, memory, CPU, network and service charts with in-place refresh.

## Verification and limits

The Android package is signed. The Windows files have SHA-256 checksums and no Authenticode publisher signature. Tests used Windows, isolated relays and model fixtures, Android emulators, Chromium and WebKit. Physical Android and iPhone behavior, live microphones, cellular transitions, external account authorization and paid-model latency still need verification. Some device-specific or desktop-only functions remain unavailable on mobile. Android's floating control uses a standard overlay.

The source package includes the test protocol and the detailed results. Android component sources and license material are in `android-third-party-source.zip` and the APK.
