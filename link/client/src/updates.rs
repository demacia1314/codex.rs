//! ARM64 release checks run outside the UI and Link transport. No session
//! token, device name or account identifier is sent to the release host.
mod delta;
use crate::release::{self, Asset, Release};
use egui::Context;
use reqwest::{Client, StatusCode, header, redirect};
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

const APK: &str = "codex-rs-android-arm64.apk";
const MAX: u64 = 192 * 1024 * 1024;
const PART: &str = "link-update.part";
const READY: &str = "link-update.apk";
// An Activity may be recreated during a transfer. Never unlink a live download.
static IO: Mutex<()> = Mutex::new(());

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    Network,
    Manifest,
    TooLarge,
    Storage,
    Checksum,
    Package,
    Blocked,
    Incompatible,
    Installer,
}
#[derive(Default)]
pub(crate) enum Stage {
    #[default]
    Idle,
    Checking,
    Current,
    Available(Release),
    Downloading(u8),
    Ready(Version),
    Installing,
    Failed(Failure),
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
    retry: Option<Release>,
    last_action: Option<std::time::Instant>,
}
impl Drop for Updater {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

fn client() -> Option<Client> {
    crate::network::builder()
        .https_only(true)
        .connect_timeout(Duration::from_secs(8))
        .read_timeout(Duration::from_secs(30))
        .timeout(Duration::from_secs(1200))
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
    let current = Version::parse(env!("CARGO_PKG_VERSION")).ok()?;
    let latest = release::latest(client, &current, APK).await?;
    Some(if latest.version > current {
        Stage::Available(latest)
    } else {
        Stage::Current
    })
}
fn clean(dir: &Path) {
    // Only files we created in Android's private cache. Never inspect Downloads.
    for name in [PART, READY] {
        let _ = fs::remove_file(dir.join(name));
    }
}
async fn download(
    client: &Client,
    release: Release,
    cache: &Path,
    installed: Option<&Path>,
    cancel: &AtomicBool,
    report: &impl Fn(Stage),
) -> Result<Stage, Failure> {
    let apk = release.asset(APK).ok_or(Failure::Manifest)?;
    if !(1..=MAX).contains(&apk.size) {
        return Err(Failure::TooLarge);
    }
    if let Some(base) = installed
        && release.asset(delta::NAME).is_some()
    {
        if delta::fetch(client, &release, base, cache, cancel, report)
            .await
            .is_some()
        {
            return Ok(Stage::Ready(release.version));
        }
        let _ = fs::remove_file(cache.join(PART));
        if cancel.load(Ordering::Relaxed) {
            return Ok(Stage::Cancelled);
        }
        report(Stage::Downloading(0));
    }
    let urls = release.source.urls(&release.version, APK);
    fetch_apk(client, [&urls[0], &urls[1]], cache, apk, cancel, report).await?;
    Ok(Stage::Ready(release.version))
}

// A proxy may stream a response without a Content-Length. Bound every write
// even then. Resume only a contiguous suffix of the exact same release file.
fn suffix(range: &str, offset: u64, previous: Option<u64>) -> Option<u64> {
    let (span, size) = range.strip_prefix("bytes ")?.split_once('/')?;
    let (first, last) = span.split_once('-')?;
    let size = size.parse::<u64>().ok()?;
    (first.parse::<u64>().ok()? == offset
        && offset < size
        && size <= MAX
        && last.parse::<u64>().ok()? == size - 1
        && previous.is_none_or(|v| v == size))
    .then_some(size)
}

async fn fetch_apk(
    client: &Client,
    urls: [&str; 2],
    cache: &Path,
    apk: &Asset,
    cancel: &AtomicBool,
    report: &impl Fn(Stage),
) -> Result<(), Failure> {
    use Failure::*;
    let path = cache.join(PART);
    let mut file = fs::File::create_new(&path).map_err(|_| Storage)?;
    let mut hasher = Sha256::new();
    let mut n = 0u64;
    let len = apk.size;
    if !(1..=MAX).contains(&len) {
        return Err(TooLarge);
    }
    let mut last = 0;
    for (attempt, url) in [urls[0], urls[1], urls[0]].into_iter().enumerate() {
        if attempt != 0 {
            tokio::time::sleep(Duration::from_millis(250 * attempt as u64)).await
        }
        if cancel.load(Ordering::Relaxed) {
            return Err(Network);
        }
        let mut request = client.get(url).header(header::ACCEPT_ENCODING, "identity");
        if n > 0 {
            request = request.header(header::RANGE, format!("bytes={n}-"));
        }
        let Ok(mut res) = request.send().await else {
            continue;
        };
        match res.status() {
            StatusCode::OK => {
                if n > 0 {
                    // Servers may legally ignore Range. Start one complete
                    // response afresh instead of appending two APKs.
                    file = fs::File::create(&path).map_err(|_| Storage)?;
                    n = 0;
                    hasher = Sha256::new();
                    last = 0;
                }
                if let Some(size) = res.content_length() {
                    if size > MAX {
                        return Err(TooLarge);
                    }
                    if size != len {
                        continue;
                    }
                }
            }
            StatusCode::PARTIAL_CONTENT if n > 0 => {
                let size = res
                    .headers()
                    .get(header::CONTENT_RANGE)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|r| suffix(r, n, Some(len)))
                    .ok_or(Network)?;
                if res.content_length().is_some_and(|l| l != size - n) {
                    return Err(Network);
                }
            }
            s if s.is_server_error() || s.is_client_error() => continue,
            _ => return Err(Network),
        }
        loop {
            let chunk = match res.chunk().await {
                Ok(Some(chunk)) => chunk,
                Ok(None) => {
                    if n != len {
                        break;
                    }
                    if format!("{:x}", hasher.finalize()) != apk.digest {
                        return Err(Checksum);
                    }
                    file.sync_all().map_err(|_| Storage)?;
                    drop(file);
                    return fs::rename(path, cache.join(READY)).map_err(|_| Storage);
                }
                Err(_) => break,
            };
            if cancel.load(Ordering::Relaxed) {
                return Err(Network);
            }
            n += chunk.len() as u64;
            if n > MAX {
                return Err(TooLarge);
            }
            if n > len {
                return Err(Network);
            }
            file.write_all(&chunk).map_err(|_| Storage)?;
            hasher.update(&chunk);
            let progress = 100 * n / len;
            if progress != last {
                report(Stage::Downloading(progress as u8));
                last = progress;
            }
        }
    }
    Err(Network)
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
            self.stage = Stage::Failed(Failure::Storage);
            return;
        }
        self.cache = Some(cache.into());
        if !supported {
            self.stage = Stage::Unsupported;
        }
        self.start(ctx, None, !supported || !check_now);
    }
    fn start(&mut self, ctx: &Context, release: Option<Release>, only_clean: bool) {
        let installed = self.installed.clone();
        let Some(dir) = self.cache.clone() else {
            return;
        };
        if self.rx.is_some() {
            return;
        }
        if !only_clean {
            self.retry.clone_from(&release);
            self.stage = if release.is_some() {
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
            let checking = release.is_none();
            let run = || {
                let client = client()?;
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .ok()?;
                rt.block_on(async {
                    let transfer=async {
                        match release {
                            Some(v)=>Some(download(&client,v,&dir,installed.as_deref(),&cancel,&report).await.unwrap_or_else(Stage::Failed)),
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
                Stage::Failed(Failure::Network)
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
            Stage::Failed(Failure::Network | Failure::Storage) if self.retry.is_some() => {
                self.start(ctx, self.retry.clone(), false)
            }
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
            "storage" => Stage::Failed(Failure::Storage),
            "package" => Stage::Failed(Failure::Package),
            "blocked" => Stage::Failed(Failure::Blocked),
            "incompatible" => Stage::Failed(Failure::Incompatible),
            _ => Stage::Failed(Failure::Installer),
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
    fn resume_rejects_gaps_overlaps_partial_end_and_size_changes() {
        assert_eq!(suffix("bytes 3-6/7", 3, Some(7)), Some(7));
        for bad in [
            "bytes 2-6/7",
            "bytes 4-6/7",
            "bytes 3-4/7",
            "bytes 3-7/8",
            "bytes 3-9/*",
            "garbage",
        ] {
            assert_eq!(suffix(bad, 3, Some(7)), None);
        }
    }

    #[tokio::test]
    async fn resumes_a_cut_transfer_and_verifies_unframed_downloads_before_install() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let dir = std::env::temp_dir().join(format!("update-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&dir).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/file", listener.local_addr().unwrap());
        let fixture = tokio::spawn(async move {
            let mut requests = Vec::new();
            for reply in [
                "200 OK\r\nContent-Length: 7\r\n\r\nabc",
                "206 Partial Content\r\nContent-Range: bytes 3-6/7\r\nContent-Length: 4\r\n\r\ndefg",
                "200 OK\r\n\r\nabcdefg",
                "200 OK\r\n\r\ncorrupt",
                "200 OK\r\nContent-Length: 300000000\r\n\r\n",
            ] {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut bytes = Vec::new();
                while !bytes.ends_with(b"\r\n\r\n") && bytes.len() < 8192 {
                    bytes.push(stream.read_u8().await.unwrap());
                }
                requests.push(String::from_utf8(bytes).unwrap().to_ascii_lowercase());
                stream
                    .write_all(format!("HTTP/1.1 {reply}").as_bytes())
                    .await
                    .unwrap();
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            requests
        });
        let client = Client::builder()
            .timeout(Duration::from_secs(4))
            .no_proxy()
            .build()
            .unwrap();
        let apk = Asset {
            name: APK.into(),
            size: 7,
            digest: format!("{:x}", Sha256::digest(b"abcdefg")),
        };
        let other = format!("{url}-alternate");
        for expected in [
            Ok(()),
            Ok(()),
            Err(Failure::Checksum),
            Err(Failure::TooLarge),
        ] {
            let r = fetch_apk(
                &client,
                [&url, &other],
                &dir,
                &apk,
                &AtomicBool::new(false),
                &|_| {},
            )
            .await;
            assert_eq!(r, expected);
            assert_eq!(dir.join(READY).exists(), expected.is_ok());
            if expected.is_ok() {
                assert_eq!(fs::read(dir.join(READY)).unwrap(), b"abcdefg")
            }
            clean(&dir);
        }
        let requests = fixture.await.unwrap();
        assert!(requests[1].starts_with("get /file-alternate "));
        assert!(requests[1].contains("range: bytes=3-"));
        fs::remove_dir(dir).unwrap();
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
