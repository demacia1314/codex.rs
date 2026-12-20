# codex.rs 0.9.11

- **Encrypted cloud configuration sync (replaces peer provider import)**: Signed-in Windows desktop hosts now synchronize validated provider configurations and account display labels through the Link relay using optimistic revisioning (`configRead` / `configWrite` / `configRevisions`). API keys are encrypted at rest per account with ChaCha20-Poly1305 derived from the server master key, while ChatGPT access and refresh tokens always remain in local device storage. Added authenticated `client` binding, exponential backoff on transient/rate-limit failures, failed-hash deduplication, conflict re-reads, and automatic pull when `sync` reports a newer revision. Legacy peer-to-peer `op: "providers"` relay import has been retired (`410 Gone`), so update the Link relay and clients together.
- **Automatic browser-to-device-code sign-in fallback**: On Windows, when the local OAuth callback port is unavailable (`failed to start login server`), sign-in automatically falls back once to the device code flow with clear status text and prominent code display, without looping on terminal errors or opening unverified URLs.
- **Paste account JSON on Windows**: Added a **Paste JSON string** dialog in **Settings → Account & Engine → Local ChatGPT Accounts** reusing the exact same validation and DPAPI encryption path as file imports.
- **Android voice reliability & media cleanup**: Rehydrates selected voice clips by path when an older Core omits the omission marker (`ChatWire.voiceWithPath` / `voice::restore_from_path`), and tracks app-owned audio attachments under `cache/link-attachments` so deleting a thread removes its cached clips.
- **Mobile selectable text modal**: Long-pressing a remote message on Android/Link now opens a read-only selectable text dialog with **Copy selection** / **Copy all** instead of blindly overwriting the clipboard.

## Installation

[Download the release](https://ios.codex.rs.demacia1314.icu/downloads/) and verify the files against SHA256SUMS.txt. Windows executables are unsigned. For an offline upgrade, finish tasks, exit codex.rs and select your original executable (0.8.0–0.8.12 or 0.9.0–0.9.10). Install the signed ARM64 APK over the existing app to retain your data. On iPhone and iPad, reopen Pocket to load the updated web app. Once a Windows host is on 0.9.10 or newer, future updates can be triggered remotely from your phone via Link.

[Android component sources](https://ios.codex.rs.demacia1314.icu/downloads/v0.9.3/android-third-party-source.zip)
