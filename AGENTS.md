# codex.rs

Native Rust client for Windows x64. The UI uses egui and wgpu. The bundled engine is built from the revision pinned in the runtime tools.

## Code map

- Window and panels live in `src/app.rs` and `src/app/`.
- Keep thread-specific state in sync with `src/chat/live.rs`. The session worker owns the running engine in `src/engine/worker.rs`.
- Keep model traffic in `src/gateway.rs` and provider translation in `src/compat.rs`.
- Use the existing Chinese and English labels, theme colors and reduced-motion setting for new controls.

## Checks

- `cargo fmt --all --check`
- `cargo test --release --locked --workspace`
- `cargo clippy --release --locked --workspace --all-targets --all-features -- -D warnings`
- For a standalone binary, run `cargo rustc --locked --release -p codex-rs --bin codex-rs -- -C target-feature=+crt-static` followed by `./tools/test-standalone.ps1`.

Use isolated application data for integration tests. The `ui-smoke` feature renders fixture data and is for development builds. See [GUIDE.md](GUIDE.md) for the build dependencies and runtime cache.

## GitHub releases

Write every release title, release note, download label, and asset description in English. Before publishing, check the rendered notes, including any automatically generated text, for untranslated content.
