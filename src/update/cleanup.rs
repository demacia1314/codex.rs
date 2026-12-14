//! Only remove files we can prove came from this installation. In particular,
//! never glob for executables, installer names or tempfile prefixes.
use super::{MAX_SIZE, Package, VERSION, verify};
use crate::runtime;
use anyhow::{Result, ensure};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io,
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::Path,
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::{GENERIC_READ, GENERIC_WRITE},
    Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, DELETE, FILE_ATTRIBUTE_REPARSE_POINT, FILE_DISPOSITION_INFO,
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE,
        FILE_SHARE_READ, FILE_SHARE_WRITE, FileDispositionInfo, GetFileInformationByHandle,
        MOVEFILE_WRITE_THROUGH, MoveFileExW, SetFileInformationByHandle,
    },
};

fn check(ok: i32) -> io::Result<()> {
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

pub(super) fn new_download(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .access_mode(GENERIC_READ | GENERIC_WRITE | DELETE)
        .share_mode(FILE_SHARE_DELETE)
        .open(path)
}

pub(super) fn disposition(file: &File, delete: bool) -> io::Result<()> {
    let info = FILE_DISPOSITION_INFO { DeleteFile: delete };
    // SAFETY: The handle and the correctly sized buffer outlive this call.
    check(unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileDispositionInfo,
            (&raw const info).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    })
}

// Unlike fs::rename on Windows, neither a swap nor a rollback may overwrite
// a different file created at the destination between checks.
pub(super) fn move_new(from: &Path, to: &Path) -> io::Result<()> {
    let wide = |path: &Path| {
        path.as_os_str()
            .encode_wide()
            .chain([0])
            .collect::<Vec<_>>()
    };
    let (from, to) = (wide(from), wide(to));
    // SAFETY: Both paths are NUL-terminated UTF-16 and remain valid here.
    check(unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), MOVEFILE_WRITE_THROUGH) })
}

fn identity(file: &File) -> Result<[u32; 5]> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: The handle is borrowed and info is a writable Win32 structure.
    check(unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) })?;
    ensure!(
        info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT == 0,
        "reparse point"
    );
    ensure!(
        info.nNumberOfLinks == 1 || file.metadata()?.is_dir(),
        "hard link"
    );
    Ok([
        info.dwVolumeSerialNumber,
        info.nFileIndexHigh,
        info.nFileIndexLow,
        info.ftCreationTime.dwHighDateTime,
        info.ftCreationTime.dwLowDateTime,
    ])
}

// OPEN_REPARSE_POINT only applies to the final component. Skip cleanup even
// through an ancestor junction (for example a redirected cache directory).
fn check_ancestors(path: &Path) -> Result<()> {
    ensure!(path.is_absolute());
    for parent in path.ancestors().filter(|p| p.has_root()) {
        ensure!(
            fs::symlink_metadata(parent)?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
        );
    }
    Ok(())
}

// Keep directory handles open without DELETE sharing while accessing children.
fn directory(path: &Path, delete: bool) -> Result<File> {
    let file = OpenOptions::new()
        .access_mode(GENERIC_READ | if delete { DELETE } else { 0 })
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    identity(&file)?;
    ensure!(file.metadata()?.is_dir());
    Ok(file)
}

