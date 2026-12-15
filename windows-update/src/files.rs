use crate::MAX_SIZE;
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

pub fn new_download(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .access_mode(GENERIC_READ | GENERIC_WRITE | DELETE)
        .share_mode(FILE_SHARE_DELETE)
        .open(path)
}

pub fn disposition(file: &File, delete: bool) -> io::Result<()> {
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
pub fn move_new(from: &Path, to: &Path) -> io::Result<()> {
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

pub fn identity(file: &File) -> Result<[u32; 5]> {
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
pub fn check_ancestors(path: &Path) -> Result<()> {
    ensure!(path.is_absolute());
    for parent in path.ancestors().filter(|p| p.has_root()) {
        ensure!(
            fs::symlink_metadata(parent)?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
        );
    }
    Ok(())
}

// Keep directory handles open without DELETE sharing while accessing children.
pub fn directory(path: &Path, delete: bool) -> Result<File> {
    let file = OpenOptions::new()
        .access_mode(GENERIC_READ | if delete { DELETE } else { 0 })
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    identity(&file)?;
    ensure!(file.metadata()?.is_dir());
    Ok(file)
}

pub fn exclusive(path: &Path) -> Result<File> {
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

pub fn digest(mut file: &File) -> Result<String> {
    use io::Seek;
    file.rewind()?;
    let mut hash = Sha256::new();
    io::copy(&mut file, &mut hash)?;
    Ok(format!("{:x}", hash.finalize()))
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    pub from: String,
    pub to: String,
    pub installed: String,
    pub previous: String,
    pub identity: [u32; 5],
}

pub fn scope(exe: &Path) -> String {
    format!("{:x}", Sha256::digest(exe.as_os_str().as_encoded_bytes()))
}

pub fn record(
    app: &Path,
    exe: &Path,
    original: &File,
    from: &str,
    to: &Version,
    installed: &str,
) -> Result<()> {
    ensure!(Version::parse(from)?.to_string() == from && Version::parse(from)? < *to);
    let receipt = Receipt {
        from: from.into(),
        to: to.to_string(),
        installed: installed.into(),
        identity: identity(original)?,
        previous: digest(original)?,
    };
    check_ancestors(app)?;
    let _app = directory(app, false)?;
    let updates = app.join("updates");
    fs::create_dir_all(&updates)?;
    let _updates = directory(&updates, false)?;
    let temp = tempfile::NamedTempFile::new_in(&updates)?;
    serde_json::to_writer(temp.as_file(), &receipt)?;
    temp.as_file().sync_all()?;
    temp.persist_noclobber(updates.join(format!("{}-{from}.json", scope(exe))))?;
    Ok(())
}

// Both operands are already held exclusively. Never replace a destination
// that changed after validation, including during rollback.
pub fn rename_new(file: &File, target: &Path) -> Result<()> {
    use std::mem::{offset_of, size_of};
    use windows_sys::Win32::Storage::FileSystem::{FILE_RENAME_INFO, FileRenameInfo};
    ensure!(target.is_absolute());
    let name: Vec<_> = target.as_os_str().encode_wide().collect();
    ensure!(!name.contains(&0) && name.len() < 32767);
    let bytes = size_of_val(name.as_slice());
    let start = offset_of!(FILE_RENAME_INFO, FileName);
    let mut storage =
        vec![0u64; (size_of::<FILE_RENAME_INFO>() + bytes).div_ceil(size_of::<u64>())];
    let raw = storage.as_mut_ptr().cast::<u8>();
    // SAFETY: u64 gives the required alignment on x64 and the zero-filled
    // trailing allocation has room for the entire name and terminator.
    // RootDirectory stays null. ReplaceIfExists is deliberately false.
    unsafe {
        (*raw.cast::<FILE_RENAME_INFO>()).FileNameLength = bytes as u32;
        std::ptr::copy_nonoverlapping(name.as_ptr().cast::<u8>(), raw.add(start), bytes);
        check(SetFileInformationByHandle(
            file.as_raw_handle(),
            FileRenameInfo,
            raw.cast(),
            size_of_val(storage.as_slice()) as u32,
        ))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn locked_rename_does_not_clobber_a_new_namesake() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let old = tmp.path().join("before 原版.exe");
        let next = tmp.path().join("after 新版.exe");
        fs::write(&old, b"old")?;
        fs::write(&next, b"unexpected")?;
        let file = exclusive(&old)?;
        let before = identity(&file)?;
        assert!(rename_new(&file, &next).is_err());
        assert_eq!(fs::read(&next)?, b"unexpected");
        fs::remove_file(&next)?;
        rename_new(&file, &next)?;
        assert!(!old.exists() && next.is_file());
        // NTFS can tunnel the previously deleted name's creation time.
        // The file index and volume must stay constant. Receipts capture
        // all five fields *after* the rename, including creation time.
        assert_eq!(before[..3], identity(&file)?[..3]);
        assert_eq!(digest(&file)?, format!("{:x}", Sha256::digest(b"old")));
        rename_new(&file, &old)?;
        drop(file);
        assert_eq!(fs::read(&old)?, b"old");
        Ok(())
    }
}
