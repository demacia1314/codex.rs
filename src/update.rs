mod cleanup;
mod delta;

use crate::i18n::text;
use anyhow::{Context, Result, ensure};
use eframe::egui;
use reqwest::{Client, StatusCode};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Seek},
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, Instant},
};

const LATEST: &str = "https://api.github.com/repos/demacia1314/codex.rs/releases/latest";
const FILE: &str = "codex-rs-windows-x64.exe";
use codex_update::MAX_SIZE;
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
    pub size: u64,
    digest: String,
    patch: Option<delta::Delta>,
}

impl Package {
    pub fn download_size(&self) -> u64 {
        self.patch.as_ref().map_or(self.size, |p| p.size)
    }
}

impl Release {
    fn newer(self) -> Result<Option<Package>> {
        self.newer_than(&Version::parse(VERSION)?)
    }
    fn newer_than(self, current: &Version) -> Result<Option<Package>> {
        if self.draft || self.prerelease {
            return Ok(None);
        }
        let version = Version::parse(
            self.tag_name
                .strip_prefix('v')
                .context(text("版本标签无效"))?,
        )?;
        if !version.pre.is_empty() || !version.build.is_empty() || &version <= current {
            return Ok(None);
        }
        let asset = self
            .assets
            .iter()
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
            patch: delta::select(&self.assets, asset.size),
        }))
    }
}