fn exclusive(path: &Path) -> Result<File> {
    // WRITE rejects running executable images as well as active downloads.
    // Holding this handle through deletion closes the pathname-swap race.
    let file = OpenOptions::new()
        .access_mode(GENERIC_READ | GENERIC_WRITE | DELETE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .share_mode(0)
        .open(path)?;
    identity(&file)?;
    let meta = file.metadata()?;
    ensure!(meta.is_file() && meta.len() <= MAX_SIZE);
    Ok(file)
}

pub(super) fn rollback(backup: &Path, path: &Path, package: &Package) -> Result<()> {
    if path.try_exists()? {
        let mut failed = exclusive(path)?;
        verify(package, &mut failed)?;
        disposition(&failed, true)?;
    }
    move_new(backup, path)?;
    Ok(())
}

fn digest(mut file: &File) -> Result<String> {
    let mut hash = Sha256::new();
    io::copy(&mut file, &mut hash)?;
    Ok(format!("{:x}", hash.finalize()))
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    from: String,
    to: String,
    installed: String,
    previous: String,
    identity: [u32; 5],
}

fn scope(exe: &Path) -> String {
    format!("{:x}", Sha256::digest(exe.as_os_str().as_encoded_bytes()))
}

pub(super) fn record(exe: &Path, original: File, package: &Package) -> Result<()> {
    let receipt = Receipt {
        from: VERSION.into(),
        to: package.version.to_string(),
        installed: package.digest.clone(),
        identity: identity(&original)?,
        previous: digest(&original)?,
    };
    let app = runtime::root()?;
    check_ancestors(&app)?;
    let _app = directory(&app, false)?;
    let updates = app.join("updates");
    fs::create_dir_all(&updates)?;
    let _updates = directory(&updates, false)?;
    let temp = tempfile::NamedTempFile::new_in(&updates)?;
    serde_json::to_writer(temp.as_file(), &receipt)?;
    temp.as_file().sync_all()?;
    temp.persist_noclobber(updates.join(format!("{}-{VERSION}.json", scope(exe))))?;
    Ok(())
}

fn consume(exe: &Path, marker: &Path, version: &str) -> Result<()> {
    let file = exclusive(marker)?;
    ensure!(file.metadata()?.len() <= 2048);
    let receipt: Receipt = serde_json::from_reader(&file)?;
    let (old, new, running) = (
        Version::parse(version)?,
        Version::parse(&receipt.to)?,
        Version::parse(VERSION)?,
    );
    ensure!(version == old.to_string() && receipt.from == version && old < new && new <= running);
    if new == running {
        ensure!(digest(&File::open(exe)?)? == receipt.installed);
    }
    let backup = exclusive(&exe.with_extension(format!("previous-{old}.exe")))?;
    ensure!(identity(&backup)? == receipt.identity && digest(&backup)? == receipt.previous);
    disposition(&backup, true)?;
    drop(backup);
    disposition(&file, true)?;
    Ok(())
}

// Published GitHub asset sizes and SHA-256 digests for the pre-receipt
// updater. Never infer ownership of a legacy backup from its name alone.
const LEGACY: &[(&str, u64, &str)] = &[
    (
        "0.8.3",
        193233408,
        "a07d6acdfebd430d043440760760e219ca786ecd4732c2336ff9eaa028f63b97",
    ),
    (
        "0.8.2",
        193330176,
        "8838e4b8204a34afd8b68cbfa7187da79e3e01d9a4c758d3bd0c32c44fb2977d",
    ),
    (
        "0.8.1",
        193126400,
        "59ebbaa36ac4d677bc7062ff9f371f627ab60b916dcabdd1d14f003156a51c6f",
    ),
    (
        "0.8.0",
        192966144,
        "5b3195abc8b311f3c454131613b855b0a81af6217da34b68971e4f4f5a3c65e2",
    ),
    (
        "0.7.1",
        192411648,
        "4d3a26325dc9b8743b27e60ec1a68ab9d70bb0adc5053181ab67d5903c16cd8f",
    ),
    (
        "0.6.0",
        188292608,
        "6b71e3d705acb7221a164037f6e56e84108104171ae1bd1ffc1145ef1ebe0432",
    ),
];

fn legacy(path: &Path, size: u64, hash: &str) -> Result<()> {
    let file = exclusive(path)?;
    ensure!(file.metadata()?.len() == size && digest(&file)? == hash);
    disposition(&file, true)?;
    Ok(())
}

fn backups(exe: &Path, updates: &Path) -> Result<()> {
    let Some(parent) = exe.parent() else {
        return Ok(());
    };
    check_ancestors(parent)?;
    let _install = directory(parent, false)?;
    for &(version, size, hash) in LEGACY {
        let path = exe.with_extension(format!("previous-{version}.exe"));
        let _ = legacy(&path, size, hash);
    }
    check_ancestors(updates)?;
    let _updates = directory(updates, false)?;
    let prefix = format!("{}-", scope(exe));
    for entry in fs::read_dir(updates)?.flatten() {
        let name = entry.file_name();
        if let Some(version) = name
            .to_str()
            .and_then(|name| name.strip_prefix(&prefix))
            .and_then(|name| name.strip_suffix(".json"))
        {
            let _ = consume(exe, &entry.path(), version);
        }
    }
    Ok(())
}

// Reconstruct the content-addressed manifest in build.rs, including order,
// separators and filenames. Open the complete set before removing anything.
fn prune(dir: &Path, id: &str) -> Result<()> {
    let folder = directory(dir, true)?;
    let names: Vec<_> = runtime::component_names().collect();
    let entries = fs::read_dir(dir)?
        .take(names.len() + 1)
        .collect::<io::Result<Vec<_>>>()?;
    ensure!(entries.len() == names.len());
    let mut files = Vec::with_capacity(names.len());
    let mut manifest = String::new();
    for name in names {
        ensure!(entries.iter().any(|e| e.file_name() == name));
        let file = exclusive(&dir.join(name))?;
        let hash = digest(&file)?;
        manifest.push_str(&format!(
            r#"("{name}", "{hash}", include_bytes!("{name}.gz")),"#
        ));
        files.push(file);
    }
    ensure!(format!("{:x}", Sha256::digest(&manifest)).starts_with(id));
    for (i, file) in files.iter().enumerate() {
        if let Err(error) = disposition(file, true) {
            for marked in &files[..i] {
                let _ = disposition(marked, false);
            }
            return Err(error.into());
        }
    }
    drop(files);
    disposition(&folder, true)?;
    Ok(())
}

fn runtimes(root: &Path, current: &str) -> Result<()> {
    check_ancestors(root)?;
    let _root = directory(root, false)?;
    let active = directory(&root.join(current), false)?;
    let started = active.metadata()?.created()?;
    for entry in fs::read_dir(root)?.flatten() {
        let name = entry.file_name();
        if let Some(id) = name.to_str()
            && id.len() == 24
            && id.bytes().all(|b| b.is_ascii_hexdigit())
            && !id.eq_ignore_ascii_case(current)
            && entry
                .metadata()
                .and_then(|m| m.created())
                .is_ok_and(|time| time <= started)
        {
            let _ = prune(&entry.path(), id);
        }
    }
    Ok(())
}

fn collect() -> Result<()> {
    let app = runtime::root()?;
    let _app = directory(&app, false)?;
    let _ = backups(&std::env::current_exe()?, &app.join("updates"));
    let _ = runtimes(&app.join("runtime"), runtime::cache_id());
    Ok(())
}

pub(super) async fn after_startup() {
    // The old frontend or its session worker may still be exiting at first.
    for seconds in [3, 20] {
        tokio::time::sleep(Duration::from_secs(seconds)).await;
        let _ = tokio::task::spawn_blocking(collect).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn download_lifetime_follows_last_handle_not_a_filename_pattern() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let custom = dir.path().join(".codex-rs-123456");
        fs::write(&custom, "notes")?;
        let staged = super::super::stage(&dir.path().join("renamed.exe"))?;
        let path = staged.temp.to_path_buf();
        let writer = staged.file.try_clone()?;
        assert!(exclusive(&path).is_err());
        drop(staged);
        assert_eq!(writer.metadata()?.len(), 0);
        drop(writer);
        assert!(!path.try_exists()?);
        assert_eq!(fs::read(custom)?, b"notes");
        Ok(())
    }

    #[test]
    fn receipts_only_consume_the_bound_install_and_original_file_after_restart() -> Result<()> {
        let root = tempfile::tempdir()?;
        let updates = root.path().join("updates");
        fs::create_dir(&updates)?;
        let exe = root.path().join("我的应用.exe");
        let backup = exe.with_extension("previous-0.0.1.exe");
        let custom = exe.with_extension("previous-0.8.3.exe");
        fs::write(&exe, b"MZnew")?;
        fs::write(&backup, b"MZold")?;
        fs::write(&custom, b"unrelated")?;
        let old = File::open(&backup)?;
        let mut receipt = Receipt {
            from: "0.0.1".into(),
            to: VERSION.into(),
            installed: digest(&File::open(&exe)?)?,
            previous: digest(&old)?,
            identity: identity(&old)?,
        };
        let marker = updates.join(format!("{}-0.0.1.json", scope(&exe)));
        fs::write(&marker, serde_json::to_vec(&receipt)?)?;
        backups(&exe, &updates)?;
        assert!(backup.exists() && marker.exists(), "still in use");
        drop(old);
        fs::write(&exe, b"MZbad")?;
        backups(&exe, &updates)?;
        assert!(
            backup.exists() && marker.exists(),
            "new binary was replaced"
        );
        fs::write(&exe, b"MZnew")?;
        receipt.to = "99.0.0".into();
        fs::write(&marker, serde_json::to_vec(&receipt)?)?;
        backups(&exe, &updates)?;
        assert!(
            backup.exists() && marker.exists(),
            "rollback still required"
        );
        receipt.to = VERSION.into();
        fs::write(&marker, serde_json::to_vec(&receipt)?)?;
        let moved = root.path().join("renamed-original");
        fs::rename(&backup, &moved)?;
        fs::copy(&moved, &backup)?;
        backups(&exe, &updates)?;
        assert!(
            backup.exists() && marker.exists(),
            "different file with same contents"
        );
        fs::remove_file(&backup)?;
        fs::rename(moved, &backup)?;
        backups(&exe, &updates)?;
        assert!(!backup.exists() && !marker.exists());
        assert_eq!(fs::read(custom)?, b"unrelated");
        assert_eq!(fs::read(exe)?, b"MZnew");
        Ok(())
    }

    #[test]
    fn legacy_requires_exact_hash_and_rejects_links() -> Result<()> {
        let root = tempfile::tempdir()?;
        let alias_parent = root.path().join("linked-folder");
        let real_parent = root.path().join("real-folder");
        fs::create_dir_all(real_parent.join("cache"))?;
        if std::os::windows::fs::symlink_dir(&real_parent, &alias_parent).is_ok() {
            assert!(check_ancestors(&alias_parent.join("cache")).is_err());
        }
        let path = root.path().join("old.exe");
        fs::write(&path, b"MZold")?;
        let hash = digest(&File::open(&path)?)?;
        assert!(legacy(&path, 5, "wrong").is_err());
        assert!(legacy(&path, 7, &hash).is_err());
        let alias = root.path().join("linked.exe");
        fs::hard_link(&path, &alias)?;
        assert!(legacy(&alias, 5, &hash).is_err());
        fs::remove_file(&alias)?;
        if std::os::windows::fs::symlink_file(&path, &alias).is_ok() {
            assert!(legacy(&alias, 5, &hash).is_err());
            assert!(alias.is_symlink());
        }
        assert_eq!(fs::read(&path)?, b"MZold");
        legacy(&path, 5, &hash)?;
        assert!(!path.exists());
        Ok(())
    }

    fn runtime_tree(root: &Path, data: &[u8]) -> Result<PathBuf> {
        let digest = format!("{:x}", Sha256::digest(data));
        let mut manifest = String::new();
        for name in runtime::component_names() {
            manifest.push_str(&format!(
                r#"("{name}", "{digest}", include_bytes!("{name}.gz")),"#
            ));
        }
        let id = format!("{:x}", Sha256::digest(&manifest));
        let root = root.join(&id[..24]);
        fs::create_dir(&root)?;
        for name in runtime::component_names() {
            fs::write(root.join(name), data)?;
        }
        Ok(root)
    }

    #[test]
    fn cache_collection_requires_the_complete_unlocked_manifest_and_excludes_current() -> Result<()>
    {
        let root = tempfile::tempdir()?;
        let old = runtime_tree(root.path(), b"old")?;
        let modified = runtime_tree(root.path(), b"modified")?;
        let extras = runtime_tree(root.path(), b"extra")?;
        let pinned = runtime_tree(root.path(), b"pinned")?;
        let running = runtime_tree(root.path(), b"running")?;
        let current = runtime_tree(root.path(), b"live")?;
        let current = current.file_name().unwrap().to_str().unwrap();
        let user = extras.join("notes");
        fs::write(&user, b"my data")?;
        fs::write(modified.join("rg.exe"), b"patched")?;
        let guard = directory(&pinned, false)?;
        let handle = File::open(running.join("rg.exe"))?;
        runtimes(root.path(), current)?;
        assert!(!old.exists());
        for path in [
            &pinned,
            &running,
            &extras,
            &modified,
            &root.path().join(current),
        ] {
            assert!(path.join("codex-rs-engine.exe").is_file(), "{path:?}");
        }
        drop((guard, handle));
        runtimes(root.path(), current)?;
        assert!(!pinned.exists() && !running.exists());
        assert_eq!(fs::read(user)?, b"my data");
        assert_eq!(fs::read(modified.join("rg.exe"))?, b"patched");
        assert_eq!(fs::read(root.path().join(current).join("rg.exe"))?, b"live");
        Ok(())
    }
}
