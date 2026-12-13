use anyhow::{Context, Result, ensure};
use flate2::read::GzDecoder;
use sha2::{Digest, Sha256};
use std::{
    env, fs, io,
    path::{Path, PathBuf},
    sync::Mutex,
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

fn matches_digest(path: &Path, expected: &str) -> bool {
    let Ok(mut file) = fs::File::open(path) else {
        return false;
    };
    let mut hash = Sha256::new();
    io::copy(&mut file, &mut hash).is_ok() && format!("{:x}", hash.finalize()) == expected
}

fn install_component(dir: &Path, name: &str, digest: &str, compressed: &[u8]) -> Result<()> {
    let path = dir.join(name);
    if matches_digest(&path, digest) {
        return Ok(());
    }
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    io::copy(&mut GzDecoder::new(compressed), &mut temp)?;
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
