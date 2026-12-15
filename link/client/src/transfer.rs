//! A single upload and at most four receiving workers. A file never passes
//! through the UI's JSON queue. Only chunks may retry, never the message.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha256};
#[cfg(any(target_os = "android", test))]
use std::io::Read;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU8, Ordering},
        mpsc,
    },
};
use transport::{Failure, post};

const CHUNK: usize = 240 * 1024;
const MAX: u64 = 48 * 1024 * 1024;
pub(super) fn random_id() -> Option<String> {
    let mut raw = [0; 16];
    getrandom::getrandom(&mut raw).ok()?;
    Some(format!("{:032x}", u128::from_le_bytes(raw)))
}
pub(super) fn valid(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    !name.trim().is_empty()
        && name.len() <= 255
        && !name.ends_with([' ', '.'])
        && !name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
        && !name
            .chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        && !matches!(
            stem.as_str(),
            "CON" | "PRN" | "NUL" | "AUX" | "CONIN$" | "CONOUT$"
        )
        && !["COM", "LPT"].iter().any(|p| {
            stem.strip_prefix(p)
                .is_some_and(|v| v.chars().count() == 1 && "123456789¹²³".contains(v))
        })
}
struct Channel {
    ctx: Context,
    token: String,
    client: network::Clients,
    cancel: Arc<AtomicBool>,
    progress: Arc<AtomicU8>,
}
impl Channel {
    async fn request(&self, b: &V) -> Option<V> {
        for i in 0..3 {
            if self.cancel.load(Ordering::Acquire) {
                return None;
            }
            match post(&self.client, &self.token, b).await {
                Ok(v) => return Some(v),
                Err(Failure::Limited(wait)) if i < 2 && wait <= 60 => {
                    tokio::time::sleep(Duration::from_secs(wait.max(1))).await
                }
                Err(Failure::Temporary) if i < 2 => {
                    tokio::time::sleep(Duration::from_millis(250 << i)).await
                }
                _ => return None,
            }
        }
        None
    }
    fn update(&self, n: u64, total: u64) {
        let percent = (n * 100 / total) as u8;
        if self.progress.swap(percent, Ordering::Relaxed) != percent {
            self.ctx.request_repaint();
        }
    }
    async fn discard(&self, mut id: V) {
        id["op"] = "discard".into();
        // Discard is best effort. The bounded relay TTL handles an unavailable peer.
        let _ = tokio::time::timeout(Duration::from_secs(1), post(&self.client, &self.token, &id))
            .await;
    }
}

struct Job<T> {
    stop: Arc<AtomicBool>,
    result: mpsc::Receiver<Option<T>>,
    #[cfg(any(target_os = "android", test))]
    progress: Arc<AtomicU8>,
}
impl<T> Drop for Job<T> {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}
impl<T: Send + 'static> Job<T> {
    fn spawn(
        ctx: &Context,
        token: &str,
        task: impl AsyncFnOnce(Channel) -> Option<T> + Send + 'static,
    ) -> Option<Self> {
        if token.is_empty() {
            return None;
        }
        let stop = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(AtomicU8::new(0));
        let (tx, result) = mpsc::sync_channel(1);
        let job = Self {
            stop: stop.clone(),
            result,
            #[cfg(any(target_os = "android", test))]
            progress: progress.clone(),
        };
        let token = token.to_owned();
        let ctx = ctx.clone();
        std::thread::Builder::new()
            .name("link-file".into())
            .spawn(move || {
                let run = || {
                    let rt = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .ok()?;
                    rt.block_on(async {
                        let client = network::Clients::new(|b| {
                            b.https_only(true)
                                .redirect(reqwest::redirect::Policy::none())
                                .retry(reqwest::retry::never())
                                .connect_timeout(Duration::from_secs(6))
                                .timeout(Duration::from_secs(18))
                        })
                        .ok()?;
                        task(Channel {
                            ctx: ctx.clone(),
                            client,
                            cancel: stop,
                            progress,
                            token,
                        })
                        .await
                    })
                };
                let _ = tx.send(run());
                ctx.request_repaint();
            })
            .ok()?;
        Some(job)
    }
    fn poll(&self) -> Option<Option<T>> {
        match self.result.try_recv() {
            Ok(v) => Some(v),
            Err(mpsc::TryRecvError::Disconnected) => Some(None),
            Err(mpsc::TryRecvError::Empty) => None,
        }
    }
}

