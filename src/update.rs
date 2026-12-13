use crate::i18n::text;
use anyhow::{Context, Result, ensure};
use eframe::egui;
use reqwest::{Client, StatusCode};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, Instant},
};

const LATEST: &str = "https://api.github.com/repos/demacia1314/codex.rs/releases/latest";
const FILE: &str = "codex-rs-windows-x64.exe";
const MAX_SIZE: u64 = 128 * 1024 * 1024;
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    size: u64,
    digest: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Package {
    pub version: Version,
    size: u64,
    digest: String,
}

impl Release {
    fn newer(self) -> Result<Option<Package>> {
        if self.draft || self.prerelease {
            return Ok(None);
        }
        let version = Version::parse(
            self.tag_name
                .strip_prefix('v')
                .context(text("版本标签无效"))?,
        )?;
        if !version.pre.is_empty()
            || !version.build.is_empty()
            || version <= Version::parse(VERSION)?
        {
            return Ok(None);
        }
        let asset = self
            .assets
            .into_iter()
            .find(|item| item.name == FILE)
            .context(text("缺少 Windows 更新包"))?;
        let digest = asset
            .digest
            .as_deref()
            .and_then(|value| value.strip_prefix("sha256:"))
            .filter(|hash| hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()))
            .context(text("缺少有效的 SHA-256 校验值"))?;
        ensure!(
            (1..=MAX_SIZE).contains(&asset.size),
            "{}",
            text("更新包大小异常")
        );
        Ok(Some(Package {
            version,
            size: asset.size,
            digest: digest.to_ascii_lowercase(),
        }))
    }
}

