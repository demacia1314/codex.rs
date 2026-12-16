# codex.rs 0.9.7

- Stabilized sidebar status indicators: removed active-turn flicker and `Awaiting reply` flashes, aligned sidebar badge colors with the in-session phase colors (`Thinking`, `Writing`, `Using tools`), and removed `Stopped` from active tasks and project rows once a turn has ended.
- Redesigned the Windows Link/Friends window to follow the main window's dark/light and custom themes with crisp pixel-aligned borders and a more compact default size.
- Unified Android and iOS Pocket visuals with a dark cyber-pixel theme and matching crisp light theme across native views, cards, composers, and sheets.
- Streamlined same-account cross-device provider import: native devices under the same account now exchange encrypted provider configs automatically over X25519 + AES-256-GCM without dual-device confirmation.
- Persisted conversation fork lineage locally and upgraded the sidebar tree to display nested forks at arbitrary depth with continuous guide rails, active-branch highlighting, and collapsible branch pills.
- Redesigned the bulk delete toolbar and selection rows with crisp checkboxes and timestamps, paired with a smooth cyber scanline particle dissolve and gap-collapse animation (respecting Reduced Motion).
- Includes all 0.9.6 improvements: custom-alias voice audio retention, encrypted persistent Android provider keys, Android Phone Use Full Access mode, and shorter model labels / message copy in Pocket.

## Installation

[Download the release](https://ios.codex.rs.demacia1314.icu/downloads/) and verify the files against SHA256SUMS.txt. Windows executables are unsigned. For an offline upgrade, finish tasks, exit codex.rs and select your original executable (0.8.0–0.8.12 or 0.9.0–0.9.6). Install the signed ARM64 APK over the existing app to retain your data. On iPhone and iPad, reopen Pocket to load the updated web app.

[Android component sources](https://ios.codex.rs.demacia1314.icu/downloads/v0.9.3/android-third-party-source.zip)
