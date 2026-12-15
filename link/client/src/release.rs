//! Both native updaters pin the same publisher and the same two download
//! origins. A redirect, server response or checksum alone cannot add an origin
//! or change a release. Parsing and verifying this file never touches disk.
use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::{Client, Response, StatusCode, header};
use ring::signature;
use semver::Version;
use std::time::Duration;

pub const DOWNLOADS: &str = "https://ios.codex.rs.demacia1314.icu/downloads/";
const REPO: &str = "https://github.com/demacia1314/codex.rs";
const INDEX: &str = "codex-rs-stable.txt";
const KEY: &str = include_str!("publisher.pub");
const LIMIT: usize = 8192;

#[derive(Debug, Clone, Copy)]
pub enum Origin {
    Website,
    GitHub,
}

impl Origin {
    // Never substitute an arbitrary URL from the manifest.
    pub fn urls(self, v: &Version, name: &str) -> [String; 2] {
        let site = format!("{DOWNLOADS}v{v}/{name}");
        let github = format!("{REPO}/releases/download/v{v}/{name}");
        match self {
            Self::Website => [site, github],
            Self::GitHub => [github, site],
        }
    }
}

#[derive(Clone, Debug)]
pub struct Asset {
    pub name: String,
    pub size: u64,
    pub digest: String,
}

#[derive(Clone, Debug)]
pub struct Release {
    pub version: Version,
    pub source: Origin,
    pub assets: Vec<Asset>,
}

impl Release {
    pub fn asset(&self, name: &str) -> Option<&Asset> {
        self.assets.iter().find(|a| a.name == name)
    }
}

fn stable(text: &str) -> Option<Version> {
    let v = Version::parse(text).ok()?;
    (v.pre.is_empty() && v.build.is_empty() && text == v.to_string()).then_some(v)
}

fn tag(redirect: &str) -> Option<Version> {
    stable(redirect.strip_prefix(&format!("{REPO}/releases/tag/v"))?)
}

fn verify(data: &[u8], key: &[u8], source: Origin) -> Option<Release> {
    if data.len() > LIMIT || !data.ends_with(b"\n") {
        return None;
    }
    let (signature, body) = std::str::from_utf8(data).ok()?.split_once('\n')?;
    let sig = STANDARD.decode(signature).ok()?;
    signature::UnparsedPublicKey::new(&signature::ED25519, key)
        .verify(body.as_bytes(), &sig)
        .ok()?;
    let mut lines = body.lines();
    if lines.next()? != "codex.rs stable 1" {
        return None;
    }
    let version = stable(lines.next()?)?;
    let mut assets = Vec::<Asset>::new();
    for row in lines {
        let (hash, tail) = row.split_once(' ')?;
        let (size, name) = tail.split_once(' ')?;
        let bytes = size.parse::<u64>().ok()?;
        if bytes == 0
            || bytes.to_string() != size
            || hash.len() != 64
            || !hash.bytes().all(|c| c.is_ascii_hexdigit())
            || !name.starts_with("codex-rs-")
            || name.len() > 150
            || !name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
            || assets.len() >= 16
            || assets.iter().any(|a| a.name == name)
        {
            return None;
        }
        assets.push(Asset {
            name: name.into(),
            size: bytes,
            digest: hash.to_ascii_lowercase(),
        });
    }
    (!assets.is_empty()).then_some(Release {
        version,
        source,
        assets,
    })
}

