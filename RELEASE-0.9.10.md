# codex.rs 0.9.10

- **Remote host update via Link (`远端更新`)**: Check, download, verify, and install+restart updates on your own online Windows `codex.rs` host directly from iOS Pocket PWA, Android native Link, or another Desktop Link client on the same account. Strictly owner-only (enforced by both Link relay and Windows host; never exposed to friends), requires an explicit confirmation prompt before installing, shows real-time host download/verify/restart progress, and preserves all desktop safety guards—automatically pausing at **Ready** with a clear blocker message if the host has running turns, active terminals, unsent drafts, or unsaved settings.
- **Fixed `$` shell/awk variable corruption in Markdown math rendering**: Replaced greedy inline `$...$` LaTeX matching across both the iOS PWA (`link/pocket/app.js`) and native Rust Link renderer (`link/client/src/transcript/math.rs`) with strict inline math heuristics. Shell and `awk` variables such as `$6`, `$1`, `$3`, and `"$d"` are no longer stripped of `$` or misrendered as italic serif math formulas, while genuine LaTeX inline expressions (`$x^2 + 1$`, `$\alpha + \beta$`) continue to render normally.
- **Clearer iOS PWA turn failure diagnostics**: Failed turn notices in iOS Pocket now surface structured reason descriptions (`[PARTIAL]`, `[AUDIO]`, `[INPUT]`, `[ACCESS]`, etc.) instead of a bare generic failure line.

## Installation

[Download the release](https://ios.codex.rs.demacia1314.icu/downloads/) and verify the files against SHA256SUMS.txt. Windows executables are unsigned. For an offline upgrade, finish tasks, exit codex.rs and select your original executable (0.8.0–0.8.12 or 0.9.0–0.9.9). Install the signed ARM64 APK over the existing app to retain your data. On iPhone and iPad, reopen Pocket to load the updated web app. Once a Windows host is on 0.9.10, future updates can be triggered remotely from your phone via Link.

[Android component sources](https://ios.codex.rs.demacia1314.icu/downloads/v0.9.3/android-third-party-source.zip)
