use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=CODEX_RS_UPGRADE_DATA");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let input = env::var_os("CODEX_RS_UPGRADE_DATA")
        .filter(|_| env::var_os("CARGO_FEATURE_OFFLINE").is_some());
    for name in ["upgrade.json", "upgrade.delta"] {
        if let Some(root) = &input {
            let source = PathBuf::from(root).join(name);
            println!("cargo:rerun-if-changed={}", source.display());
            fs::copy(&source, out.join(name)).expect("Prepare the offline package data first");
        } else {
            fs::write(out.join(name), []).unwrap();
        }
    }
}