/// Guard the private download, including any asynchronously derived video
/// sheet, until scope and turn are checked one final time on the host.
pub struct File {
    raw: PathBuf,
    path: String,
    accepted: bool,
}
impl File {
    pub fn path(&self) -> &str {
        &self.path
    }
    pub fn keep(mut self) {
        self.accepted = true;
    }
}
impl Drop for File {
    fn drop(&mut self) {
        if !self.accepted {
            if !self.path.is_empty() && Path::new(&self.path) != self.raw {
                let _ = fs::remove_file(&self.path);
            }
            let _ = fs::remove_file(&self.raw);
        }
    }
}
fn checked_chunk(reply: &V, total: u64, n: u64) -> Option<usize> {
    let len = (total.checked_sub(n)?).min(CHUNK as u64);
    (len > 0 && reply["offset"] == n + len && reply["complete"] == (n + len == total))
        .then_some(len as usize)
}
// Reserve room for the transfer id in a Windows filename component.
fn local_name(name: &str) -> String {
    if name.len() <= 222 {
        return name.into();
    }
    let suffix = name
        .rsplit_once('.')
        .map(|(_, s)| s)
        .filter(|s| s.len() <= 24);
    let n = 222 - suffix.map_or(0, |s| s.len() + 1);
    let mut result = name[..name.floor_char_boundary(n)]
        .trim_end_matches([' ', '.'])
        .to_owned();
    if let Some(ext) = suffix {
        result.push('.');
        result.push_str(ext);
    }
    result
}
type Prepare = fn(&Path) -> Option<PathBuf>;
async fn download(
    ch: &Channel,
    identity: &V,
    meta: &V,
    folder: PathBuf,
    prepare: Prepare,
) -> Option<File> {
    let total = meta["size"].as_u64().filter(|n| (1..=MAX).contains(n))?;
    let name = meta["name"].as_str().filter(|n| valid(n))?;
    if !folder.is_dir() {
        return None;
    }
    let path = folder.join(format!("{}-{}", random_id()?, local_name(name)));
    let mut out = fs::File::create_new(&path).ok()?;
    let mut file = File {
        raw: path,
        path: String::new(),
        accepted: false,
    };
    let mut hash = Sha256::new();
    let mut req = identity.clone();
    req["op"] = "download".into();
    let mut n = 0;
    while n < total {
        req["offset"] = n.into();
        let reply = ch.request(&req).await?;
        let len = checked_chunk(&reply, total, n)?;
        if reply["total"] != total {
            return None;
        }
        let data = reply["data"]
            .as_str()
            .filter(|v| v.len() <= CHUNK * 4 / 3)?;
        let bytes = STANDARD.decode(data).ok().filter(|v| v.len() == len)?;
        hash.update(&bytes);
        out.write_all(&bytes).ok()?;
        n += len as u64;
        ch.update(n, total);
    }
    drop(out);
    if meta["sha256"] != format!("{:x}", hash.finalize()) || ch.cancel.load(Ordering::Acquire) {
        return None;
    }
    file.path = prepare(&file.raw)?.to_str()?.to_owned();
    Some(file)
}
#[derive(Default)]
pub(super) struct Transfers {
    incoming: Vec<(V, Job<File>)>,
    #[cfg(any(target_os = "android", test))]
    outgoing: Option<Upload>,
}
impl Link {
    pub fn receive_attachment(
        &mut self,
        ctx: &Context,
        action: &V,
        destination: impl FnOnce() -> Option<PathBuf> + Send + 'static,
        prepare: Prepare,
    ) -> bool {
        if self.mobile
            || self.transfers.incoming.len() >= 4
            || action["action"]["kind"] != "message"
            || !self
                .watchers()
                .iter()
                .any(|w| w["id"] == action["source"] && w["pin"] == action["pin"])
        {
            return false;
        }
        let meta = action["action"]["attachment"].clone();
        let id = json!({"source":action["source"],"pin":action["pin"],"id":meta["id"]});
        let Some(job) = Job::spawn(
            ctx,
            txt(&self.session["token"]),
            async move |ch: Channel| {
                let file = if let Some(dir) = destination() {
                    download(&ch, &id, &meta, dir, prepare).await
                } else {
                    None
                };
                ch.discard(id).await;
                file
            },
        ) else {
            return false;
        };
        self.transfers.incoming.push((action.clone(), job));
        true
    }
    pub fn downloads(&mut self) -> Vec<(V, Option<File>)> {
        let mut ready = Vec::new();
        self.transfers.incoming.retain(|(a, job)| {
            if let Some(result) = job.poll() {
                ready.push((a.clone(), result));
                false
            } else {
                true
            }
        });
        ready
    }
}

