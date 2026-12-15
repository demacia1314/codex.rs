# codex.rs Link

[Open the iOS PWA](https://ios.codex.rs.demacia1314.icu/) · [Administrator console](https://cms.codex.rs.demacia1314.icu/) · [Android and iOS guide](POCKET.md)

Use the native Android package for Link and on-device Core. The web app is for iOS and iPadOS. Both browser entry points use their own same-origin API. Sign in again at a new origin. Old web bookmarks redirect without forwarding credentials.

After upgrading a self-hosted Link server, reload open admin pages. Use the 0.9.2 or newer relay, Windows host and mobile client together for live delivery confirmations and provider imports. The new Android Core fits the older 96 MiB downloader. Install the full signed APK once when moving to the new Core. An in-place installation retains the app’s data.

Open **Friends** at the bottom right of the Windows app or press **Ctrl+Shift+L**. Sign in there and in the native Android app. Use one codex.rs account for your own devices. Choose **Register with an invite** on Android or **Register** on Windows, enter a username, device name and password, then use a four-character, case-insensitive single-use invitation from the administrator. User passwords must contain at least 6 characters and fit within 256 UTF-8 bytes. No QR code or email is required. Keep the Windows app running.

Use the keyboard’s **Done** action for sign-in fields. In a conversation, tap **Send** to add text or an attachment to a running turn. With an empty composer, the same control stops the turn. A local bubble appears immediately. A separate receipt confirms that the engine accepted the message. If delivery is uncertain, check the conversation before sending again. While connected, the client retries a delayed conversation read after about 5 and 15 seconds. If the conversation still has not loaded after 25 seconds, choose **Retry sync** or **Switch chat**. Windows keeps the current conversation visible while opening another one and offers retry after a 10-second read timeout. These retries do not repeat messages or approvals. Up to 16 inactive text drafts are kept in memory by device and chat until you sign out or the app process exits. Android also keeps up to three ready attachments across drafts (96 MiB total), including the current one. Cancel a transfer before switching chats to keep the file. Only the local copy is cached. Ending access or signing out clears the corresponding files.

On Windows, open the working folder dropdown on the welcome page or below the composer to add a folder or choose **Remote computer**. In a remote chat on Android or iOS, choose **New** to pick a saved project on the remote Windows computer. Only controllers on the same account receive the list. The host checks the requested project again before handing the draft to Core. On Android, **Chat → New → Choose device folder** imports a private copy of the visible files.

<p align="center">
  <img src="../assets/android-login.png" width="31%" alt="Android sign-in screen">
  <img src="../assets/android-devices.png" width="31%" alt="Personal and shared devices">
  <img src="../assets/android-friends.png" width="31%" alt="Friend requests and per-device access">
  <br><sub>Android 15 emulator · Chinese interface · sample accounts and devices</sub>
</p>

## Access

- Devices on your account can see and control your online clients. Revoke lost devices under **Me** on Android or **Account** on Windows. Ordinary devices stay signed in until sign-out, device revocation or an account reset. Disabling an account or ending all its sessions also revokes its devices. Upgrading removes the old deadline from still-valid ordinary devices only. The one-hour administrator API token and temporary sharing grants have separate lifetimes.
- The Windows friends window opens above the bottom-right launcher and remembers its position and size after a move or resize. Pin it to keep it on top. Use the online filter to find an online friend or copy your username to share it. Presence counts accepted friends once per account. Device names and session data are subject to separate permissions.
- To share a device, accept a friend request, then select **View** or **Control** on that device. Sharing starts private. A friend can see the shared device name and online status before connecting.
- Each friend connection requires the receiving device to approve a specific request within 90 seconds. Access lasts up to 30 minutes. The owner can decline, disconnect, change the grant or remove the friend. Changing a grant ends the corresponding incoming connections on that device. Other devices and the reverse direction are unaffected.
- **Control** can send messages, switch or create chats, stop a running turn and respond to supported tool approvals on Windows. This can change files and run commands with the permissions of that session. Only grant it to people you trust. Android can control the Windows client and receive notes. It does not expose the phone OS.
- On Android, open **Chat** for on-device Core. Use **Devices** for remote sessions and [provider import](POCKET.md#import-providers), **Friends** for sharing and **Me** for settings. Tap the chat title to switch conversations. A controller can follow a different chat without switching the Windows window. View-only access follows the shared session. The host advertises model, reasoning, speed and plan options for that conversation. A brief disconnection preserves drafts in memory.
- In the Android composer, toggle the microphone and keyboard, hold to record, slide up to cancel, then review and send. Use **+** for **Photo** (including video) or **File**. Open **Effort** to switch Fast mode or drag the slider. A live question stays above the composer. Tap a single choice to send it without replacing a draft. A pending bubble is local feedback. Wait for the host receipt before assuming delivery. On Android a network change or app resume prompts an immediate session check. During an outage you can read the last snapshot and tap **Retry now**. A retry refreshes the subscription and never replays a message, attachment or approval. Server rate limits still apply.
- The administrator overview uses a five-second background sampler. It shows the data volume, service and database sizes, memory, network counters, private subscription count and relay reservations. A reservation accounts for at least 2 MiB per file. Missing OS metrics are shown as unavailable. Values are sampled on the relay host.
- ARM64 builds from 0.8.4 check for updates at startup at most once per 12 hours. Choose **Download** and **Install** under **Me** or on the sign-in screen. Android confirms the installation and may ask for permission to install updates. The updater verifies the version, package, signer and SHA-256 digest. Cleanup is limited to app-owned cache files and its installer session. Install the latest APK manually if upgrading from a version before 0.8.4. The first move from the older Link-only app to an APK with on-device Core requires the complete APK. Compatible newer builds reuse the existing Core and verify the patched APK before installing.
- The Android UI and networking are Rust. A small Java bridge handles NativeActivity, inline text entry, media capture, file selection and Android Keystore. The APK targets ARM64 devices with Android 8+ and OpenGL ES 3.0.

## Privacy

Link is optional and separate from your model account. Live data passes through a trusted relay over HTTPS. The relay **can read** shared content. Conversation sharing has no end-to-end encryption. A separate provider import uses end-to-end encryption between two native devices. Compare the verification codes on both screens before approving a transfer. Each shared Windows view includes up to 36 recent messages (16,000 bytes of text), attachment names, up to 24 chat titles, current model, task state, metrics and supported approval prompts. A host can provide up to four independent views to authenticated controllers. Each is scoped to the authorized device and the current consent grant. Controller menus prioritize the foreground conversation, approvals, running and queued work, and open remote views before the recent history. Task badges in this menu are only sent to controllers. Temporary conversations are excluded.

Use **+** for Camera or File. Camera can capture photos or video. Switch the composer to voice, hold to record and slide up to cancel. Send one file up to 48 MiB at a time. Wait for the PC to acknowledge receipt before changing chats. A full upload bar means the relay has the bytes. Leaving early can still interrupt the download. If confirmation is lost, check the conversation before resending. The relay holds bounded chunks in memory and can read the file. Windows stores received files locally and verifies the transfer digest. The model receives a six-frame silent contact sheet for videos. Audio support depends on the model. Other documents use a local file reference. Avoid sharing sessions containing secrets.

Live snapshots and pending actions are held in memory. After a device stops reporting, it is considered offline after 40 seconds. A periodic sweep drops stale snapshots. Accounts, password hashes, session token hashes, friendships, grants, invitation hashes, encrypted copies of new codes and audit metadata are stored in SQLite. Windows uses DPAPI and Android uses Keystore-backed AES-GCM to protect the saved device session.

## Dashboard

The console uses a Secure, HttpOnly, SameSite=Strict cookie. Reloading the page resumes the session. The browser may still remove cookies. On shared computers choose **Sign out** before leaving. To revoke all console sessions for the administrator, open the audit tab and choose **Sign out all consoles**. Ordinary device sessions are unaffected.

In the invitation history, **Copy invitation** fetches a single code after authorization. The snapshot and audit entries contain identifiers only. Copying does not renew a code. For a record issued before 0.8.4, **Add original code** checks a known four-character value against its original keyed digest before storing an encrypted copy. Lost originals cannot be retrieved from digest-only records. Preserve the key file when moving hosts.

Sign in at the [administrator console](https://cms.codex.rs.demacia1314.icu/) and open the overview. On Linux, the service samples the host every five seconds, keeping the last five minutes of trends in memory. Choose host, network, disk or Link to inspect a sample. Pause refreshing to hold the chart in place. Client polling stops when the page is hidden or another tab is selected.

Expand **Service details and processes** for service CPU, resident memory, I/O, threads, file descriptors, the SQLite database and its WAL and shared memory files. Request counters cover the current service run, excluding metrics reads. Errors include client and authentication failures. Mean processing time excludes long-poll waits.

Storage refers to the filesystem containing the service working directory. The process table combines the ten highest CPU and ten highest resident memory readings, deduplicated by process. CPU percentages use total host capacity. Only the relay host is monitored. The sampler does not collect command lines or environment variables. Unavailable measurements stay blank. There is no need to run the service as root.

## Build

The desktop build is in the [guide](../GUIDE.md). For the server on Linux, run from the repository root.

```sh
cargo test --locked --release --manifest-path link/Cargo.toml -p codex-link-server
cargo build --locked --release --manifest-path link/Cargo.toml -p codex-link-server
```

Run the binary as a dedicated unprivileged user in a private, persistent directory with a restrictive umask. Run `codex-link-server init-admin` once, supplying a strong random password of at least 20 characters on standard input. Launch `codex-link-server` from the same directory. It stores `link.sqlite3` there and binds to `127.0.0.1:29186`. The first launch creates `invite.key`, a 32-byte HMAC-SHA256 key (mode 0600 on Linux). Keep the key private. Back it up separately from the database and restore both when migrating. Losing the key invalidates outstanding short invitations.

For dedicated browser hosts, use [the nginx example](deploy/browser.conf.example). Configure DNS and TLS for both hosts. At the console root, route only the HTML document and POST `/admin/api`. Pass the admin cookie through unchanged. At the iOS root, serve the public `/app/` assets and POST `/api` on that same origin. Forward Cookie, Set-Cookie, X-Codex-Pocket, X-Codex-Device and Authorization without modification. Do not enable cross-origin requests. Allow the manifest, icons, service worker, audio and font workers. Keep the mobile API separate from the administrator API. For a retired PWA origin, serve [retire-pocket.js](deploy/retire-pocket.js) with a JavaScript MIME type and Cache-Control no-store at the exact old worker URL. Redirect the remaining old shell paths. Redirecting the worker script itself can leave old installations running their previous cached shell. Use the retirement script only on an origin or path that no longer serves the app. Do not use one browser's service worker to serve the other host.

Allow **520 KiB** request bodies on every Link API proxy, including the existing native client route. A 240 KiB binary block uses 320 KiB of base64 before the JSON envelope. The service accepts up to 512 KiB of snapshot content plus 8 KiB of envelope. Smaller proxy limits can break both uploads and long conversation sync with HTTP 413. Keep proxy buffers in memory and disable response caching. Local upgrade and rollback tests use a disposable database with `python link/server/tests/upgrade.py OLD_BINARY NEW_BINARY`.

To update both sites independently while keeping the relay running, use [the static nginx example](deploy/browser-static.conf.example). Build with Python 3.9 or later from the repository root.

~~~sh
python tools/package-link-web.py target/web
python tools/package-link-web.py target/web --check
~~~

The tar archive contains only the console and the public iOS shell. Copy the archive and its manifest from a trusted build. Extract it under a new read-only release directory. In that directory run `sha256sum -c /path/to/codex-link-web.sha256` and confirm all files match. Point `/srv/codex-link-web/current` at that directory using an atomic symlink swap. Test both hosts and the API before removing the previous directory. To roll back, swap the link back. Increment the service worker cache version whenever an iOS asset changes. The separate ZIP contains the iOS app under `app/` and a setup guide.

For a prefixed self-hosted deployment, proxy `/codex-link/` over HTTPS to the loopback service, stripping the prefix. Overwrite `X-Real-IP` at your trusted edge, allow 30 seconds for long polls, disable caching and keep authorization headers and request bodies out of logs. Use a private encrypted tunnel if the proxy and server run on separate machines. When frps requires application heartbeats, set transport.heartbeatInterval on **both** frpc endpoints below the server timeout, even when TCP multiplexing is enabled. We tested a 20-second interval with a 90-second server timeout. The dashboard at `/codex-link/admin` uses the separate `admin` login. Forward POST requests to the nested /admin/api route with cookies, Set-Cookie and X-Codex-Admin intact. Keep the endpoint same-origin. Browser admin sessions remain valid until explicitly revoked. Administrators can pause registration, disable or enable accounts, reset passwords, end sessions, revoke a device, disconnect a link, and filter and export up to 2,000 recent audit events as CSV. Resetting a password signs out all devices on that account. Invitations default to 24 hours. Set a duration in minutes, hours or days, or select no expiration. Active invitations can be retimed or revoked. Even with no expiry, each code can be used only once. Existing 24-character invitations remain valid until expiry. To self-host, change `ENDPOINT` in [transport.rs](client/src/transport.rs) before building both clients.

For the Android release use PowerShell 7, JDK 21, Android SDK platform 35, SDK build tools and NDK r28c on Windows. Supply a private PKCS#12 keystore, set `JAVA_HOME` and load `CODEX_RS_SIGNING_PASSWORD` from a secret store. Keep signing keys and passwords out of the repository.

```powershell
rustup target add aarch64-linux-android
./link/android/build.ps1 -Tools $buildTools -Platform $androidJar -Ndk $ndk -KeyStore $keyStore
```

For Android catalog, transcription response validation, device code, phone action and import checks, run `./tools/test-android-catalog.ps1 -Serial emulator-####` with a running development emulator and its actual serial. The Android runtime exercise does not sign in or use the network. The packaging script only includes the production Java source files.

After building the emulator APK, run `./tools/test-android-lifecycle.ps1 -Serial emulator-####` on an unlocked x86_64 development emulator with API 29 or later. It checks the renderer from that APK in a disposable application with no permissions, sends a configuration event before surface creation and replaces the window five times in one process. It uninstalls only that test package.

Use `-Idle` to pause while drawing, spend four seconds on Home and return to the same process. The test posts redraws before the app stops. It checks focus on return and rejects a process using more than 25% of a CPU while stopped. No application data or permissions are needed.

Use `-Keyboard` to test opening, moving and closing the inline editor twice. Enable the on-screen keyboard on the test emulator. On API 26–28 the script skips the window replacement test. On API 29 and later it runs both. The older layout path reads the visible area from the decor window so a newly attached editor cannot briefly report a full-screen keyboard.

Add `-Video` for a four-color H.264 clip generated by a host FFmpeg build with libx264. The clip has one keyframe. In the disposable APK, the production Android decoder must return four distinct JPEG frames, each 800 by 450 pixels, in order. This covers the source-resolution fallback on API 26 as well as the scaled decoder on newer versions.

To check the transition from the platform splash to the first native frame, add `-ColdStarts 5` on an isolated portrait emulator with a clean AOSP launcher and API 31 or later. Install Python, NumPy and opencv-python on the host. This opt-in test records the emulator screen for six seconds per launch, excludes the system bars, checks for blank frames and interrupted icons, and discards the clips. It reports the time from the first recognizable icon to the last icon frame. On API 31 and 32 this includes a launch from the app drawer. Use `-Launcher` to run that path on later versions as well. Android 12 and 12L draw the first EGL frame into a child surface so the system can transfer its splash screen on the decor window without a two-second timeout. The recording checks continuity. For frame intervals, run `python tools/measure-android-frames.py --serial emulator-#### --seconds 30` during a continuous manual scroll. The compositor timestamps measure presentation intervals only.

Use the packaging script for both architectures. It verifies the locked winit and eframe archives before applying Android-only lifecycle fixes in the build directory. Early window events wait for the first surface. While paused, the event loop waits for the operating system to wake it and retains the next redraw for resume. NativeActivity shutdown exits the event loop and releases a suspended renderer without making calls into a detached GL context. The fixes leave the Cargo registry, the workspace lock file and the desktop renderer untouched. Review these fixes when upgrading those dependencies.

Use absolute paths. `$buildTools` contains aapt2 and zipalign. `$androidJar` points to the platform android.jar. The verified APK is written to `target/codex-rs-android-arm64.apk`. For a local x86_64 emulator build, install the matching Rust target and set `CODEX_ANDROID_EMULATOR=1`.