fn client() -> Result<Client> {
    Ok(Client::builder()
        .https_only(true)
        .user_agent(concat!("codex.rs/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(180))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() < 4
                && matches!(
                    attempt.url().host_str(),
                    Some("release-assets.githubusercontent.com" | "objects.githubusercontent.com")
                )
            {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .build()?)
}

async fn check() -> Result<State> {
    let response = client()?
        .get(LATEST)
        .timeout(Duration::from_secs(15))
        .send()
        .await?;
    if response.status() == StatusCode::NOT_FOUND {
        return Ok(State::NoRelease);
    }
    let release: Release = response.error_for_status()?.json().await?;
    Ok(release.newer()?.map_or(State::Current, State::Available))
}

fn verify(package: &Package, bytes: &[u8]) -> Result<()> {
    ensure!(
        bytes.len() as u64 == package.size
            && bytes.starts_with(b"MZ")
            && format!("{:x}", Sha256::digest(bytes)) == package.digest,
        "{}",
        text("更新包校验失败")
    );
    Ok(())
}

async fn download(
    package: Package,
    send: &mpsc::Sender<State>,
    ctx: &egui::Context,
) -> Result<State> {
    let url = format!(
        "{}/releases/download/v{}/{FILE}",
        env!("CARGO_PKG_REPOSITORY"),
        package.version
    );
    let mut response = client()?.get(url).send().await?.error_for_status()?;
    let mut bytes = Vec::with_capacity(package.size as usize);
    let mut previous = 0;
    while let Some(chunk) = response.chunk().await? {
        ensure!(
            bytes.len() + chunk.len() <= package.size as usize,
            "{}",
            text("更新包大小异常")
        );
        bytes.extend_from_slice(&chunk);
        let percent = (bytes.len() as u64 * 100 / package.size) as u8;
        if percent != previous {
            previous = percent;
            send.send(State::Downloading(percent)).ok();
            ctx.request_repaint();
        }
    }
    verify(&package, &bytes)?;
    Ok(State::Ready(package, bytes))
}

fn replace(path: &Path, package: &Package, bytes: &[u8]) -> Result<PathBuf> {
    verify(package, bytes)?;
    let directory = path.parent().context(text("无法定位安装目录"))?;
    let mut file = tempfile::Builder::new()
        .prefix(".codex-rs-")
        .tempfile_in(directory)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    let staged = file.into_temp_path();
    let backup = path.with_extension(format!("previous-{VERSION}.exe"));
    ensure!(
        !backup.try_exists()?,
        "{} {}",
        text("请先移走已有备份"),
        backup.display()
    );
    fs::rename(path, &backup)?;
    if let Err(error) = staged.persist_noclobber(path) {
        fs::rename(&backup, path)
            .with_context(|| format!("{} {}", text("请从备份恢复"), backup.display()))?;
        return Err(error.error.into());
    }
    Ok(backup)
}

fn install(package: Package, bytes: Vec<u8>) -> Result<State> {
    let path = std::env::current_exe()?;
    let backup = replace(&path, &package, &bytes)?;
    if let Err(error) = std::process::Command::new(&path).spawn() {
        fs::rename(&backup, &path)
            .with_context(|| format!("{} {}", text("请从备份恢复"), backup.display()))?;
        return Err(error.into());
    }
    Ok(State::Restarting)
}

#[derive(Default)]
pub enum State {
    #[default]
    Idle,
    Checking,
    NoRelease,
    Current,
    Available(Package),
    Downloading(u8),
    Ready(Package, Vec<u8>),
    Installing,
    Restarting,
    Failed(String),
}

#[derive(Default)]
pub struct Updater {
    pub state: State,
    next: Option<Instant>,
    task: Option<tokio::task::JoinHandle<()>>,
    events: Option<mpsc::Receiver<State>>,
}

impl Updater {
    pub fn start(&mut self, ctx: &egui::Context) {
        let before = std::mem::take(&mut self.state);
        self.state = match &before {
            State::Ready(..) => State::Installing,
            State::Available(_) => State::Downloading(0),
            _ => State::Checking,
        };
        self.next = Some(Instant::now() + Duration::from_secs(86400));
        let (send, receive) = mpsc::channel();
        self.events = Some(receive);
        let ctx = ctx.clone();
        self.task = Some(tokio::spawn(async move {
            let result = match before {
                State::Ready(package, bytes) => {
                    tokio::task::spawn_blocking(move || install(package, bytes))
                        .await
                        .unwrap_or_else(|error| Err(error.into()))
                }
                State::Available(package) => download(package, &send, &ctx).await,
                _ => check().await,
            };
            let state = result.unwrap_or_else(|error| State::Failed(error.to_string()));
            let _ = send.send(state);
            ctx.request_repaint();
        }));
    }

    pub fn cancel(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
        self.events = None;
        self.state = State::Idle;
    }

    pub fn poll(&mut self, ctx: &egui::Context, automatic: bool) {
        if let Some(events) = &self.events {
            for state in events.try_iter() {
                self.state = state;
            }
        }
        if automatic
            && !cfg!(feature = "ui-smoke")
            && matches!(
                self.state,
                State::Idle | State::NoRelease | State::Current | State::Failed(_)
            )
        {
            let deadline = *self
                .next
                .get_or_insert_with(|| Instant::now() + Duration::from_secs(5));
            if Instant::now() >= deadline {
                self.start(ctx);
            } else {
                ctx.request_repaint_after(deadline.saturating_duration_since(Instant::now()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str) -> Release {
        Release {
            tag_name: tag.into(),
            draft: false,
            prerelease: false,
            assets: vec![Asset {
                name: FILE.into(),
                size: 5,
                digest: Some(format!("sha256:{:x}", Sha256::digest(b"MZnew"))),
            }],
        }
    }

    #[test]
    fn stable_newer_windows_assets_only() {
        for tag in ["v0.0.1", "v99.0.0-beta.1", &format!("v{VERSION}")] {
            assert!(release(tag).newer().unwrap().is_none());
        }
        let mut candidate = release("v99.0.0");
        candidate.assets[0].digest = None;
        assert!(candidate.newer().is_err());
        let mut candidate = release("v99.0.0");
        candidate.assets[0].size = MAX_SIZE + 1;
        assert!(candidate.newer().is_err());
        let mut candidate = release("v99.0.0");
        candidate.prerelease = true;
        assert!(candidate.newer().unwrap().is_none());
        let mut candidate = release("v99.0.0");
        candidate.assets[0].name = "other.exe".into();
        assert!(candidate.newer().is_err());
    }

    #[test]
    fn bad_updates_leave_existing_app_untouched_and_valid_updates_keep_backup() {
        let package = release("v99.0.0").newer().unwrap().unwrap();
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("codex-rs.exe");
        fs::write(&path, b"old").unwrap();
        assert!(replace(&path, &package, b"MZbad").is_err());
        assert_eq!(fs::read(&path).unwrap(), b"old");
        let backup = replace(&path, &package, b"MZnew").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"MZnew");
        assert!(replace(&path, &package, b"MZnew").is_err());
        assert_eq!(fs::read(backup).unwrap(), b"old");
    }
}
