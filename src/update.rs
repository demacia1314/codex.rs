mod cleanup;
mod delta;

use crate::i18n::text;
use anyhow::{Context, Result, ensure};
use codex_link::release::{self, Asset, Origin, Release};
use eframe::egui;
use reqwest::Client;
use semver::Version;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Seek},
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, Instant},
};

const FILE: &str = "codex-rs-windows-x64.exe";
use codex_update::MAX_SIZE;
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Debug)]
pub struct Package {
    pub version: Version,
    pub size: u64,
    digest: String,
    source: Origin,
    patch: Option<delta::Delta>,
}

impl Package {
    pub fn download_size(&self) -> u64 {
        self.patch.as_ref().map_or(self.size, |p| p.size)
    }
}

fn offered(release: Release, current: &Version) -> Result<Option<Package>> {
    if !release.version.pre.is_empty()
        || !release.version.build.is_empty()
        || &release.version <= current
    {
        return Ok(None);
    }
    let asset = release.asset(FILE).context(text("缺少 Windows 更新包"))?;
    ensure!(
        (1..=MAX_SIZE).contains(&asset.size),
        "{}",
        text("更新包大小异常")
    );
    ensure!(
        asset.digest.len() == 64 && asset.digest.bytes().all(|b| b.is_ascii_hexdigit()),
        "{}",
        text("缺少有效的 SHA-256 校验值")
    );
    Ok(Some(Package {
        version: release.version.clone(),
        size: asset.size,
        digest: asset.digest.clone(),
        source: release.source,
        patch: delta::select(&release.assets, asset.size),
    }))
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

async fn check_public(client: &Client, current: &Version) -> Result<State> {
    let Some(release) = release::latest(client, current, FILE).await else {
        return Ok(State::CheckFailed);
    };
    Ok(offered(release, current)?.map_or(State::Current, State::Available))
}

async fn check() -> Result<State> {
    check_public(&client()?, &Version::parse(VERSION)?).await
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
    let urls = package.source.urls(&package.version, FILE);
    let staged = stage(&std::env::current_exe()?)?;
    let file = tokio::fs::File::from_std(staged.file.try_clone()?);
    let mut file = tokio::io::BufWriter::with_capacity(256 * 1024, file);
    let mut response = release::get(&client()?, urls, package.size)
        .await
        .context(text("下载失败"))?;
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
    CheckFailed,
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
    pub auto_install: bool,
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
            source: Origin::Website,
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
    pub fn summary(&self, blocker: Option<&str>) -> serde_json::Value {
        let state = match &self.state {
            State::Idle => "idle",
            State::Checking => "checking",
            State::CheckFailed => "checkFailed",
            State::Current => "current",
            State::Available(_) => "available",
            State::Downloading(..) => "downloading",
            State::Verifying => "verifying",
            State::Ready(..) => "ready",
            State::Installing => "installing",
            State::Restarting => "restarting",
            State::Failed(_) => "failed",
        };
        let mut out = serde_json::json!({
            "current": VERSION,
            "state": state,
        });
        if let Some(offer) = &self.offer {
            out["target"] = serde_json::json!(offer.version.to_string());
            out["size"] = serde_json::json!(offer.download_size());
            if offer.download_size() < offer.size {
                out["delta"] = true.into();
            }
        }
        if let State::Downloading(received, total) = self.state {
            out["received"] = serde_json::json!(received);
            out["total"] = serde_json::json!(total);
        }
        if matches!(self.state, State::Ready(..))
            && let Some(reason) = blocker
        {
            out["blocker"] = serde_json::json!(reason);
        }
        if let State::Failed(message) = &self.state {
            let short: String = message.chars().take(160).collect();
            out["error"] = serde_json::json!(short);
        }
        if self.auto_install {
            out["auto"] = true.into();
        }
        out
    }

    pub fn remote_command(
        &mut self,
        ctx: &egui::Context,
        command: &str,
        blocker: Option<&str>,
    ) -> bool {
        match command {
            "cancel" => {
                self.auto_install = false;
                self.cancel();
                true
            }
            "check" => {
                self.auto_install = false;
                if matches!(
                    self.state,
                    State::Checking
                        | State::Downloading(..)
                        | State::Verifying
                        | State::Installing
                        | State::Restarting
                ) {
                    return true;
                }
                if matches!(self.state, State::Ready(..)) {
                    return true;
                }
                self.offer = None;
                self.state = State::Idle;
                self.start(ctx);
                true
            }
            "install" => {
                self.auto_install = true;
                match &self.state {
                    State::Ready(..) => {
                        if blocker.is_none() {
                            self.start(ctx);
                        }
                        true
                    }
                    State::Idle
                    | State::Current
                    | State::CheckFailed
                    | State::Failed(_)
                    | State::Available(_) => {
                        self.start(ctx);
                        true
                    }
                    State::Checking
                    | State::Downloading(..)
                    | State::Verifying
                    | State::Installing
                    | State::Restarting => true,
                }
            }
            _ => false,
        }
    }

    pub fn cancel(&mut self) {
        self.auto_install = false;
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
                    State::Current | State::CheckFailed => {
                        self.offer = None;
                        self.auto_install = false;
                    }
                    State::Failed(_) => {
                        self.auto_install = false;
                    }
                    _ => {}
                }
                self.state = state;
            }
        }
        if self.auto_install && matches!(self.state, State::Available(_)) {
            self.start(ctx);
        }
        if automatic
            && !cfg!(feature = "ui-smoke")
            && matches!(
                self.state,
                State::Idle
                    | State::CheckFailed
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
    #[ignore = "requires access to the public signed update index"]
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
            version: Version::parse(tag.strip_prefix('v').unwrap()).unwrap(),
            source: Origin::Website,
            assets: vec![Asset {
                name: FILE.into(),
                size: 5,
                digest: format!("{:x}", Sha256::digest(b"MZnew")),
            }],
        }
    }
    fn newer(r: Release) -> Result<Option<Package>> {
        offered(r, &Version::parse(VERSION)?)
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
            tx.send(State::Available(newer(release(tag)).unwrap().unwrap()))
                .ok()
                .unwrap();
            updater.poll(&ctx, false);
            assert_eq!(updater.dismissed, hidden);
            updater.dismissed = true;
        }
    }

    // Channel, tag, unique names, signature and digest syntax are tested in
    // the shared publisher verifier. These checks exercise Windows selection.
    #[test]
    fn stable_newer_windows_assets_only() {
        for tag in ["v0.0.1", "v99.0.0-beta.1", &format!("v{VERSION}")] {
            assert!(newer(release(tag)).unwrap().is_none());
        }
        let mut candidate = release("v99.0.0");
        candidate.assets[0].digest.clear();
        assert!(newer(candidate).is_err());
        let mut candidate = release("v99.0.0");
        candidate.assets[0].size = MAX_SIZE + 1;
        assert!(newer(candidate).is_err());
        let mut candidate = release("v99.0.0");
        candidate.version = Version::parse("99.0.0+local").unwrap();
        assert!(newer(candidate).unwrap().is_none());
        let mut candidate = release("v99.0.0");
        candidate.assets[0].name = "other.exe".into();
        assert!(newer(candidate).is_err());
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
        let package = newer(release("v99.0.0")).unwrap().unwrap();
        let temp = fixture(&path, b"MZnew");
        assert!(install_at(&path, package, temp).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"original");
        assert_eq!(fs::read_dir(dir).unwrap().count(), 1);
    }
    #[test]
    fn bad_updates_leave_existing_app_untouched_and_valid_updates_keep_backup() {
        let package = newer(release("v99.0.0")).unwrap().unwrap();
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
