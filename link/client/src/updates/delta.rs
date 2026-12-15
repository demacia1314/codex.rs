//! Reuse the unchanged compressed Core entry of the APK. No extraction,
//! recompression, secondary installation, or executable patch instructions.
use super::*;
use std::io::{Read, Seek, SeekFrom};

pub(super) const NAME: &str = "codex-rs-android-arm64.delta";
const LIMIT: usize = 24 * 1024 * 1024;
const HEADER: usize = 8 + 4 + 4 + 32;

// The signed index pins both the patch and the complete APK.
// Bound the scan and verify a fixed 32-byte prefix before copying the old data.
fn locate(file: &mut fs::File, key: &[u8]) -> Option<u64> {
    let mut buf = vec![0; 65536 + 31];
    let mut n = 0;
    let mut position = 0u64;
    while position < MAX {
        let bytes = file.read(&mut buf[n..]).ok()?;
        if bytes == 0 {
            return None;
        }
        n += bytes;
        if let Some(pos) = buf[..n].windows(32).position(|w| w == key) {
            return Some(position + pos as u64);
        }
        if n >= 32 {
            position += (n - 31) as u64;
            buf.copy_within(n - 31..n, 0);
            n = 31;
        }
    }
    None
}
fn rebuild(
    old: &Path,
    part: &Path,
    delta: &[u8],
    expected: &str,
    cancel: &AtomicBool,
) -> Option<()> {
    if delta.len() < HEADER || delta.len() > LIMIT || &delta[..8] != b"POCKET01" {
        return None;
    }
    let n = u32::from_le_bytes(delta[8..12].try_into().ok()?) as usize;
    let length = u32::from_le_bytes(delta[12..16].try_into().ok()?) as usize;
    let body = &delta[HEADER..];
    if n > body.len() || length < 32 || body.len().checked_add(length)? > MAX as usize {
        return None;
    }
    let mut base = fs::File::open(old).ok()?;
    let start = locate(&mut base, &delta[16..HEADER])?;
    base.seek(SeekFrom::Start(start)).ok()?;
    let mut output = fs::File::create_new(part).ok()?;
    let mut hash = Sha256::new();
    let mut append = |bytes: &[u8]| {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        output.write_all(bytes).ok()?;
        hash.update(bytes);
        Some(())
    };
    append(&body[..n])?;
    let mut remaining = length;
    let mut chunk = vec![0; 128 * 1024];
    while remaining > 0 {
        let len = chunk.len().min(remaining);
        base.read_exact(&mut chunk[..len]).ok()?;
        append(&chunk[..len])?;
        remaining -= len;
    }
    append(&body[n..])?;
    if format!("{:x}", hash.finalize()) != expected {
        return None;
    }
    output.sync_all().ok()
}

pub(super) async fn fetch(
    client: &Client,
    release: &Release,
    apk: &Path,
    dir: &Path,
    cancel: &AtomicBool,
    report: &impl Fn(Stage),
) -> Option<()> {
    let patch = release.asset(NAME)?;
    let apk_full = release.asset(APK)?;
    let len = usize::try_from(patch.size).ok()?;
    if !(HEADER..=LIMIT).contains(&len) || patch.size >= apk_full.size {
        return None;
    }
    let urls = release.source.urls(&release.version, NAME);
    let mut res = release::get(client, urls, patch.size).await?;
    let mut bytes = Vec::with_capacity(len);
    let mut last = 0;
    while let Some(chunk) = res.chunk().await.ok()? {
        if bytes.len() + chunk.len() > len {
            return None;
        }
        bytes.extend_from_slice(&chunk);
        let percent = (90 * bytes.len() / len) as u8;
        if percent != last {
            report(Stage::Downloading(percent));
            last = percent;
        }
    }
    if bytes.len() != len || format!("{:x}", Sha256::digest(&bytes)) != patch.digest {
        return None;
    }
    let out = dir.join(PART);
    let length = u32::from_le_bytes(bytes[12..16].try_into().ok()?) as u64;
    if (len - HEADER) as u64 + length != apk_full.size {
        return None;
    }
    rebuild(apk, &out, &bytes, &apk_full.digest, cancel)?;
    fs::rename(out, dir.join(READY)).ok()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reuses_exact_payload_and_rejects_wrong_base_or_corruption() {
        let tmp = std::env::temp_dir().join(format!("pocket-delta-{}", std::process::id()));
        fs::create_dir_all(&tmp).unwrap();
        let old = tmp.join("source.apk");
        let part = tmp.join(PART);
        let payload = (0..180_000).map(|i| (i % 251) as u8).collect::<Vec<_>>();
        let mut src = vec![255; 65522];
        src.extend_from_slice(&payload);
        fs::write(&old, &src).unwrap();
        let expected = [&b"begin"[..], &payload, b"end"].concat();
        let digest = format!("{:x}", Sha256::digest(&expected));
        let patch = [
            &b"POCKET01"[..],
            &5u32.to_le_bytes(),
            &(payload.len() as u32).to_le_bytes(),
            &payload[..32],
            b"beginend",
        ]
        .concat();
        let cancel = AtomicBool::new(false);
        let _ = fs::remove_file(&part);
        rebuild(&old, &part, &patch, &digest, &cancel).unwrap();
        assert_eq!(fs::read(&part).unwrap(), expected);
        fs::remove_file(&part).unwrap();
        src[66666] ^= 1;
        fs::write(&old, &src).unwrap();
        assert!(rebuild(&old, &part, &patch, &digest, &cancel).is_none());
        assert!(rebuild(&old, &part, &patch[..40], &digest, &cancel).is_none());
        fs::remove_file(part).unwrap();
        fs::remove_file(old).unwrap();
        fs::remove_dir(tmp).unwrap();
    }
}
