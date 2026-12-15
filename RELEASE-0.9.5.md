# codex.rs 0.9.5 · Conversation history and voice messages

Switch providers in a regular Windows conversation and send the next message with its existing history. The new provider receives that context. **Continue** sends only `continue` and leaves your draft alone.

- Each conversation keeps its own unsent text during the session, including new chats in the same project. Forks appear beneath their parents when both are visible.
- Tap the down arrow to follow the latest reply as it grows. Loading older messages or resizing the conversation keeps the latest text visible. Scroll up to read earlier messages.
- On Windows, select multiple conversations and confirm permanent deletion. Selected forks are deleted first. Stop running tasks before deleting them. A parent that still has dependent forks may require you to delete those forks first.
- On a phone, tap **Delete** or swipe right on a conversation to delete it permanently. This action cannot be undone.
- Use the temporary chat icon beside **New** to keep a conversation available while switching chats during the current session. Temporary chats stay out of saved history. Tools work with the current permissions. Changes made by tools and records retained by external services can outlive the conversation.
- Hold to record, release to send, or slide up to cancel. Audio is sent independently of the typed draft. The selected model and endpoint must accept audio.
- Request failures include more specific reasons and codes. Android Phone Use checks the screen after the review panel closes and reports why a control is unavailable.
- Signing out of ChatGPT on Android stops Phone Use. If the Link relay cannot confirm sign-out, remove that device from another signed-in client to revoke remote access.

## Install or upgrade

| Platform | Release file | Instructions |
| --- | --- | --- |
| Windows x64 | `codex-rs-windows-x64.exe` | Run the standalone app from a writable folder. |
| Windows offline upgrade | `codex-rs-windows-x64-upgrade.exe` | Finish tasks, close the app and select the original executable from 0.8.0 through 0.8.12 or 0.9.0 through 0.9.4. |
| Android ARM64 | `codex-rs-android-arm64.apk` | Install the signed APK over the existing app to keep local data. |
| iPhone and iPad | `codex-pocket-ios-pwa.zip` | Serve the app over HTTPS with the matching Link API. Open it in Safari and choose Share, then Add to Home Screen. |
| Self-hosted Link | `codex-link-server-linux-x64` | Upgrade the relay and the Windows host together. The relay includes the web app. Separate static sites can use `codex-link-web.tar.gz`. |

Remote deletion and temporary chats require the 0.9.5 relay, desktop host and mobile client on the same account. A temporary Link chat ends when its controller session expires.

Use `SHA256SUMS.txt` to verify downloads. The native update index carries an Ed25519 signature. The Windows executables are unsigned.

[Android component sources](https://ios.codex.rs.demacia1314.icu/downloads/v0.9.3/android-third-party-source.zip)