#[cfg(any(target_os = "android", test))]
struct Upload {
    job: Job<()>,
    metadata: mpsc::Receiver<Option<V>>,
    // Dropping an uncommitted upload tells its worker to discard the relay
    // copy, including when cancellation races the last successful chunk.
    commit: Option<tokio::sync::oneshot::Sender<()>>,
    scope: V,
    turn: V,
    mode: SendMode,
    name: String,
    path: PathBuf,
    pin: String,
    submitted: Option<(String, Instant)>,
    receipt_timeout: Duration,
}
#[cfg(any(target_os = "android", test))]
impl Drop for Upload {
    fn drop(&mut self) {
        if !self.path.as_os_str().is_empty() {
            let _ = fs::remove_file(&self.path);
        }
    }
}

#[cfg(any(target_os = "android", test))]
async fn upload(ch: &Channel, identity: &V, path: &Path, name: &str) -> Option<V> {
    let mut src = fs::File::open(path).ok()?;
    let total = src.metadata().ok()?.len();
    if !(1..=MAX).contains(&total) {
        return None;
    }
    let mut n = 0;
    let mut buf = vec![0u8; CHUNK];
    let mut hash = Sha256::new();
    let mut req = identity.clone();
    req["op"] = "upload".into();
    req["total"] = total.into();
    while n < total {
        let len = CHUNK.min((total - n) as usize);
        src.read_exact(&mut buf[..len]).ok()?;
        hash.update(&buf[..len]);
        req["offset"] = n.into();
        req["data"] = STANDARD.encode(&buf[..len]).into();
        checked_chunk(&ch.request(&req).await?, total, n)?;
        n += len as u64;
        ch.update(n, total);
    }
    Some(
        json!({"id":identity["id"],"size":total,"name":name,"sha256":format!("{:x}",hash.finalize())}),
    )
}
#[cfg(any(target_os = "android", test))]
impl Link {
    fn upload_allowed(&self, mode: SendMode) -> bool {
        self.mobile
            && !self.binding_pin()
            && !self.pin.is_empty()
            && self.view["uploads"] == true
            && self.view["mobile"] != true
            && self.view["loading"] != true
            && self.view["unavailable"] != true
            && self.supports_send(mode)
            && self.has_control()
    }
    pub fn upload_percent(&self) -> Option<u8> {
        self.transfers
            .outgoing
            .as_ref()
            .filter(|u| u.commit.is_some() && self.pin == u.pin && self.pending_here())
            .map(|u| u.job.progress.load(Ordering::Relaxed))
    }
    // Preserve the outstanding message receipt after submission, but never
    // bring its file back to a device whose access has been revoked.
    pub(super) fn retain_attachment_devices(&mut self, allowed: impl Fn(&str) -> bool) {
        if !allowed(&self.target) {
            self.capture.clear();
        }
        if self
            .send_pending
            .as_ref()
            .is_some_and(|(key, _)| !allowed(&key.device))
        {
            self.abandon_upload();
        }
        self.capture.retain_devices(allowed);
    }

