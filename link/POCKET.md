# Codex Pocket 0.9.10

The PWA build is **0.9.10-1**. Windows and native Android use the **0.9.10** release.

## Conversations

Tap the temporary chat icon beside **New** to use tools with the current permissions and return to the chat during this session. Temporary chats stay out of saved history. Closing the session clears them. The model service may keep records, and files written by tools remain in the project.

Tap **Delete** or swipe a row to the right to delete a conversation permanently. Stop active turns first. If a fork depends on the chat, delete the fork first, including any archived forks. Remote deletion, temporary chats and remote host updates require your own computer, a 0.9.10 host and a 0.9.10 Link relay.

## iPhone and iPad

Open [codex.rs Link for iOS](https://ios.codex.rs.demacia1314.icu/) in Safari. For the hosted service the PWA runs at the root of this domain. The administrator uses a [separate console](https://cms.codex.rs.demacia1314.icu/). Sign in at the new origin even if a previous bookmark was signed in. If you used an old Home Screen icon, add the new address again.

**Self-hosting**. Use the Link server from the 0.9.10 release. It includes the full static application at **/app/**. Keep the trailing slash. If a reverse proxy maps **/codex-link/** to the server root, forward **/codex-link/app/** unchanged below that prefix, alongside **/codex-link/api**. Use a trusted HTTPS origin. The optional web ZIP contains the same shell for independent static hosting at the same path and origin as that API. Opening index.html from Files cannot connect to a Link server.

Open the URL in Safari and choose Share → Add to Home Screen. Sign in with your codex.rs account. Open an online desktop session and choose a conversation. Tap the current effort level for its slider and the Fast option where supported. Drag the pixel handle or tap a mark. Auto leaves the level up to the model. Off is a separate choice on models that offer it. Hold the voice pad to record. Release to send the recording immediately or slide up to cancel.

During a running turn, type a message or attach a file and use **Send** to steer that turn. Empty the input to show the square stop control. Your text appears locally while the request is in flight. A host receipt confirms acceptance by Core. A long command or a model already producing a reply may continue until Core consumes the new input. A changed turn or permission can prevent delivery. If confirmation is missing, check the destination before retrying. A timed-out request is never silently resent.

Choose **New** on a connected computer to pick its project folder. A Windows host running 0.9.2 can offer up to 64 saved projects to controllers on the same account. To use another folder, add it on the host first. With an older host, use the current conversation’s folder.

Use Chat to return to conversations, Devices to switch hosts, Friends to review access, and Me to manage device sessions. The branch icon continues from the selected turn. Editing the last supported prompt creates a separate branch and restores its text. Both require a host with this capability. Tap the down arrow above the composer to follow the latest reply even as its height changes. Scroll up to pause following.

An active question stays above the composer. Tap a single choice to send it. For multiple selections, filter the list or select all visible options, check the count and tap **Send**. A question with multiple groups sends after each group has an answer. Collapsing the panel keeps your selections. Your unfinished message and attachments stay separate. Expired prompts cannot submit an answer to a past turn.

Tap a web link or a conversation you have access to. Hold the link to copy its address, label or Markdown. A file on the paired computer stays there. Open it in the Windows client or copy the path on your phone. In an on-device Android chat, a link to a text file in the current project can also open that file at the indicated line.

A command can finish successfully without printing text. A separate notice marks an interrupted turn, a failed turn or a turn that finished without a final answer.

In a Home Screen window, the navigation surface extends under the home indicator. The buttons stay in the safe area. Find the theme and application version under **Me**. Use **Check for updates** there to refresh after a deployment. Save unsent text before reloading. An older installation may first open its cached page. Keep it online while the update finishes. If the older app already lost its login, sign in once from the new Home Screen app. A bookmark installed from a different domain should be replaced.

The service worker caches the public shell only. On HTTPS the browser keeps a Secure, HttpOnly, host-only session cookie. Pocket renews browser retention on launch. Link has no fixed ordinary device expiry. Opening Pocket again restores the same device. Clearing site data, removing the app or browser storage eviction can require another login. Safari and a Home Screen app can have separate storage. Use one installation consistently. A non-secret local selector lets the server replace an old session after a fresh password login on that installation. Clearing all site data removes this selector too.

The installation selector is also committed to IndexedDB before sign-in. If the browser process ends before the first persistent cookie write, Pocket can sign a one-use server challenge with a non-exportable, sign-only Web Crypto key. It cannot use the selector or the device name to authenticate. This extra step is available for the first 24 hours at most. A normal cold launch that returns the cookie retires it. A reload or second tab during the first 90 seconds can still see the in-memory cookie. Neither interval limits the lifetime of a signed-in device. Disabling site storage, removing site data or losing the first cookie on a browser without key storage may require a password again.

Select **Me → Sign out** on a shared phone. If offline, reconnect to complete sign-out or revoke the device from another signed-in client. To review older devices with the same name, open **Devices** or **Me**, tap the group of offline devices and check the login dates and IDs before removing selected devices. Devices are never revoked based on their names alone.

Text drafts are held separately for each chat, including new chats in the same project. Draft files share a 64 MiB memory limit. Reloading can lose drafts. The app requires network access to send messages. Browser camera, microphone, background execution and installation depend on the browser and device. No native Core or system accessibility service runs in this web app.

## Type and appearance

Switch between light and dark themes under **Me**. Pocket prefers Microsoft YaHei where available and otherwise uses the system font. Existing local font choices are retained. These packages do not distribute Microsoft fonts.

### Import providers

In **Devices**, pick another online device on the same account. **Replace** is the default. **Append** keeps existing records. Same-account transfers between your own native devices complete automatically over X25519 + AES-256-GCM end-to-end encryption without dual-device confirmation. This transfers provider configuration, including API keys. ChatGPT sign-ins, conversation permissions and proxy settings stay on their original device. Only Windows and native Android hold the transfer keys. An iPhone can start an exchange between two eligible devices. Android encrypts imported providers and API keys in app-private, non-backed-up storage so they survive app updates. Conversation-specific provider routes remain unbound after a restart until selected again.

## Android

**General → Proxy** offers **System**, **Direct** and **Custom**. For Custom, enter an HTTP proxy such as `proxy.example.com:8080` or `http://[::1]:7890`. HTTPS uses CONNECT. Omit credentials, paths and query strings. A loopback address points to the phone itself. The preference stays on this phone. System mode uses Android’s proxy selector for Link and the model service. Direct mode bypasses HTTP proxies for Link, transfers, model requests and app updates. Existing requests can finish on their previous route. If the static proxy inherited by Core changes, the app waits for an idle moment, checks the project and turn IDs, and hands off the session. A completely empty chat keeps its unsent text and file. A failed check blocks new turns until you tap **Retry** or revert the change. External tools may have their own network settings. The switch does not override a device VPN. The iOS PWA uses the browser’s connection settings.

Switching the Android language in a conversation updates the visible controls in place. If Android replaces the activity in the same process, Pocket can recover unsent text and selected files in memory. Link verifies the signed-in device and conversation again. A thread that already has messages on the phone may need to be reopened from local history. A replacement never replays a submitted message, restarts microphone capture, repeats an approval or resumes a recurring action. Closing the app process clears these drafts. Provider keys are encrypted at rest on this device and survive app updates.

During local startup the indicator follows Core initialization, model discovery and chat creation. If a step fails, tap **Retry**. Unsent text and completed attachments stay in memory until you leave local mode. A new empty chat can recover the matching draft from the same project. Reopen existing conversations from History. Sign in to the same account and workspace before opening an account draft. Check the conversation before retrying a message whose receipt was lost. Recording and playback stop if the local session ends.

The task clock includes time spent on approvals. First response time runs from dispatch to the first visible reply. Averages use completed turns with a reply. They exclude time blocked on a decision for the current turn. Overlapping reviews count once, and continued output keeps the timer running. Speed also requires reported output token counts.

A file chosen during a connection interruption stays with its original draft. Wait for that same authorized chat to reconnect before sending. Switching chats while the picker is still open or losing permission cancels the pending selection.

The ARM64 APK includes Link and on-device Codex Core. Choose **Chat** on the left of the bottom bar to start a local chat. Download the signed APK for your release and install it over the existing app. Keep the original app and its data. Older clients need this manual update when GitHub is unavailable. Keep enough space for the full APK, the system install session and extracted native libraries.

Version 0.9.3 and later check the [download site](https://ios.codex.rs.demacia1314.icu/downloads/) first and GitHub second. Both sources require the same signed index. If the transfer stops, the client can request the remaining bytes from another source for that exact release. Compatible builds reuse the installed Core. The full APK is still verified before Android confirms installation. From iOS, **Me → Get the app** opens the download site on the hosted PWA.

Link controls a paired desktop. On device runs the bundled Android build of Codex app-server under the app UID. Chat needs a network model service. Use **Providers** to choose Responses or Chat Completions and enter an HTTPS base URL and key. Leave the model ID empty to use Core’s picker, or pin a specific ID for that service. Do not append the request path. Chat requires a compatible streaming endpoint with tool calls. The client asks for usage in the final stream chunk. Missing counts stay unknown. This choice never changes a ChatGPT sign-in. The default is https://api.openai.com/v1. Review the full host in the native provider dialog. A selected service receives the conversation, including its history and attachments. Provider keys are encrypted on the device and retained across app updates. Unbound historical chats require provider selection before sending. Optional rotation assigns the next service to each new chat. Existing chats keep their binding. Failed requests never fall through to another provider. Only compatible models and endpoints work. Voice messages require a model and endpoint that accept audio. Model usage may incur charges.

During local work, **Send** adds text, a file or a voice note to the running turn. Release the voice pad to send a recording independently of the typed draft. To interrupt the task, clear the input and tap the square stop button. If Core has finished that turn, review the conversation before sending the message again.

For a local project, open **Chat → New → Choose device folder** with Phone Use off. Android asks you to select a directory. The app copies visible files into a separate project and keeps your original folder unchanged. It skips dotfiles and hidden directories such as .git. Each import permits up to 4,096 entries, 24 subdirectory levels and 128 MiB in total. Switching to an existing project keeps its files.

While a local request is in progress, switching to a picker or another app can show a temporary Android transfer notification. Tap it to return or tap **Stop** to interrupt that request. Use **On-device tools → General → Task notifications** to open Android’s notification settings. The service ends on return, completion or cancellation. The operating system may still limit background execution. No recording starts from a notification.

The menu contains projects, a text editor, Git, an interactive system shell, local extensions, a foreground-only interval task, history controls and themes. Projects are private to the app. The terminal accepts direct user input with the permissions of the Android app. The model has no unrestricted shell. Local image attachments are converted to JPEG, video sends four frames and text files must be small UTF-8 documents. Core receives voice as audio. In Link mode the original attachment is transferred to the paired desktop.

### ChatGPT on this phone

Turn off **Phone Use** before signing in. Open **On-device tools → General → ChatGPT** or find ChatGPT under **Extensions**. Confirm the device login, then open the official page from the protected dialog. Enter only the code you requested on this phone. Never send a device code in a chat. If you cancel, start again with a fresh code.

After sign-in, select **New** beside ChatGPT to start a separate conversation. The API chat and draft stay with their original provider. The current project files are still shared by chats in that project. Account conversations and forks require the same user and workspace to reopen. Provider keys and device login are independent.

Hold to talk, release to send, or slide up to cancel. The current model receives the audio directly. An endpoint that rejects audio will return an error. Pocket does not send your voice to a separate transcription service.

Tap **Stop** to cancel pending media processing. Data that has already been uploaded cannot be recalled. Android 8.0 can process videos up to 9 megapixels per frame. A local video sends four stills without audio. A Link video transfers the file to the desktop.

Sign out under **ChatGPT** to hide account conversations and end the Core session's access. Local history remains on this device. Core keeps the login in memory. If it exits or needs to restart after a static proxy change, sign in again. Online services and marketplace access depend on account permissions.

### Plugin sources

In **On-device tools → Extensions**, open **Installed** or **Local plugins** to filter by name or source without a network request. **Marketplace** uses the catalogs available to the signed-in Core account. A model provider key alone may give no access to the online directory. Search all, workspace or personal results. Policy-restricted entries remain visible with details.

Use **Add from GitHub** to preview a public repository by name (owner/repository) or GitHub HTTPS URL. No GitHub token is required. Review the default branch revision before adding the source. Use **Marketplaces → Check for updates** to review added and removed plugins. Nothing downloads at startup. A catalog update leaves installed plugin versions in place. GitHub archives can contain up to 48 MiB compressed, 96 MiB unpacked, 12,288 entries and 100 plugins. A single file can be up to 24 MiB. The preview checks manifests first. Confirming unpacks the plugin folders from that same download. Cancelling releases the temporary copy.

You can also use **Import marketplace** with a local ZIP. The archive must have a single .agents/plugins/marketplace.json at the root or in one enclosing directory. For both sources, each imported entry must refer to a bundled directory with a matching plugin manifest. The preview identifies skipped external URL and Git subdirectory entries. Pocket does not download these dependencies. A catalog with no bundled plugins cannot be added. Core recognizes the Agent Plugins v1 schema in plugin.json and its legacy .codex-plugin, .claude-plugin and .cursor-plugin layouts. Local ZIP limits are 24 MiB compressed and unpacked, 1,024 entries and 100 plugins. Review the source name and included plugins. Only add trusted packages. Installing a plugin is a separate confirmation. Plugins may include commands, hooks, tools and scheduled tasks.

Uninstall unwanted plugins from **Installed**. Removing a ZIP source under **Local plugins → Marketplaces** clears its imported source copy and leaves the original ZIP alone. To replace the package, remove the old source first. Adding a duplicate name is blocked.

### Phone Use

Open **Me → Settings → Phone Use**. Android lists the service as **Codex Phone Use** under Accessibility → Downloaded apps or Installed services. Enable it, return to codex.rs, then tap **Enable Full Access**. If Android 13 or later blocks the switch, check the app information page. After verifying the installation source, allow restricted settings when Android offers that option. The floating button and active-task status pill use the accessibility overlay, so neither Android draw-over-app access nor an OEM floating-ball setting is needed. Send a task and switch to the target app. The chosen model can inspect available controls and perform each supported action without per-action confirmation. Tap the status pill or floating control to stop. Locked and sensitive screens remain blocked. Phone Use runs only in the on-device Core session.

### Verification and source

- Android dependencies are pinned by archive and per-file SHA-256 in android/core.json. The APK includes license files in its assets. The companion source archive includes Git, libiconv, PCRE2, zlib and the Termux package build recipes. See https://github.com/termux/termux-packages and https://github.com/openai/codex.
- Run **python link/server/tests/pocket_offline.py** to check cold reload with the loopback origin shut down.
- Run **python link/server/tests/pocket_viewport.py** to check simulated safe areas, keyboard dismissal and rotation sizes. Run **python link/server/tests/pocket_upgrade.py link/target/release/codex-link-server.exe** to replay an old web installation. An optional last argument points at a saved older web bundle.
- Run **python link/server/tests/pocket_sessions.py link/target/release/codex-link-server.exe** for HTTPS cold starts, offline sign-out, account revocation and roster cleanup. The isolated test needs Playwright, Chromium, WebKit and Python cryptography.
- On Windows, install psutil in the test environment and run **python link/server/tests/pocket_termination.py link/target/release/codex-link-server.exe --delays 0 500 3000 6000 15000 33000**. This ends only Playwright processes associated with disposable browser profiles. It checks repeated process loss, immediate reload, concurrent windows, online and offline sign-out and revocation. Physical iOS testing is still required.
- From the repository root, run **python link/server/tests/pocket_fixture.py link/target/release/codex-link-server.exe** with Playwright Chromium and WebKit installed. It creates a temporary account on a disposable local relay. Run **python link/server/tests/pocket_pressure.py** for race, layout, failure and timing checks.
- Run **javac --release 11 -d target/pool-check link/android/ModelPool.java link/android/tests/ModelPoolCheck.java**, then **java -classpath target/pool-check icu.demacia1314.codex.ModelPoolCheck**.
- The companion delta generation tools are tools/new-android-delta.py and tools/new-release-delta.ps1. Keep the full artifacts and SHA256SUMS.txt with the published deltas. A missing or incompatible base requires the full package.
