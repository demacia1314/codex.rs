//! A release contains one compressed recipe for all clients with the same
//! runtime. Only literal bytes and indexes into this binary are accepted.
use super::*;
use crate::runtime;
use codex_update::recipe::{self, MAX_DELTA};

#[derive(Debug, Clone)]
pub(super) struct Delta {
    name: String,
    pub size: u64,
    digest: String,
}

fn prefix() -> String {
    format!("codex-rs-windows-x64-{}-", runtime::cache_id())
}

fn size(name: &str) -> Option<u64> {
    let value = name.strip_prefix(&prefix())?.strip_suffix(".delta")?;
    let n = value.parse::<u64>().ok()?;
    ((1..=MAX_DELTA).contains(&n) && n.to_string() == value).then_some(n)
}

pub(super) fn assets(manifest: &str) -> impl Iterator<Item = Asset> + '_ {
    manifest.lines().filter_map(|line| {
        let (digest, name) = line.split_once("  ")?;
        Some(Asset {
            name: name.into(),
            size: size(name)?,
            digest: Some(format!("sha256:{digest}")),
        })
    })
}

pub(super) fn select(assets: &[Asset], full: u64) -> Option<Delta> {
    let mut matches = assets.iter().filter(|a| size(&a.name).is_some());
    let a = matches.next()?;
    if matches.next().is_some() || size(&a.name) != Some(a.size) || a.size >= full {
        return None;
    }
    let hash = a.digest.as_ref()?.strip_prefix("sha256:")?;
    (hash.len() == 64 && hash.bytes().all(|c| c.is_ascii_hexdigit())).then(|| Delta {
        name: a.name.clone(),
        size: a.size,
        digest: hash.to_ascii_lowercase(),
    })
}

fn rebuild(bytes: &[u8], package: &Package, path: &Path) -> Result<Staged> {
    let mut staged = stage(path)?;
    recipe::render(bytes, package.size, &mut staged.file, |index| {
        let data = runtime::compressed_components()
            .nth(index)
            .context("missing component")?;
        Ok((data.len() as u64, data))
    })?;
    staged.file.sync_all()?;
    verify(package, &mut staged.file)?;
    Ok(staged)
}

pub(super) async fn download(
    package: &Package,
    patch: &Delta,
    send: &mpsc::Sender<State>,
    ctx: &egui::Context,
) -> Result<Staged> {
    let url = format!(
        "{REPO}/releases/download/v{}/{}",
        package.version, patch.name
    );
    let mut reply = client()?.get(url).send().await?.error_for_status()?;
    ensure!(reply.status() == StatusCode::OK);
    let mut bytes = Vec::with_capacity(patch.size as usize);
    let mut tick = Instant::now();
    while let Some(chunk) = reply.chunk().await? {
        ensure!(bytes.len() + chunk.len() <= patch.size as usize);
        bytes.extend_from_slice(&chunk);
        if tick.elapsed() >= Duration::from_millis(80) || bytes.len() == patch.size as usize {
            tick = Instant::now();
            send.send(State::Downloading(bytes.len() as u64, patch.size))?;
            ctx.request_repaint();
        }
    }
    ensure!(bytes.len() == patch.size as usize);
    send.send(State::Verifying)?;
    ctx.request_repaint();
    let pkg = package.clone();
    let hash = patch.digest.clone();
    tokio::task::spawn_blocking(move || {
        ensure!(format!("{:x}", Sha256::digest(&bytes)) == hash);
        rebuild(&bytes, &pkg, &std::env::current_exe()?)
    })
    .await?
}

#[cfg(test)]
mod tests {
    use super::*;
    use codex_update::recipe::LITERAL;
    use std::io::Write;

    fn encode(binary: &[u8]) -> Result<Vec<u8>> {
        let mut out = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        out.write_all(b"CRD1")?;
        let literal = |out: &mut flate2::write::GzEncoder<Vec<u8>>, chunk: &[u8]| -> Result<()> {
            if !chunk.is_empty() {
                out.write_all(&[LITERAL])?;
                out.write_all(&u32::try_from(chunk.len())?.to_le_bytes())?;
                out.write_all(chunk)?;
            }
            Ok(())
        };
        let components: Vec<_> = runtime::compressed_components().collect();
        let (mut cursor, mut start) = (0, 0);
        while let Some(i) = binary[cursor..].iter().position(|&b| b == 0x1f) {
            cursor += i;
            if let Some((index, data)) = components
                .iter()
                .enumerate()
                .find(|(_, data)| binary[cursor..].starts_with(data))
            {
                literal(&mut out, &binary[start..cursor])?;
                out.write_all(&[index as u8])?;
                cursor += data.len();
                start = cursor;
            } else {
                cursor += 1;
            }
        }
        literal(&mut out, &binary[start..])?;
        Ok(out.finish()?)
    }

    fn package(data: &[u8]) -> Package {
        Package {
            version: Version::parse(VERSION).unwrap(),
            size: data.len() as u64,
            digest: format!("{:x}", Sha256::digest(data)),
            patch: None,
        }
    }

    #[test]
    fn round_trip_embedded_bytes_rejects_corruption_and_leaves_no_file() -> Result<()> {
        let data = [
            b"MZtest".as_slice(),
            runtime::compressed_components().last().unwrap(),
            b"tail",
        ]
        .concat();
        let pkg = package(&data);
        let root = tempfile::tempdir()?;
        let path = root.path().join(FILE);
        let bytes = encode(&data)?;
        let mut staged = rebuild(&bytes, &pkg, &path)?;
        verify(&pkg, &mut staged.file)?;
        drop(staged);
        assert!(rebuild(&bytes[..bytes.len() - 4], &pkg, &path).is_err());
        assert!(rebuild(&bytes, &package(b"MZbad"), &path).is_err());
        assert_eq!(fs::read_dir(root.path())?.count(), 0);
        Ok(())
    }

    #[test]
    fn selects_only_a_single_smaller_matching_recipe() {
        let line = format!("{}  {}577.delta", "f".repeat(64), prefix());
        let entries = |s: &str| assets(s).collect::<Vec<_>>();
        assert_eq!(select(&entries(&line), 999).unwrap().size, 577);
        assert!(select(&entries(&line), 500).is_none());
        assert!(select(&entries(&format!("{line}\n{line}")), 999).is_none());
        assert!(select(&entries(&line.replace("577", "../577")), 999).is_none());
        assert!(select(&entries(&line.replace(runtime::cache_id(), "other")), 999).is_none());
    }

    /// Run on the final, path-scrubbed or signed EXE before hashing release files.
    #[test]
    #[ignore = "release packaging"]
    fn build_release_delta() -> Result<()> {
        let path = PathBuf::from(std::env::var_os("CODEX_RS_RELEASE_EXE").context("release path")?);
        let data = fs::read(&path)?;
        let patch = encode(&data)?;
        ensure!(patch.len() as u64 <= MAX_DELTA && patch.len() < data.len());
        drop(rebuild(&patch, &package(&data), &path)?);
        let name = format!("{}{}.delta", prefix(), patch.len());
        fs::write(path.with_file_name(&name), &patch)?;
        println!("{} -> {} ({name})", data.len(), patch.len());
        Ok(())
    }
}