    pub(super) fn abandon_upload(&mut self) {
        self.delivery_unknown();
        self.stop_upload(false);
    }
    pub(super) fn cancel_upload(&mut self) -> bool {
        self.stop_upload(true)
    }
    fn stop_upload(&mut self, restore: bool) -> bool {
        if !self
            .transfers
            .outgoing
            .as_ref()
            .is_some_and(|u| u.commit.is_some())
        {
            return false;
        }
        let mut upload = self.transfers.outgoing.take().unwrap();
        upload.job.stop.store(true, Ordering::Release);
        if restore
            && self.pin == upload.pin
            && self.pending_here()
            && voice_note(&upload.name).is_none()
        {
            self.capture
                .restore(std::mem::take(&mut upload.path), upload.name.clone());
        }
        self.send_pending = None;
        true
    }
    pub(super) fn send_attachment(
        &mut self,
        ctx: &Context,
        text: &str,
        path: &Path,
        name: &str,
        mode: SendMode,
    ) -> bool {
        if !self.upload_allowed(mode)
            || self.transfers.outgoing.is_some()
            || self.send_pending.is_some()
            || text.len() > 16000
            || !valid(name)
            || path
                .parent()
                .and_then(Path::file_name)
                .and_then(|x| x.to_str())
                != Some("link-attachments")
        {
            return false;
        }
        let (Some(dest), Some(id)) = (self.destination.clone(), random_id()) else {
            return false;
        };
        let base = json!({"id":id,"device":self.target,"pin":self.pin});
        let src = path.to_owned();
        let label = name.to_owned();
        let (ready, metadata) = mpsc::sync_channel(1);
        let (commit, decision) = tokio::sync::oneshot::channel();
        let Some(job) = Job::spawn(
            ctx,
            txt(&self.session["token"]),
            async move |ch: Channel| {
                let result = upload(&ch, &base, &src, &label).await;
                let complete = result.is_some();
                let delivered = ready.send(result).is_ok();
                ch.ctx.request_repaint();
                if !complete || !delivered || decision.await.is_err() {
                    ch.discard(base).await;
                }
                Some(())
            },
        ) else {
            return false;
        };
        self.transfers.outgoing = Some(Upload {
            job,
            scope: self.view["scope"].clone(),
            turn: self.view["turn"].clone(),
            mode,
            metadata,
            commit: Some(commit),
            name: name.to_owned(),
            path: path.to_owned(),
            pin: self.pin.clone(),
            submitted: None,
            receipt_timeout: Duration::from_secs(120),
        });
        self.send_pending = Some((dest, text.to_owned()));
        self.queued = false;
        true
    }
    pub(super) fn poll_upload(&mut self, ctx: &Context) {
        let Some(upload) = self.transfers.outgoing.as_ref() else {
            return;
        };
        if let Some((_, sent)) = &upload.submitted {
            // The relay may be done while the PC is still pulling chunks.
            // Let the app sleep between polls, but guarantee an escape.
            let remaining = upload.receipt_timeout.saturating_sub(sent.elapsed());
            if !self.online || !self.has_control() || remaining.is_zero() {
                self.delivery_unknown();
            } else {
                ctx.request_repaint_after(remaining);
            }
            return;
        }
        let allowed = self.pending_here()
            && self.pin == upload.pin
            && self.view["scope"] == upload.scope
            && self.view["turn"] == upload.turn
            && self.upload_allowed(upload.mode);
        if allowed {
            match upload.metadata.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return,
                Ok(Some(meta)) if !txt(&meta["id"]).is_empty() => {
                    let id = txt(&meta["id"]).to_owned();
                    let (_, text) = self.send_pending.as_ref().unwrap();
                    let mut b = self.message_body(text, upload.mode);
                    let chunks = meta["size"]
                        .as_u64()
                        .unwrap_or_default()
                        .div_ceil(CHUNK as u64);
                    b["action"]["attachment"] = meta;
                    if self.send(ctx, b) {
                        let upload = self.transfers.outgoing.as_mut().unwrap();
                        // The receiver pulls sequentially. Give slow links room
                        // for two seconds per extra chunk within the relay TTL.
                        upload.receipt_timeout =
                            Duration::from_secs(120 + (2 * chunks.saturating_sub(1)).min(600));
                        upload.submitted = Some((id, Instant::now()));
                        ctx.request_repaint();
                        if let Some(commit) = upload.commit.take() {
                            let _ = commit.send(());
                        }
                        return;
                    }
                }
                _ => {}
            }
        }
        if self.cancel_upload() && self.online {
            self.error = "附件未发送 · Attachment not sent".into();
        }
    }
    pub(super) fn delivery_id(&self) -> Option<&str> {
        self.transfers
            .outgoing
            .as_ref()?
            .submitted
            .as_ref()
            .map(|(id, _)| id.as_str())
    }

    // Read before a draft-* subscription is remapped to its final thread id.
    // Neither changes in the transcript nor unrelated busy/turn events are proof.
    pub(super) fn upload_ack(&mut self, view: &V) {
        let ack = &view["uploadAck"];
        if let Some(id) = self.delivery_id()
            && ack["id"] == id
            && let Some(accepted) = ack["accepted"].as_bool()
            && self.pending_here()
            && self
                .transfers
                .outgoing
                .as_ref()
                .is_some_and(|u| u.pin == self.pin)
        {
            self.complete_delivery(Some(accepted));
        }
    }

    pub(super) fn delivery_unknown(&mut self) {
        self.complete_delivery(None);
    }

    pub(super) fn complete_delivery(&mut self, accepted: Option<bool>) {
        if self.delivery_id().is_none() {
            return;
        }
        let mut upload = self.transfers.outgoing.take().unwrap();
        self.queued = false;
        if self
            .confirm
            .as_ref()
            .is_some_and(|(_, b)| b["op"] == "leave_upload")
        {
            self.confirm = None;
        }
        let same = self.pending_here() && self.pin == upload.pin;
        self.confirm_mobile_echo(accepted);
        let pending = self.send_pending.take();
        if accepted == Some(false) {
            if same && self.has_control() && voice_note(&upload.name).is_none() {
                self.capture
                    .restore(std::mem::take(&mut upload.path), upload.name.clone());
            }
            self.error = "Attachment declined".into();
            return;
        }
        // A timeout or a lost response is ambiguous. Never reconstruct a
        // sendable file or automatically replay a message after that point.
        if same
            && let Some((_, text)) = pending
            && text == self.inputs[5]
        {
            self.inputs[5].clear();
        }
        if accepted == Some(true) {
            if same
                && self.has_control()
                && let Some(key) = self.destination.clone()
            {
                self.capture
                    .keep_upload(key, &mut upload.path, &upload.name);
            }
            self.error.clear();
        } else {
            self.error = "Attachment unconfirmed".into();
        }
    }

    pub(super) fn guard_delivery(&mut self, kind: &str, thread: &str) -> bool {
        let Some(id) = self
            .delivery_id()
            .or_else(|| self.text_receipt.as_ref().map(|p| p.id.as_str()))
        else {
            return false;
        };
        self.confirm = Some((
            String::new(),
            json!({"op":"leave_upload","id":id,"kind":kind,"thread":thread}),
        ));
        true
    }
}

