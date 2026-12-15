//! Capture the conversation's working directory before scheduling any IO.
//! The worker only creates our two leaf directories. Never follow a repository
//! junction or fall back to the app's current directory or private home.
use super::{Path, PathBuf};
use anyhow::{Context as _, Result, ensure};
use std::{fs, io::Write as _, os::windows::fs::MetadataExt as _, path::Component};

pub(crate) fn folder(cwd: &str) -> Result<PathBuf> {
    let cwd = cwd.strip_prefix(r"\\?\").unwrap_or(cwd);
    let path = Path::new(cwd);
    ensure!(
        path.is_absolute()
            && (super::local_path(cwd)
                || matches!(cwd.as_bytes(),[a,b':',b'\\'|b'/'] if a.is_ascii_alphabetic()))
            && !path.components().any(|c| c == Component::ParentDir),
        "Select a local workspace for attachments"
    );
    Ok(path.join(".codex.rs").join("media"))
}

fn regular(path: &Path, dir: bool) -> Result<fs::Metadata> {
    let meta = fs::symlink_metadata(path)?;
    ensure!(
        meta.file_attributes() & 0x400 == 0 && (if dir { meta.is_dir() } else { meta.is_file() }),
        "Expected a regular workspace path: {}",
        path.display()
    );
    Ok(meta)
}

fn base(dir: &Path) -> Result<&Path> {
    let parent = dir.parent().context("Missing workspace")?;
    ensure!(
        (dir.ends_with(".codex.rs/media") || dir.ends_with(".codex.rs/drafts"))
            && dir.is_absolute(),
        "Invalid attachment location"
    );
    Ok(parent)
}

// Resolve a saved draft only on an explicit shelf operation. Looking at an
// empty project must not create a directory or a lock file in it.
pub(crate) fn drafts(cwd: &str, create: bool) -> Result<Option<PathBuf>> {
    let dir = folder(cwd)?.with_file_name("drafts");
    let path = dir.join("drafts.dpapi");
    if create {
        prepare(&dir)?;
    } else {
        for component in [base(&dir)?, &dir] {
            match fs::symlink_metadata(component) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                result => {
                    let meta = result?;
                    ensure!(meta.is_dir() && meta.file_attributes() & 0x400 == 0);
                }
            }
        }
    }
    for entry in [path.clone(), path.with_extension("lock")] {
        match fs::symlink_metadata(&entry) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if !create && entry == path {
                    return Ok(None);
                }
            }
            result => {
                let meta = result?;
                ensure!(
                    meta.is_file()
                        && meta.file_attributes() & 0x400 == 0
                        && meta.len() <= 5 * 1024 * 1024
                );
            }
        }
    }
    Ok(Some(path))
}

pub(crate) fn prepare(dir: &Path) -> Result<()> {
    for part in [base(dir)?, dir] {
        match fs::create_dir(part) {
            Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => return Err(e.into()),
            _ => {}
        }
        regular(part, true)?;
    }
    // Publish a complete ignore rule before publishing the first attachment.
    // Concurrent writes converge without editing the user's project ignore file.
    let ignore = dir.join(".gitignore");
    if !ignore.try_exists()? {
        let mut rule = tempfile::NamedTempFile::new_in(dir)?;
        rule.write_all(b"*\n")?;
        if let Err(e) = rule.persist_noclobber(&ignore)
            && e.error.kind() != std::io::ErrorKind::AlreadyExists
        {
            return Err(e.into());
        }
    }
    ensure!(
        regular(&ignore, false)?.len() <= 16 && fs::read_to_string(&ignore)?.trim() == "*",
        "Cannot store project data without the workspace ignore rule"
    );
    Ok(())
}

pub(crate) fn existing(path: &Path) -> bool {
    let Some(parent) = path.parent() else {
        return false;
    };
    base(parent).is_ok_and(|p| regular(p, true).is_ok())
        && regular(parent, true).is_ok()
        && regular(path, false).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn separate_workspaces_do_not_mutate_project_rules_or_follow_redirects() {
        let root = tempfile::tempdir().unwrap();
        let first = folder(root.path().to_str().unwrap()).unwrap();
        assert!(!first.exists());
        prepare(&first).unwrap();
        prepare(&first).unwrap();
        assert_eq!(fs::read(first.join(".gitignore")).unwrap(), b"*\n");
        assert!(!root.path().join(".gitignore").exists());
        let note = first.join("Voice.wav");
        fs::write(&note, b"pcm").unwrap();
        assert!(existing(&note));
        assert!(!existing(&root.path().join("Voice.wav")));
        let other = root.path().join("second");
        let second = folder(other.to_str().unwrap()).unwrap();
        assert!(prepare(&second).is_err());
        fs::create_dir(&other).unwrap();
        if std::os::windows::fs::symlink_dir(root.path().join(".codex.rs"), other.join(".codex.rs"))
            .is_ok()
        {
            assert!(prepare(&second).is_err());
        }
        fs::write(first.join(".gitignore"), b"custom").unwrap();
        assert!(prepare(&first).is_err());
        assert_eq!(fs::read(first.join(".gitignore")).unwrap(), b"custom");
        for invalid in ["", r"\\server\project", r"Z:\dir\..\other", "relative"] {
            assert!(folder(invalid).is_err());
        }
    }
}
