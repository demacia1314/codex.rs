use flate2::{Compression, write::GzEncoder};
use sha2::{Digest, Sha256};
use std::{env, fs, io::Write, path::PathBuf, process::Command};

fn main() {
    let directory = PathBuf::from("target/runtime");
    for source in ["tools/engine.rs", "tools/build-runtime.ps1"] {
        println!("cargo:rerun-if-changed={source}");
    }
    let components = [
        "codex-rs-engine.exe",
        "codex-code-mode-host.exe",
        "codex-command-runner.exe",
        "codex-windows-sandbox-setup.exe",
        "rg.exe",
        "LICENSE-Codex",
        "NOTICE-Codex",
        "LICENSE-ripgrep",
        "LICENSE-rusty-v8",
    ];
    let executable = directory.join("codex-rs-engine.exe");
    let modified = |path| fs::metadata(path).and_then(|meta| meta.modified()).ok();
    let built = modified(executable.as_path());
    if components
        .iter()
        .any(|name| !directory.join(name).is_file())
        || ["tools/engine.rs", "tools/build-runtime.ps1"]
            .iter()
            .any(|path| modified(std::path::Path::new(path)) > built)
    {
        let status = Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
                "tools/build-runtime.ps1",
            ])
            .env_remove("CARGO_ENCODED_RUSTFLAGS")
            .env_remove("CARGO_MAKEFLAGS")
            .status()
            .expect("Start the Rust runtime build");
        assert!(status.success(), "Unable to build the Rust runtime");
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    // Keep the manifest byte-for-byte compatible with existing cache IDs and
    // deltas. Allocation sizes are build metadata, outside that fingerprint.
    let mut manifest = String::new();
    let mut sizes = Vec::with_capacity(components.len());
    for name in components {
        let file = directory.join(name);
        println!("cargo:rerun-if-changed={}", file.display());
        let bytes = fs::read(&file).expect("Missing runtime component");
        sizes.push(bytes.len());
        let digest = format!("{:x}", Sha256::digest(&bytes));
        let mut encoder = GzEncoder::new(
            fs::File::create(out.join(format!("{name}.gz"))).unwrap(),
            Compression::fast(),
        );
        encoder.write_all(&bytes).unwrap();
        encoder.finish().unwrap();
        manifest.push_str(&format!(
            r#"("{name}", "{digest}", include_bytes!("{name}.gz")),"#
        ));
    }
    let id = format!("{:x}", Sha256::digest(&manifest));
    fs::write(
        out.join("runtime.rs"),
        format!(
            r#"const ID: &str = "{id}";
        const SIZES: &[u64] = &{sizes:?};
        static COMPONENTS: &[(&str, &str, &[u8])] = &[{manifest}];"#
        ),
    )
    .unwrap();
}