#[cfg(test)]
impl Link {
    pub(super) fn expire_delivery(&mut self) {
        let (_, sent) = self
            .transfers
            .outgoing
            .as_mut()
            .unwrap()
            .submitted
            .as_mut()
            .unwrap();
        *sent -= Duration::from_secs(121);
    }

    // The UI tests drive the two halves of the upload handshake independently.
    pub(super) fn mock_upload(
        &mut self,
        path: PathBuf,
    ) -> (
        mpsc::SyncSender<Option<V>>,
        tokio::sync::oneshot::Receiver<()>,
    ) {
        self.mock_upload_mode(path, self.primary_send())
    }

    pub(super) fn mock_upload_mode(
        &mut self,
        path: PathBuf,
        mode: SendMode,
    ) -> (
        mpsc::SyncSender<Option<V>>,
        tokio::sync::oneshot::Receiver<()>,
    ) {
        let (ready, metadata) = mpsc::sync_channel(1);
        let (commit, decision) = tokio::sync::oneshot::channel();
        self.transfers.outgoing = Some(Upload {
            job: Job {
                stop: Arc::new(AtomicBool::new(false)),
                progress: Arc::new(AtomicU8::new(37)),
                result: mpsc::channel().1,
            },
            metadata,
            commit: Some(commit),
            scope: self.view["scope"].clone(),
            turn: self.view["turn"].clone(),
            mode,
            name: "paper.pdf".into(),
            path,
            pin: self.pin.clone(),
            submitted: None,
            receipt_timeout: Duration::from_secs(120),
        });
        self.send_pending = Some((self.destination.clone().unwrap(), self.inputs[5].clone()));
        (ready, decision)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn file_frames_and_names_are_bounded() {
        let shortened = local_name(&format!("{}.pdf", "报".repeat(83)));
        assert!(shortened.len() <= 222 && shortened.ends_with(".pdf") && valid(&shortened));
        for bad in [
            "",
            ".",
            "..",
            "../test.pdf",
            "x/y",
            "x:y",
            "CON",
            "nul.txt",
            "LPT1",
            "a\\b",
            "foo.",
            "\u{202e}exe.doc",
        ] {
            assert!(!valid(bad), "{bad}");
        }
        assert!(valid("数学 2027 解析.pdf"));
        let n = CHUNK as u64;
        assert_eq!(
            checked_chunk(&json!({"offset":n,"complete":false}), n + 1, 0),
            Some(CHUNK)
        );
        assert_eq!(
            checked_chunk(&json!({"offset":n+1,"complete":true}), n + 1, n),
            Some(1)
        );
        assert!(checked_chunk(&json!({"offset":n+2,"complete":true}), n + 1, n).is_none());
    }
}
