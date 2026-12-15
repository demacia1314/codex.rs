//! ARM64 release checks run outside the UI and Link transport. No session
//! token, device name or account identifier is sent to the release host.
mod delta;
use egui::Context;
use reqwest::{Client, Response, StatusCode, header, redirect};
use semver::Version;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};

const REPO: &str = "https://github.com/demacia1314/codex.rs";
const APK: &str = "codex-rs-android-arm64.apk";
const MAX: u64 = 192 * 1024 * 1024;
const PART: &str = "link-update.part";
const READY: &str = "link-update.apk";
// An Activity may be recreated during a transfer. Never unlink a live download.
static IO: Mutex<()> = Mutex::new(());

#[derive(Default)]
pub(crate) enum Stage {
    #[default]
    Idle,
    Checking,
    Current,
    Available(Version),
    Downloading(u8),
    Ready(Version),
    Installing,
    Failed,
    CheckFailed,
    Cancelled,
    Permission,
    Unsupported,
}
enum Message {
    State(Stage),
    Cleaned,
}
#[derive(Default)]
pub struct Updater {
    pub(crate) stage: Stage,
    cache: Option<PathBuf>,
    installed: Option<PathBuf>,
    rx: Option<mpsc::Receiver<Message>>,
    cancel: Arc<AtomicBool>,
    install: Option<String>,
    last_action: Option<std::time::Instant>,
}
impl Drop for Updater {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

fn parse_version(tag: &str) -> Option<Version> {
    let v = Version::parse(tag.strip_prefix(&format!("{REPO}/releases/tag/v"))?).ok()?;
    (v.pre.is_empty() && v.build.is_empty()).then_some(v)
}
fn digest(manifest: &str) -> Option<&str> {
    asset_hash(manifest, APK)
}
fn asset_hash<'a>(manifest: &'a str, name: &str) -> Option<&'a str> {
    let mut lines = manifest
        .lines()
        .filter_map(|s| s.split_once("  "))
        .filter(|v| v.1 == name);
    let (hash, _) = lines.next()?;
    (lines.next().is_none() && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
        .then_some(hash)
}
fn client() -> Option<Client> {
    crate::network::builder()
        .https_only(true)
        .connect_timeout(Duration::from_secs(8))
        .read_timeout(Duration::from_secs(30))
        .timeout(Duration::from_secs(240))
        .user_agent(concat!("codex.rs-android/", env!("CARGO_PKG_VERSION")))
        .redirect(redirect::Policy::custom(|a| {
            if a.previous().len() < 4
                && a.url().scheme() == "https"
                && matches!(
                    a.url().host_str(),
                    Some("release-assets.githubusercontent.com" | "objects.githubusercontent.com")
                )
            {
                a.follow()
            } else {
                a.stop()
            }
        }))
        .build()
        .ok()
}
async fn check(client: &Client) -> Option<Stage> {
    let r = client
        .head(format!("{REPO}/releases/latest"))
        .timeout(Duration::from_secs(12))
        .send()
        .await
        .ok()?;
    if !r.status().is_redirection() {
        return None;
    }
    let version = parse_version(r.headers().get(header::LOCATION)?.to_str().ok()?)?;
    let current = Version::parse(env!("CARGO_PKG_VERSION")).ok()?;
    Some(if version > current {
        Stage::Available(version)
    } else {
        Stage::Current
    })
}
async fn manifest(mut r: Response) -> Option<String> {
    if r.status() != StatusCode::OK {
        return None;
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = r.chunk().await.ok()? {
        if bytes.len() + chunk.len() > 32768 {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    String::from_utf8(bytes).ok()
}
fn clean(dir: &Path) {
    // Only files we created in Android's private cache. Never inspect Downloads.
    for name in [PART, READY] {
        let _ = fs::remove_file(dir.join(name));
    }
}
async fn download(
    client: &Client,
    version: Version,
    cache: &Path,
    installed: Option<&Path>,
    cancel: &AtomicBool,
    report: &impl Fn(Stage),
) -> Option<Stage> {
    let base = format!("{REPO}/releases/download/v{version}");
    let sums = manifest(
        client
            .get(format!("{base}/SHA256SUMS.txt"))
            .send()
            .await
            .ok()?,
    )
    .await?;
    let hash = digest(&sums)?.to_ascii_lowercase();
    if let Some(apk) = installed
        && asset_hash(&sums, delta::NAME).is_some()
    {
        if delta::fetch(client, &base, apk, cache, &sums, cancel, report)
            .await
            .is_some()
        {
            return Some(Stage::Ready(version));
        }
        let _ = fs::remove_file(cache.join(PART));
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        report(Stage::Downloading(0));
    }
    let mut res = client.get(format!("{base}/{APK}")).send().await.ok()?;
    let len = res.content_length()?;
    if res.status() != StatusCode::OK || !(1..=MAX).contains(&len) {
        return None;
    }
    let path = cache.join(PART);
    let mut file = fs::File::create_new(&path).ok()?;
    let mut hasher = Sha256::new();
    let mut n = 0;
    let mut last = 0;
    while let Some(chunk) = res.chunk().await.ok()? {
        n += chunk.len() as u64;
        if n > len {
            return None;
        }
        file.write_all(&chunk).ok()?;
        hasher.update(&chunk);
        let progress = (100 * n / len) as u8;
        if progress != last {
            report(Stage::Downloading(progress));
            last = progress;
        }
    }
    if n != len || format!("{:x}", hasher.finalize()) != hash {
        return None;
    }
    file.sync_all().ok()?;
    drop(file);
    fs::rename(path, cache.join(READY)).ok()?;
    Some(Stage::Ready(version))
}

impl Updater {
    pub fn init(
        &mut self,
        ctx: &Context,
        cache: &str,
        installed: &str,
        check_now: bool,
        supported: bool,
    ) {
        self.installed = Path::new(installed).is_absolute().then(|| installed.into());
        if !Path::new(cache).is_absolute() {
            self.stage = Stage::Failed;
            return;
        }
        self.cache = Some(cache.into());
        if !supported {
            self.stage = Stage::Unsupported;
        }
        self.start(ctx, None, !supported || !check_now);
    }
    fn start(&mut self, ctx: &Context, version: Option<Version>, only_clean: bool) {
        let installed = self.installed.clone();
        let Some(dir) = self.cache.clone() else {
            return;
        };
        if self.rx.is_some() {
            return;
        }
        if !only_clean {
            self.stage = if version.is_some() {
                Stage::Downloading(0)
            } else {
                Stage::Checking
            };
        }
        self.cancel = Default::default();
        let cancel = self.cancel.clone();
        let ctx = ctx.clone();
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        std::thread::spawn(move || {
            let _lock = IO.lock().unwrap_or_else(|e| e.into_inner());
            clean(&dir);
            if only_clean {
                let _ = tx.send(Message::Cleaned);
                ctx.request_repaint();
                return;
            }
            let report = |s| {
                let _ = tx.send(Message::State(s));
                ctx.request_repaint();
            };
            let checking = version.is_none();
            let run = || {
                let client = client()?;
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .ok()?;
                rt.block_on(async {
                    let transfer=async {
                        match version {
                            Some(v)=>download(&client,v,&dir,installed.as_deref(),&cancel,&report).await,
                            None=>check(&client).await,
                        }
                    };
                    tokio::select! {
                        stage=transfer => stage,
                        _=async {while !cancel.load(Ordering::Relaxed){tokio::time::sleep(Duration::from_millis(100)).await;}} => Some(Stage::Cancelled)
                    }
                })
            };
            let mut result = run().unwrap_or(if checking {
                Stage::CheckFailed
            } else {
                Stage::Failed
            });
            if cancel.load(Ordering::Relaxed) {
                result = Stage::Cancelled;
            }
            if !matches!(result, Stage::Ready(_)) {
                clean(&dir);
            }
            report(result);
        });
    }
    pub fn poll(&mut self, ctx: &Context) {
        let Some(rx) = self.rx.as_ref() else { return };
        while let Ok(msg) = rx.try_recv() {
            match msg {
                Message::State(s) => {
                    let done = !matches!(s, Stage::Downloading(_));
                    // Cancellation may arrive after the worker has queued its
                    // final message but before the frame that consumes it.
                    if done && self.cancel.load(Ordering::Relaxed) {
                        self.rx = None;
                        self.stage = Stage::Cancelled;
                        self.start(ctx, None, true);
                        break;
                    }
                    self.stage = s;
                    if !done {
                        continue;
                    }
                }
                Message::Cleaned => {}
            }
            self.rx = None;
            break;
        }
    }
    pub(crate) fn available(&self) -> bool {
        matches!(self.stage, Stage::Available(_) | Stage::Ready(_))
    }

    pub(crate) fn act(&mut self, ctx: &Context) {
        // A double-tap on Download must not cancel or start installing it.
        if self
            .last_action
            .is_some_and(|t| t.elapsed() < Duration::from_millis(220))
        {
            return;
        }
        self.last_action = Some(std::time::Instant::now());
        match &self.stage {
            Stage::Unsupported | Stage::Checking | Stage::Installing => {}
            Stage::Downloading(_) => self.cancel.store(true, Ordering::Relaxed),
            Stage::Available(v) => self.start(ctx, Some(v.clone()), false),
            Stage::Ready(v) => {
                self.install = Some(v.to_string());
                self.stage = Stage::Installing;
            }
            _ => self.start(ctx, None, false),
        }
        ctx.request_repaint();
    }
    pub(crate) fn discard(&mut self, ctx: &Context) {
        if matches!(self.stage, Stage::Ready(_)) {
            self.stage = Stage::Cancelled;
            self.start(ctx, None, true);
        }
    }
    pub fn take_install(&mut self) -> Option<String> {
        self.install.take()
    }
    pub fn install_result(&mut self, ctx: &Context, status: &str) {
        self.stage = match status {
            "cancelled" => Stage::Cancelled,
            "permission" => Stage::Permission,
            "pending" => return,
            _ => Stage::Failed,
        };
        self.start(ctx, None, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancellation_wins_a_queued_ready_update_and_double_tap_does_not_install() {
        let ctx = Context::default();
        let mut u = Updater::default();
        u.stage = Stage::Downloading(99);
        let (tx, rx) = mpsc::channel();
        u.rx = Some(rx);
        tx.send(Message::State(Stage::Ready(Version::new(1, 2, 3))))
            .unwrap();
        u.act(&ctx);
        u.poll(&ctx);
        assert!(matches!(u.stage, Stage::Cancelled));
        u.stage = Stage::Ready(Version::new(1, 2, 3));
        u.act(&ctx);
        assert!(u.take_install().is_none());
        u.last_action = None;
        u.act(&ctx);
        assert_eq!(u.take_install().as_deref(), Some("1.2.3"));
        assert!(u.take_install().is_none());
    }
    #[test]
    fn accepts_one_stable_tag_and_one_exact_arm64_checksum() {
        let tag = format!("{REPO}/releases/tag/v0.8.4");
        assert_eq!(parse_version(&tag), Some(Version::new(0, 8, 4)));
        for bad in [
            format!("{tag}-rc.1"),
            format!("{tag}+build"),
            tag.replace("github.com", "example.org"),
            format!("{tag}/../"),
        ] {
            assert!(parse_version(&bad).is_none());
        }
        let sum = "a9".repeat(32);
        let row = format!("{sum}  {APK}\n");
        assert_eq!(digest(&row), Some(sum.as_str()));
        assert!(digest(&row.repeat(2)).is_none());
        assert!(digest(&row.replace("arm64", "x64")).is_none());
        assert!(digest(&row.replace("a9", "zx")).is_none());
    }
    #[test]
    fn cleanup_preserves_unrelated_files_and_clears_interrupted_downloads() {
        let dir = std::env::temp_dir().join(format!(
            "link-updater-{}-{:?}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&dir).unwrap();
        for name in [PART, READY, "my-install.apk"] {
            fs::write(dir.join(name), b"data").unwrap();
        }
        clean(&dir);
        clean(&dir);
        assert!(dir.join("my-install.apk").exists());
        assert!(!dir.join(PART).exists() && !dir.join(READY).exists());
        fs::remove_file(dir.join("my-install.apk")).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