async fn manifest(client: &Client, source: Origin) -> Option<Release> {
    let pinned = match source {
        Origin::Website => None,
        Origin::GitHub => {
            let r = client
                .head(format!("{REPO}/releases/latest"))
                .send()
                .await
                .ok()?;
            if !r.status().is_redirection() {
                return None;
            }
            Some(tag(r.headers().get(header::LOCATION)?.to_str().ok()?)?)
        }
    };
    let url = match &pinned {
        Some(v) => format!("{REPO}/releases/download/v{v}/{INDEX}"),
        None => format!("{DOWNLOADS}{INDEX}"),
    };
    let mut r = client
        .get(url)
        .header(header::CACHE_CONTROL, "no-cache")
        .send()
        .await
        .ok()?;
    if r.status() != StatusCode::OK || r.content_length().is_some_and(|n| n > LIMIT as u64) {
        return None;
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = r.chunk().await.ok()? {
        if bytes.len() + chunk.len() > LIMIT {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    let key = STANDARD.decode(KEY.trim()).ok()?;
    let release = verify(&bytes, &key, source)?;
    pinned
        .is_none_or(|v| v == release.version)
        .then_some(release)
}

pub async fn latest(client: &Client, current: &Version, file: &str) -> Option<Release> {
    for (origin, timeout) in [(Origin::Website, 6), (Origin::GitHub, 12)] {
        let check = tokio::time::timeout(Duration::from_secs(timeout), manifest(client, origin));
        if let Ok(Some(release)) = check.await
            && &release.version >= current
            && release.asset(file).is_some()
        {
            return Some(release);
        }
    }
    None
}

/// A download may use the second host only for the same signed filename,
/// version, length and digest. The caller verifies the bytes before use.
pub async fn get(client: &Client, urls: [String; 2], size: u64) -> Option<Response> {
    for url in urls {
        if let Ok(response) = client
            .get(url)
            .header(header::ACCEPT_ENCODING, "identity")
            .send()
            .await
            && response.status() == StatusCode::OK
            && response.content_length().is_none_or(|bytes| bytes == size)
        {
            return Some(response);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::{
        rand,
        signature::{Ed25519KeyPair, KeyPair},
    };

    #[test]
    fn only_stable_exact_repo_tags() {
        let url = format!("{REPO}/releases/tag/v1.2.3");
        assert_eq!(tag(&url), Some(Version::new(1, 2, 3)));
        for bad in [
            url.replace("github.com", "github.com.other"),
            format!("{url}-rc.1"),
            format!("{url}+a"),
            format!("{url}/../"),
        ] {
            assert!(tag(&bad).is_none());
        }
    }

    #[test]
    fn signature_binds_version_files_and_sizes() {
        let rng = rand::SystemRandom::new();
        let keys = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
        let key = Ed25519KeyPair::from_pkcs8(keys.as_ref()).unwrap();
        let row = format!("{} 4 codex-rs-windows-x64.exe\n", "ab".repeat(32));
        let body = format!("codex.rs stable 1\n1.2.3\n{row}");
        let sign = |body: &str| {
            format!(
                "{}\n{body}",
                STANDARD.encode(key.sign(body.as_bytes()).as_ref())
            )
        };
        let signed = sign(&body);
        let check =
            |data: &str| verify(data.as_bytes(), key.public_key().as_ref(), Origin::Website);
        let release = check(&signed).unwrap();
        assert_eq!(release.version, Version::new(1, 2, 3));
        assert_eq!(release.asset("codex-rs-windows-x64.exe").unwrap().size, 4);
        assert!(release.asset("codex-rs-android-arm64.apk").is_none());
        let publisher = STANDARD.decode(KEY.trim()).unwrap();
        assert_eq!(publisher.len(), 32);
        assert!(verify(signed.as_bytes(), &publisher, Origin::Website).is_none());
        for forged in [
            signed.replace("1.2.3", "1.2.4"),
            signed.replace(" 4 ", " 9 "),
            signed.replace("x64", "arm"),
            format!("{signed}{row}"),
        ] {
            assert!(check(&forged).is_none());
        }
        for bad in [
            format!("{body}{row}"),
            body.replace("1.2.3", "1.2.3-rc"),
            body.replace(" 4 ", " 0 "),
            body.replace("windows", "../other"),
            body.replace("ab", "zz"),
            body.replace("stable 1", "stable 2"),
        ] {
            assert!(check(&sign(&bad)).is_none());
        }
    }
}
