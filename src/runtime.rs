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

pub(crate) fn root() -> Result<PathBuf> {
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
const ENGINE: &str = "codex-rs-engine.exe";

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

fn install_component(
    dir: &Path,
    name: &str,
    digest: &str,
    compressed: &[u8],
    size: u64,
) -> Result<()> {
    let path = dir.join(name);
    if matches_digest(&path, digest) {
        return Ok(());
    }
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    // Concurrent engine/tool extractions otherwise grow in alternating
    // extents. Reserve each large file once, using the trusted build length.
    if size >= BLOCK as u64 {
        temp.as_file().set_len(size)?;
    }
    let mut remaining = size;
    let mut decoder = GzDecoder::new(compressed);
    let mut buffer = vec![0; BLOCK];
    loop {
        ensure!(!STOPPING.load(Ordering::Relaxed), "Application closing");
        let n = decoder.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        remaining = remaining
            .checked_sub(n as u64)
            .context("Oversized runtime component")?;
        temp.write_all(&buffer[..n])?;
    }
    ensure!(remaining == 0, "Incomplete runtime component: {name}");
    // Windows needs to flush the engine to map its executable image. Do
    // that here, in parallel with extracting the smaller tools. Leave the
    // disposable helpers on normal writeback rather than forcing a disk
    // barrier for each. Check every file before atomic rename and on first
    // use in each process. Rebuild a torn cache from the embedded bytes.
    if name == ENGINE {
        temp.as_file().sync_all()?;
    } else {
        temp.flush()?;
    }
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

pub(crate) fn cache_id() -> &'static str {
    &ID[..24]
}

// Borrow the same embedded bytes for extraction and incremental updates.
// A static table prevents separate codegen units from embedding multiple copies.
pub(crate) fn compressed_components() -> impl Iterator<Item = &'static [u8]> {
    COMPONENTS.iter().map(|&(_, _, data)| data)
}

pub(crate) fn component_names() -> impl Iterator<Item = &'static str> {
    COMPONENTS.iter().map(|&(name, _, _)| name)
}

pub fn prepare() -> Result<PathBuf> {
    // Deny DELETE on this directory while a frontend or session worker
    // may still need a helper, including the gap before process creation.
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_READ, FILE_SHARE_WRITE,
    };
    static READY: Mutex<Option<(PathBuf, fs::File)>> = Mutex::new(None);
    let mut ready = READY.lock().unwrap_or_else(|error| error.into_inner());
    let dir = root()?.join("runtime").join(cache_id());
    let exe = dir.join(ENGINE);
    if ready.as_ref().map(|(path, _)| path) != Some(&exe) || !exe.is_file() {
        fs::create_dir_all(&dir)?;
        let pin = fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(&dir)?;
        // Verification is I/O bound on a warm start. On first launch the
        // engine dominates decompression. Overlap it with the smaller tools
        // using a single additional thread and retain the cache lock until
        // every executable has passed its own digest check.
        let install = |engine: bool| -> Result<()> {
            for (index, &(name, digest, compressed)) in COMPONENTS.iter().enumerate() {
                if (name == ENGINE) == engine {
                    install_component(&dir, name, digest, compressed, SIZES[index])
                        .with_context(|| format!("{name} · {}", dir.display()))?;
                }
            }
            Ok(())
        };
        std::thread::scope(|scope| -> Result<()> {
            let helpers = std::thread::Builder::new()
                .name("runtime-tools".into())
                .spawn_scoped(scope, || install(false));
            let engine = install(true);
            match helpers {
                Ok(job) => job
                    .join()
                    .map_err(|_| anyhow::anyhow!("Runtime initialization interrupted"))??,
                Err(_) => install(false)?,
            }
            engine
        })?;
        *ready = Some((exe.clone(), pin));
    }
    Ok(exe)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incomplete_cache_writes_are_repaired_without_promoting_bad_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let &(name, digest, compressed) = COMPONENTS.last().unwrap();
        let &size = SIZES.last().unwrap();
        let path = dir.path().join(name);
        install_component(dir.path(), name, digest, compressed, size).unwrap();
        let expected = fs::read(&path).unwrap();
        // A power loss may leave even a correctly sized cache file torn.
        let mut damaged = expected.clone();
        damaged[expected.len() / 2..].fill(0);
        fs::write(&path, &damaged).unwrap();
        let truncated = &compressed[..compressed.len() - 2];
        assert!(install_component(dir.path(), name, digest, truncated, size).is_err());
        assert_eq!(fs::read(&path).unwrap(), damaged);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        install_component(dir.path(), name, digest, compressed, size).unwrap();
        assert_eq!(fs::read(&path).unwrap(), expected);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn preallocated_files_require_the_exact_decoded_length() {
        assert_eq!(SIZES.len(), COMPONENTS.len());
        let (i, &(name, digest, compressed)) = COMPONENTS
            .iter()
            .enumerate()
            .filter(|(i, _)| SIZES[*i] >= BLOCK as u64)
            .min_by_key(|(i, _)| SIZES[*i])
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let size = SIZES[i];
        for wrong in [size - 1, size + 1] {
            assert!(install_component(dir.path(), name, digest, compressed, wrong).is_err());
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
        }
        install_component(dir.path(), name, digest, compressed, size).unwrap();
        let path = dir.path().join(name);
        assert_eq!(path.metadata().unwrap().len(), size);
        assert!(matches_digest(&path, digest));
    }

    #[test]
    fn repairs_damaged_component_and_rejects_bad_payload() {
        let dir = tempfile::tempdir().unwrap();
        let &(name, digest, compressed) = COMPONENTS.last().unwrap();
        let &size = SIZES.last().unwrap();
        let path = dir.path().join(name);
        fs::write(&path, b"broken").unwrap();
        assert!(install_component(dir.path(), name, "wrong", compressed, size).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"broken");
        install_component(dir.path(), name, digest, compressed, size).unwrap();
        assert!(matches_digest(&path, digest));
    }
}