fn client() -> Result<Client> {
    Ok(codex_link::network::builder()
        .https_only(true)
        .user_agent(concat!("codex.rs/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(8))
        .read_timeout(Duration::from_secs(40))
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

const REPO: &str = env!("CARGO_PKG_REPOSITORY");

fn redirect_version(location: &str) -> Result<Version> {
    let tag = location
        .strip_prefix(&format!("{REPO}/releases/tag/v"))
        .context(text("版本标签无效"))?;
    let version = Version::parse(tag)?;
    ensure!(
        version.pre.is_empty() && version.build.is_empty(),
        "unstable tag"
    );
    Ok(version)
}

fn checksum(manifest: &str) -> Result<&str> {
    let mut matches = manifest.lines().filter_map(|line| {
        let (value, name) = line.split_once("  ")?;
        (name == FILE).then_some(value)
    });
    let hash = matches.next().context(text("缺少 Windows 更新包"))?;
    ensure!(
        matches.next().is_none() && hash.len() == 64 && hash.bytes().all(|c| c.is_ascii_hexdigit()),
        "invalid checksum entry"
    );
    Ok(hash)
}

// Resolve once, then pin both files to that tag even if a release ships mid-check.
// The redirect policy stops at the tag page. Only asset hosts can be followed.
async fn check_public(client: &Client, current: &Version) -> Result<State> {
    let response = client
        .head(format!("{REPO}/releases/latest"))
        .send()
        .await?;
    ensure!(response.status().is_redirection(), "expected a release tag");
    let version = redirect_version(
        response
            .headers()
            .get(reqwest::header::LOCATION)
            .context(text("版本标签无效"))?
            .to_str()?,
    )?;
    if &version <= current {
        return Ok(State::Current);
    }
    let root = format!("{REPO}/releases/download/v{version}");
    let (manifest, binary) = tokio::try_join!(
        client.get(format!("{root}/SHA256SUMS.txt")).send(),
        client.head(format!("{root}/{FILE}")).send()
    )?;
    ensure!(
        manifest.status() == StatusCode::OK && binary.status() == StatusCode::OK,
        "missing release assets"
    );
    let size = binary
        .headers()
        .get(reqwest::header::CONTENT_LENGTH)
        .context(text("更新包大小异常"))?
        .to_str()?
        .parse()?;
    let mut bytes = Vec::new();
    let mut manifest = manifest;
    while let Some(chunk) = manifest.chunk().await? {
        ensure!(bytes.len() + chunk.len() <= 32768, "oversized manifest");
        bytes.extend_from_slice(&chunk);
    }
    let manifest = std::str::from_utf8(&bytes)?;
    let hash = checksum(manifest)?;
    let release = Release {
        tag_name: format!("v{version}"),
        draft: false,
        prerelease: false,
        assets: std::iter::once(Asset {
            name: FILE.into(),
            size,
            digest: Some(format!("sha256:{hash}")),
        })
        .chain(delta::assets(manifest))
        .collect(),
    };
    Ok(release
        .newer_than(current)?
        .map_or(State::Current, State::Available))
}

async fn check() -> Result<State> {
    let client = client()?;
    if let Ok(Ok(state)) = tokio::time::timeout(
        Duration::from_secs(15),
        check_public(&client, &Version::parse(VERSION)?),
    )
    .await
    {
        return Ok(state);
    }
    check_api(&client).await.map_err(|_| {
        anyhow::anyhow!(if crate::i18n::english() {
            "Couldn’t verify the GitHub release. Try again later."
        } else {
            "暂时无法验证 GitHub 发布版本，请稍后重试。"
        })
    })
}

async fn check_api(client: &Client) -> Result<State> {
    let response = client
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

// The download is delete-pending from creation until the verified swap.
// Windows also closes the handle on a crash, unlike a path-only TempPath.
pub struct Staged {
    file: fs::File,
    temp: tempfile::TempPath,
}

fn stage(path: &Path) -> Result<Staged> {
    let directory = path.parent().context(text("无法定位安装目录"))?;
    let mut temp = tempfile::Builder::new()
        .prefix(".codex-rs-")
        .make_in(directory, cleanup::new_download)
        .with_context(|| {
            format!(
                "{} {}",
                if crate::i18n::english() {
                    "Cannot write to"
                } else {
                    "无法写入安装目录"
                },
                directory.display()
            )
        })?;
    cleanup::disposition(temp.as_file(), true)?;
    // The file handle now owns cleanup. Never unlink a later namesake.
    temp.disable_cleanup(true);
    let (file, temp) = temp.into_parts();
    Ok(Staged { file, temp })
}

// Never buffer the full executable. Re-read the file on disk before a swap,
// including when the user leaves a verified package waiting for hours.
fn verify(package: &Package, file: &mut fs::File) -> Result<()> {
    file.rewind()?;
    ensure!(
        file.metadata()?.len() == package.size,
        "{}",
        text("更新包大小异常")
    );
    let mut magic = [0; 2];
    file.read_exact(&mut magic)?;
    let mut hash = Sha256::new();
    hash.update(magic);
    std::io::copy(file, &mut hash)?;
    ensure!(
        &magic == b"MZ" && format!("{:x}", hash.finalize()) == package.digest,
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
    use tokio::io::AsyncWriteExt;
    if let Some(patch) = &package.patch {
        if let Ok(staged) = delta::download(&package, patch, send, ctx).await {
            return Ok(State::Ready(package, staged));
        }
        // Discard the candidate before falling back. Never install a recipe
        // or reuse a partially reconstructed executable.
        send.send(State::Downloading(0, package.size))?;
        ctx.request_repaint();
    }
    let url = format!(
        "{}/releases/download/v{}/{FILE}",
        env!("CARGO_PKG_REPOSITORY"),
        package.version
    );
    let staged = stage(&std::env::current_exe()?)?;
    let file = tokio::fs::File::from_std(staged.file.try_clone()?);
    let mut file = tokio::io::BufWriter::with_capacity(256 * 1024, file);
    let mut response = client()?.get(url).send().await?.error_for_status()?;
    let mut received = 0u64;
    let mut tick = Instant::now();
    let mut hash = Sha256::new();
    let mut header = Vec::with_capacity(2);
    while let Some(chunk) = response.chunk().await? {
        received += chunk.len() as u64;
        ensure!(received <= package.size, "{}", text("更新包大小异常"));
        header.extend_from_slice(&chunk[..chunk.len().min(2 - header.len())]);
        hash.update(&chunk);
        file.write_all(&chunk).await?;
        if tick.elapsed() >= Duration::from_millis(80) || received == package.size {
            tick = Instant::now();
            send.send(State::Downloading(received, package.size))?;
            ctx.request_repaint();
        }
    }
    send.send(State::Verifying)?;
    ctx.request_repaint();
    file.flush().await?;
    file.get_ref().sync_all().await?;
    drop(file);
    ensure!(
        received == package.size
            && header == b"MZ"
            && format!("{:x}", hash.finalize()) == package.digest,
        "{}",
        text("更新包校验失败")
    );
    Ok(State::Ready(package, staged))
}

fn replace(path: &Path, package: &Package, mut staged: Staged) -> Result<PathBuf> {
    ensure!(
        path.parent() == staged.temp.parent(),
        "{}",
        text("无法定位安装目录")
    );
    verify(package, &mut staged.file)?;
    let backup = path.with_extension(format!("previous-{VERSION}.exe"));
    ensure!(
        !backup.try_exists()?,
        "{} {}",
        text("请先移走已有备份"),
        backup.display()
    );
    cleanup::move_new(path, &backup)?;
    let swap = cleanup::disposition(&staged.file, false)
        .and_then(|()| cleanup::move_new(&staged.temp, path));
    if let Err(error) = swap {
        let _ = cleanup::disposition(&staged.file, true);
        cleanup::move_new(&backup, path)
            .with_context(|| format!("{} {}", text("请从备份恢复"), backup.display()))?;
        return Err(error.into());
    }
    Ok(backup)
}

fn install_at(path: &Path, package: Package, staged: Staged) -> Result<State> {
    let original = fs::File::open(path)?;
    let backup = replace(path, &package, staged)?;
    if let Err(error) = std::process::Command::new(path).spawn() {
        cleanup::rollback(&backup, path, &package)
            .with_context(|| format!("{} {}", text("请从备份恢复"), backup.display()))?;
        return Err(error.into());
    }
    // A missing receipt may leave a backup behind. It must never turn a
    // successful install into a failure or authorize a deletion by name.
    let _ = cleanup::record(path, original, &package);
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
    Downloading(u64, u64),
    Verifying,
    Ready(Package, Staged),
    Installing,
    Restarting,
    Failed(String),
}

#[derive(Default)]
pub struct Updater {
    pub state: State,
    pub offer: Option<Package>,
    pub dismissed: bool,
    pub since: Option<Instant>,
    cleanup_started: bool,
    next: Option<Instant>,
    task: Option<tokio::task::JoinHandle<()>>,
    events: Option<mpsc::Receiver<State>>,
}

impl Updater {
    pub fn cleanup_after_startup(&mut self) {
        if !cfg!(any(test, feature = "ui-smoke")) && !self.cleanup_started {
            self.cleanup_started = true;
            tokio::spawn(cleanup::after_startup());
        }
    }

    #[cfg(feature = "ui-smoke")]
    pub fn example(&mut self, view: &str) {
        let p = Package {
            version: {
                let mut version = Version::parse(VERSION).unwrap();
                version.patch += 1;
                version
            },
            size: 190_285_312,
            digest: String::new(),
            patch: None,
        };
        self.offer = Some(p.clone());
        self.since = Instant::now().checked_sub(Duration::from_secs(7));
        self.state = match view {
            "download" => State::Downloading(124_400_000, p.size),
            "install" => State::Installing,
            "update-ready" => State::Ready(p, stage(&std::env::temp_dir().join(FILE)).unwrap()),
            _ => State::Available(p),
        };
    }
    pub fn start(&mut self, ctx: &egui::Context) {
        self.begin(ctx, false);
    }
    fn begin(&mut self, ctx: &egui::Context, automatic: bool) {
        if matches!(
            self.state,
            State::Installing
                | State::Restarting
                | State::Downloading(..)
                | State::Checking
                | State::Verifying
        ) {
            return;
        }
        self.since = Some(Instant::now());
        if !automatic {
            self.dismissed = false;
        }
        // A daily refresh can replace a stale offer, but it must never
        // turn a version check into an automatic download or installation.
        let before = if automatic {
            State::Idle
        } else {
            std::mem::take(&mut self.state)
        };
        self.state = match &before {
            State::Ready(..) => State::Installing,
            State::Available(p) => State::Downloading(0, p.download_size()),
            _ => State::Checking,
        };
        self.next = Some(Instant::now() + Duration::from_secs(86400));
        let (send, receive) = mpsc::channel();
        self.events = Some(receive);
        let ctx = ctx.clone();
        self.task = Some(tokio::spawn(async move {
            let result = match before {
                State::Ready(package, staged) => tokio::task::spawn_blocking(move || {
                    install_at(&std::env::current_exe()?, package, staged)
                })
                .await
                .unwrap_or_else(|error| Err(error.into())),
                State::Available(package) => download(package, &send, &ctx).await,
                _ => check().await,
            };
            let state = result.unwrap_or_else(|error| State::Failed(format!("{error:#}")));
            let _ = send.send(state);
            ctx.request_repaint();
        }));
    }

    pub async fn finish(&mut self) -> Result<()> {
        if matches!(self.state, State::Installing) {
            if let Some(task) = self.task.take() {
                task.await?;
            }
            if let Some(events) = self.events.take() {
                for event in events.try_iter() {
                    if let State::Failed(error) = event {
                        anyhow::bail!(error);
                    }
                }
            }
        } else if !matches!(self.state, State::Restarting) {
            self.cancel();
        }
        Ok(())
    }
    pub fn cancel(&mut self) {
        if matches!(self.state, State::Installing | State::Restarting) {
            return;
        }
        if let Some(task) = self.task.take() {
            task.abort();
        }
        self.events = None;
        self.state = self.offer.clone().map_or(State::Idle, State::Available);
    }

    pub fn poll(&mut self, ctx: &egui::Context, automatic: bool) {
        if let Some(events) = &self.events {
            for state in events.try_iter() {
                match &state {
                    State::Available(offer) => {
                        if self
                            .offer
                            .as_ref()
                            .is_none_or(|old| old.version != offer.version)
                        {
                            self.dismissed = false;
                        }
                        self.offer = Some(offer.clone());
                        self.since = Some(Instant::now());
                    }
                    State::Ready(..) => self.since = Some(Instant::now()),
                    State::Current | State::NoRelease => self.offer = None,
                    _ => {}
                }
                self.state = state;
            }
        }
        if automatic
            && !cfg!(feature = "ui-smoke")
            && matches!(
                self.state,
                State::Idle
                    | State::NoRelease
                    | State::Current
                    | State::Failed(_)
                    | State::Available(_)
            )
        {
            let deadline = *self
                .next
                .get_or_insert_with(|| Instant::now() + Duration::from_secs(5));
            if Instant::now() >= deadline {
                self.begin(ctx, true);
            } else {
                ctx.request_repaint_after(deadline.saturating_duration_since(Instant::now()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "requires public GitHub Releases access"]
    async fn public_updater_without_rest_or_auth() -> Result<()> {
        let client = client()?;
        let State::Available(pkg) = check_public(&client, &Version::new(0, 0, 0)).await? else {
            anyhow::bail!("no public package");
        };
        eprintln!(
            "Verified public release metadata v{} {} bytes {}",
            pkg.version, pkg.size, pkg.digest
        );
        if let Ok(file) = std::env::var("CODEX_RS_VERIFY_PUBLIC_PACKAGE") {
            verify(&pkg, &mut fs::File::open(file)?)?;
        }
        Ok(())
    }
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
    fn dismissed_release_stays_hidden_until_a_new_version_arrives() {
        let ctx = egui::Context::default();
        let (tx, rx) = mpsc::channel();
        let mut updater = Updater {
            events: Some(rx),
            ..Default::default()
        };
        for (tag, hidden) in [("v90.0.0", false), ("v90.0.0", true), ("v91.0.0", false)] {
            tx.send(State::Available(release(tag).newer().unwrap().unwrap()))
                .ok()
                .unwrap();
            updater.poll(&ctx, false);
            assert_eq!(updater.dismissed, hidden);
            updater.dismissed = true;
        }
    }

    #[test]
    fn public_release_only_trusts_exact_repo_and_stable_version() {
        let url = format!("{REPO}/releases/tag/v1.2.3");
        assert_eq!(redirect_version(&url).unwrap(), Version::new(1, 2, 3));
        for bad in [
            url.replace("github.com", "github.com.example"),
            format!("{url}-beta"),
            format!("{url}/more"),
            format!("{url}+abc"),
        ] {
            assert!(redirect_version(&bad).is_err());
        }
    }

    #[test]
    fn manifest_requires_one_exact_windows_filename() {
        let digest = "ab".repeat(32);
        let line = format!("{digest}  {FILE}");
        assert_eq!(
            checksum(&format!("bad  other.zip\r\n{line}\r\n")).unwrap(),
            digest
        );
        for bad in [
            format!("{line}\n{line}"),
            format!("{line}.bak"),
            format!("{digest}  ../{FILE}"),
            format!("xyz  {FILE}"),
        ] {
            assert!(checksum(&bad).is_err());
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

    fn fixture(path: &Path, data: &[u8]) -> Staged {
        use std::io::Write;
        let mut staged = stage(path).unwrap();
        staged.file.write_all(data).unwrap();
        staged
    }

    #[test]
    fn failed_launch_restores_renamed_exe_in_custom_directory() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("自定义 路径");
        fs::create_dir(&dir).unwrap();
        let path = dir.join("renamed client.exe");
        fs::write(&path, b"original").unwrap();
        let package = release("v99.0.0").newer().unwrap().unwrap();
        let temp = fixture(&path, b"MZnew");
        assert!(install_at(&path, package, temp).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"original");
        assert_eq!(fs::read_dir(dir).unwrap().count(), 1);
    }
    #[test]
    fn bad_updates_leave_existing_app_untouched_and_valid_updates_keep_backup() {
        let package = release("v99.0.0").newer().unwrap().unwrap();
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("codex-rs.exe");
        fs::write(&path, b"old").unwrap();
        assert!(replace(&path, &package, fixture(&path, b"MZbad")).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"old");
        let backup = replace(&path, &package, fixture(&path, b"MZnew")).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"MZnew");
        assert!(replace(&path, &package, fixture(&path, b"MZnew")).is_err());
        assert_eq!(fs::read(backup).unwrap(), b"old");
    }
}
