# codex.rs 0.9.8

- **Android Phone Use reliability & app navigation**: Persisted Full Access across restarts, decoupled overlay failures from accessibility service binding, added `flagRetrieveInteractiveWindows` + topmost application window resolution for HyperOS/ColorOS/OriginOS, added child-label extraction for clickable containers, relaxed false `[PHONE_STALE]` checks on live dynamic screens, and added `phone_apps`, `phone_open_app`, and `phone_home` tools.
- **Redesigned punch-hole Dynamic Island & independent Floating Ball toggle**: Replaced the old flat status strip with a hardware-cutout-aware Dynamic Island (`DisplayCutout.getBoundingRects()`) featuring a camera-safe split-wing live pill, spring-physics morphing into an interactive Live Activity card (tap to expand without accidental stop, swipe up or tap outside to fold, long-press to return, completion pulse), and independent **Floating ball** / **Dynamic Island** toggles with magnetic edge-snap and idle auto-dim.
- **Mobile & desktop voice capture fixes**: Fixed voice clip ring-buffer eviction (`push_front` before `truncate(4)`), added Android canonical path matching for `/data/data` vs `/data/user/0`, and preserved upstream HTTP status codes so unsupported native-audio endpoints report explicit audio errors instead of generic unknown failures.
- **Unified desktop bulk-delete bar & floating notification toast pipeline**: Aligned the sidebar bulk-delete card, pixel checkboxes, and fork pills with `codex.rs`'s native 2px chamfered pixel style (`widgets::panel` / `widgets::Button`), and replaced the full-width top notice and navigation-error slabs with a floating chamfered pixel toast (semantic tones, bespoke 2px pixel icons, smooth slide/fade transitions, hover-paused auto-dismiss countdown, inline Retry/Reconnect actions, and clean deletion counts without `Failed 0`).

## Installation

[Download the release](https://ios.codex.rs.demacia1314.icu/downloads/) and verify the files against SHA256SUMS.txt. Windows executables are unsigned. For an offline upgrade, finish tasks, exit codex.rs and select your original executable (0.8.0–0.8.12 or 0.9.0–0.9.7). Install the signed ARM64 APK over the existing app to retain your data. On iPhone and iPad, reopen Pocket to load the updated web app.

[Android component sources](https://ios.codex.rs.demacia1314.icu/downloads/v0.9.3/android-third-party-source.zip)
