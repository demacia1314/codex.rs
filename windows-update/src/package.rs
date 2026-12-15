use anyhow::{Context, Result, ensure};
use codex_update::{MAX_SIZE, files, recipe};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Image {
    pub version: String,
    pub size: u64,
    sha256: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Base {
    pub image: Image,
    offsets: Vec<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Package {
    pub target: Image,
    lengths: Vec<u64>,
    delta: String,
    bases: Vec<Base>,
}

impl Package {
    pub fn load(index: &[u8], delta: &[u8]) -> Result<Self> {
        let package: Self = serde_json::from_slice(index)?;
        let target = Version::parse(&package.target.version)?;
        ensure!(package.target.size <= MAX_SIZE && (delta.len() as u64) < package.target.size);
        ensure!(package.delta == format!("{:x}", Sha256::digest(delta)));
        ensure!(!package.bases.is_empty() && (1..=64).contains(&package.lengths.len()));
        for base in &package.bases {
            let old = Version::parse(&base.image.version)?;
            ensure!(old < target && old.to_string() == base.image.version);
            ensure!(base.image.size <= MAX_SIZE && base.offsets.len() == package.lengths.len());
            for (&start, &len) in base.offsets.iter().zip(&package.lengths) {
                ensure!(len > 0 && start.checked_add(len).is_some_and(|n| n <= base.image.size));
            }
        }
        Ok(package)
    }

    pub fn identify(&self, file: &File) -> Result<&Base> {
        files::identity(file)?;
        let size = file.metadata()?.len();
        ensure!(
            file.metadata()?.is_file() && self.bases.iter().any(|b| b.image.size == size),
            "Unknown source"
        );
        let sha = files::digest(file)?;
        self.bases
            .iter()
            .find(|b| b.image.size == size && b.image.sha256 == sha)
            .context("Unknown source")
    }

    fn render(
        &self,
        delta: &[u8],
        base: &Base,
        source: &File,
        dest: &mut impl Write,
    ) -> Result<()> {
        recipe::render(delta, self.target.size, dest, |id| {
            let count = *self.lengths.get(id).context("Unknown component")?;
            let mut part = source;
            part.seek(SeekFrom::Start(base.offsets[id]))?;
            Ok((count, part))
        })
    }

    pub fn check(&self, delta: &[u8], source: &File) -> Result<()> {
        let mut digest = Sha256::new();
        self.render(delta, self.identify(source)?, source, &mut digest)?;
        ensure!(format!("{:x}", digest.finalize()) == self.target.sha256);
        Ok(())
    }

    // No command-line installation. The GUI obtains a specific path, verifies
    // the exact base and gets confirmation while holding that file exclusively.
    pub fn install(
        &self,
        delta: &[u8],
        exe: &Path,
        app: &Path,
        confirm: impl FnOnce(&str) -> bool,
    ) -> Result<Outcome> {
        ensure!(
            exe.extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("exe"))
        );
        let parent = exe.parent().context("Missing parent")?;
        files::check_ancestors(parent)?;
        let _dir = files::directory(parent, false)?;
        let original = files::exclusive(exe)?;
        let base = self.identify(&original)?;
        let version = &base.image.version;
        let backup = exe.with_extension(format!("previous-{version}.exe"));
        ensure!(!backup.try_exists()?, "Existing backup");
        if !confirm(version) {
            return Ok(Outcome::Cancelled);
        }
        let mut stage = tempfile::Builder::new()
            .prefix(".codex-rs-")
            .make_in(parent, files::new_download)?;
        files::disposition(stage.as_file(), true)?;
        stage.disable_cleanup(true);
        self.render(delta, base, &original, stage.as_file_mut())?;
        let file = stage.as_file_mut();
        file.sync_all()?;
        file.rewind()?;
        let mut magic = [0; 2];
        file.read_exact(&mut magic)?;
        ensure!(&magic == b"MZ" && file.metadata()?.len() == self.target.size);
        ensure!(files::digest(file)? == self.target.sha256);
        let to = Version::parse(&self.target.version)?;
        files::rename_new(&original, &backup)?;
        let swap = files::disposition(file, false)
            .map_err(anyhow::Error::from)
            .and_then(|_| files::rename_new(file, exe));
        if let Err(error) = swap {
            let _ = files::disposition(file, true);
            files::rename_new(&original, exe)
                .with_context(|| format!("Backup: {}", backup.display()))?;
            return Err(error);
        }
        // The new app only consumes this receipt after a successful startup.
        // If the private store is unavailable the backup remains untouched.
        let recorded = std::fs::create_dir_all(app)
            .map_err(anyhow::Error::from)
            .and_then(|_| files::record(app, exe, &original, version, &to, &self.target.sha256))
            .is_ok();
        Ok(Outcome::Installed { recorded })
    }
}

#[derive(PartialEq, Eq, Debug)]
pub enum Outcome {
    Cancelled,
    Installed { recorded: bool },
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    fn sample() -> Result<[Vec<u8>; 4]> {
        let mut source = b"MZold".to_vec();
        let component = [4; 512];
        source.extend(component);
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        encoder.write_all(b"CRD1\xff\x04\0\0\0MZok\0")?;
        let patch = encoder.finish()?;
        let new = [&b"MZok"[..], &component].concat();
        let info = |image: &[u8], version: &str| {
            serde_json::json!({
                "size":image.len(),"sha256":format!("{:x}",Sha256::digest(image)),"version":version
            })
        };
        let index = serde_json::to_vec(&serde_json::json!({
            "target":info(&new,"0.9.1"),"lengths":[512],"delta":format!("{:x}",Sha256::digest(&patch)),
            "bases":[{"image":info(&source,"0.8.9"),"offsets":[5]}]
        }))?;
        Ok([source, patch, new, index])
    }

    #[test]
    fn confirmed_upgrade_verifies_base_target_and_cleanup_receipt() -> Result<()> {
        let [source, patch, target, index] = sample()?;
        let p = Package::load(&index, &patch)?;
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("Codex 修改.exe");
        let app = temp.path().join("app-data");
        let backup = path.with_extension("previous-0.8.9.exe");
        fs::write(&path, &source)?;
        assert_eq!(
            p.install(&patch, &path, &app, |_| false)?,
            Outcome::Cancelled
        );
        assert_eq!(fs::read(&path)?, source);
        assert!(!app.exists() && !backup.exists());
        p.check(&patch, &File::open(&path)?)?;
        assert_eq!(
            p.install(&patch, &path, &app, |v| v == "0.8.9")?,
            Outcome::Installed { recorded: true }
        );
        assert_eq!(fs::read(&path)?, target);
        assert_eq!(fs::read(&backup)?, source);
        let marker = app
            .join("updates")
            .join(format!("{}-0.8.9.json", files::scope(&path)));
        let receipt: files::Receipt = serde_json::from_slice(&fs::read(marker)?)?;
        assert_eq!(receipt.installed, files::digest(&File::open(&path)?)?);
        assert_eq!(receipt.previous, files::digest(&File::open(&backup)?)?);
        assert_eq!(receipt.identity, files::identity(&File::open(backup)?)?);
        Ok(())
    }

    #[test]
    fn refusal_never_leaves_a_partial_file_or_overwrites_existing_data() -> Result<()> {
        let [mut source, patch, _, index] = sample()?;
        let mut p = Package::load(&index, &patch)?;
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("app.exe");
        let app = temp.path().join("private");
        let backup = path.with_extension("previous-0.8.9.exe");
        fs::write(&path, &source)?;
        let locked = File::open(&path)?;
        let reject = |_: &str| panic!("Unverified inputs must not be offered");
        assert!(p.install(&patch, &path, &app, reject).is_err());
        drop(locked);
        fs::write(&backup, b"personal")?;
        assert!(p.install(&patch, &path, &app, reject).is_err());
        assert_eq!(fs::read(&backup)?, b"personal");
        fs::remove_file(&backup)?;
        let alias = temp.path().join("alias.exe");
        fs::hard_link(&path, &alias)?;
        assert!(p.install(&patch, &path, &app, reject).is_err());
        fs::remove_file(alias)?;
        assert!(
            p.install(&patch[..patch.len() - 1], &path, &app, |_| true)
                .is_err()
        );
        p.target.sha256 = "00".repeat(32);
        assert!(p.install(&patch, &path, &app, |_| true).is_err());
        assert_eq!(fs::read(&path)?, source);
        source[5] ^= 1;
        fs::write(&path, &source)?;
        assert!(p.install(&patch, &path, &app, reject).is_err());
        assert_eq!(fs::read(&path)?, source);
        assert_eq!(fs::read_dir(temp.path())?.count(), 1);
        Ok(())
    }

    #[test]
    #[ignore = "local signed-off packaging inputs only. Uses disposable copies."]
    fn real_upgrade_preserves_the_original_until_startup() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let old = std::env::var_os("CODEX_RS_UPGRADE_FROM").context("Source release")?;
        let new = std::env::var_os("CODEX_RS_UPGRADE_TO").context("Target release")?;
        let p = Package::load(crate::INDEX, crate::DELTA)?;
        let path = temp.path().join("codex-rs-windows-x64.exe");
        fs::copy(&old, &path)?;
        let app = temp.path().join("private");
        let source = p.identify(&File::open(&path)?)?;
        let backup = path.with_extension(format!("previous-{}.exe", source.image.version));
        assert_eq!(
            p.install(crate::DELTA, &path, &app, |_| true)?,
            Outcome::Installed { recorded: true }
        );
        assert_eq!(
            files::digest(&File::open(&path)?)?,
            files::digest(&File::open(new)?)?
        );
        assert_eq!(
            files::digest(&File::open(&backup)?)?,
            files::digest(&File::open(old)?)?
        );
        println!(
            "Verified {} to {} on disk",
            source.image.version, p.target.version
        );
        Ok(())
    }
}
