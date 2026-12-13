use anyhow::{Context, Result, ensure};
use flate2::read::GzDecoder;
use sha2::{Digest, Sha256};
use std::{
    env, fs, io,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

include!(concat!(env!("OUT_DIR"), "/runtime.rs"));

fn root() -> Result<PathBuf> {
    let root = PathBuf::from(
        env::var_os("LOCALAPPDATA").context(crate::i18n::text("找不到本机应用数据目录"))?,
    );
    ensure!(root.is_absolute(), "LOCALAPPDATA must be absolute");
    Ok(root.join(crate::APP_NAME))
}

pub fn home() -> Result<PathBuf> {
    Ok(root()?.join("home"))
}

// Decompression may still be running when a cold-start window closes.
// Stop between blocks so NamedTempFile gets dropped before the runtime exits.
static STOPPING: AtomicBool = AtomicBool::new(false);
pub fn stop() {
    STOPPING.store(true, Ordering::Relaxed);
}
const BLOCK: usize = 256 * 1024;

fn matches_digest(path: &Path, expected: &str) -> bool {
    let Ok(mut file) = fs::File::open(path) else {
        return false;
    };
    let mut hash = Sha256::new();
    let mut buf = vec![0; BLOCK];
    while !STOPPING.load(Ordering::Relaxed) {
        match file.read(&mut buf) {
            Ok(0) => return format!("{:x}", hash.finalize()) == expected,
            Ok(n) => hash.update(&buf[..n]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    false
}

fn install_component(dir: &Path, name: &str, digest: &str, compressed: &[u8]) -> Result<()> {
    let path = dir.join(name);
    if matches_digest(&path, digest) {
        return Ok(());
    }
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    let mut decoder = GzDecoder::new(compressed);
    let mut buffer = vec![0; BLOCK];
    loop {
        ensure!(!STOPPING.load(Ordering::Relaxed), "Application closing");
        let n = decoder.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        temp.write_all(&buffer[..n])?;
    }
    temp.as_file().sync_all()?;
    ensure!(
        matches_digest(temp.path(), digest),
        "Invalid runtime component: {name}"
    );
    if let Err(error) = temp.persist(&path)
        && !matches_digest(&path, digest)
    {
        return Err(error.error.into());
    }
    Ok(())
}

pub fn prepare() -> Result<PathBuf> {
    static READY: Mutex<Option<PathBuf>> = Mutex::new(None);
    let mut ready = READY.lock().unwrap_or_else(|error| error.into_inner());
    let dir = root()?.join("runtime").join(&ID[..24]);
    let exe = dir.join("codex-rs-engine.exe");
    if ready.as_ref() != Some(&exe) || !exe.is_file() {
        fs::create_dir_all(&dir)?;
        for &(name, digest, compressed) in COMPONENTS {
            install_component(&dir, name, digest, compressed)
                .with_context(|| format!("{name} · {}", dir.display()))?;
        }
        *ready = Some(exe.clone());
    }
    Ok(exe)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repairs_damaged_component_and_rejects_bad_payload() {
        let dir = tempfile::tempdir().unwrap();
        let &(name, digest, compressed) = COMPONENTS.last().unwrap();
        let path = dir.path().join(name);
        fs::write(&path, b"broken").unwrap();
        assert!(install_component(dir.path(), name, "wrong", compressed).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"broken");
        install_component(dir.path(), name, digest, compressed).unwrap();
        assert!(matches_digest(&path, digest));
    }
}
