//! One staged attachment per remote draft. Native callbacks carry the operation
//! generation, never a conversation supplied by a remote peer.
use super::*;
use std::{
    collections::VecDeque,
    fs,
    path::{Path, PathBuf},
};

const MAX_BYTES: u64 = 48 << 20;
// The visible composer and parked drafts share this budget. No file copies.
const MAX_DRAFT_FILES: usize = 3;
const MAX_DRAFT_BYTES: u64 = 2 * MAX_BYTES;

struct Attachment {
    path: PathBuf,
    name: String,
    size: u64,
    seconds: u64,
    preview: Option<TextureHandle>,
}

// Own the private, complete file while a local prompt waits for a turn.
// Moving ownership avoids a second copy and keeps new drafts independent.
pub(super) struct QueuedFile(Option<Attachment>);

impl QueuedFile {
    pub(super) fn name(&self) -> &str {
        &self.0.as_ref().unwrap().name
    }
    pub(super) fn label(&self, en: bool) -> String {
        let file = self.0.as_ref().unwrap();
        if file.seconds > 0 {
            format!("{}  {}″", tr(en, "语音", "Voice"), file.seconds)
        } else {
            file.name.clone()
        }
    }
    pub(super) fn release_preview(&mut self) {
        if let Some(file) = &mut self.0 {
            file.preview = None;
        }
    }
    pub(super) fn token(&self) -> Option<&str> {
        let file = self.0.as_ref()?;
        if !fs::metadata(&file.path).is_ok_and(|m| m.is_file() && m.len() == file.size) {
            return None;
        }
        file.path.to_str()
    }
    pub(super) fn bytes(&self) -> u64 {
        self.0.as_ref().unwrap().size
    }
}

impl Drop for QueuedFile {
    fn drop(&mut self) {
        if let Some(file) = self.0.take() {
            discard(&file.path);
        }
    }
}

#[derive(Default)]
enum Stage {
    #[default]
    Empty,
    Picking,
    Opening,
    Recording(Instant),
    Finishing,
    Ready(Attachment),
}

#[derive(Default)]
pub(crate) struct Capture {
    id: u64,
    stage: Stage,
    playing: bool,
    pub(crate) voice: bool,
    hold: Option<f32>,
    released_note: Option<u64>,
    requests: VecDeque<String>,
    drafts: VecDeque<(DraftKey, Attachment)>,
    recent: Option<(DraftKey, String, Attachment)>,
    notes: VecDeque<(DraftKey, Attachment)>,
    live_notes: VecDeque<std::sync::Arc<crate::voice::Clip>>,
    replaying: Option<(u64, String)>,
}

fn local(path: &Path) -> bool {
    path.is_absolute()
        && path
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|p| p == "link-attachments")
        && path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|name| name.starts_with("link-"))
}

fn discard(path: &Path) {
    if local(path) {
        let _ = fs::remove_file(path);
    }
}

impl Capture {
    pub(super) fn park_files(&mut self, from: Option<&DraftKey>) -> Self {
        self.switch_draft(from, None);
        let mut parked = std::mem::take(&mut self.drafts);
        for (_, file) in &mut parked {
            file.preview = None;
        }
        let mut ready = Self::default();
        ready.id = self.id.wrapping_add(1);
        ready.drafts = parked;
        ready
    }

    pub(super) fn on_device(&mut self) {
        use std::sync::atomic::{AtomicU64, Ordering};
        // A late Android callback from another local session, or from Link,
        // must never attach a file to the currently visible draft.
        static SESSION: AtomicU64 = AtomicU64::new(1 << 48);
        self.id = SESSION.fetch_add(1 << 32, Ordering::Relaxed);
    }

    pub(super) fn ready_token(&self) -> Option<&str> {
        match &self.stage {
            Stage::Ready(file) => file.path.to_str(),
            _ => None,
        }
    }

    pub(super) fn take_released_note(&mut self) -> bool {
        self.released_note.take() == Some(self.id) && self.recorded()
    }
    pub(super) fn recorded(&self) -> bool {
        matches!(&self.stage, Stage::Ready(file) if file.seconds > 0)
    }

    fn stop_replay(&mut self) {
        if let Some((id, _)) = self.replaying.take() {
            self.requests.push_back(json!(["stop", id]).to_string());
        }
    }
    fn keep_note(&mut self, key: DraftKey, file: Attachment) {
        if file.seconds == 0 || file.seconds > 90 || file.size > 90 * 32000 + 44 {
            discard(&file.path);
            return;
        }
        // A small private replay shelf, independent of upload/draft ownership.
        self.notes.push_front((key, file));
        while self.notes.len() > 4 {
            if let Some((_, old)) = self.notes.pop_back() {
                if self.replaying.as_ref().is_some_and(|(_, n)| *n == old.name) {
                    self.stop_replay();
                }
                discard(&old.path);
            }
        }
    }
    pub(crate) fn keep_upload(&mut self, key: DraftKey, path: &mut PathBuf, name: &str) {
        if !local(path) || !path.extension().is_some_and(|e| e == "wav") {
            return;
        }
        let Some(seconds) = transcript::voice_note(name).filter(|s| *s > 0) else {
            return;
        };
        let Ok(meta) = fs::metadata(&*path) else {
            return;
        };
        if !meta.is_file() || meta.len() <= 44 {
            return;
        }
        self.keep_note(
            key,
            Attachment {
                path: std::mem::take(path),
                name: name.into(),
                size: meta.len(),
                seconds: u64::from(seconds),
                preview: None,
            },
        );
    }
    fn note(&self, key: &DraftKey, name: &str) -> Option<&Attachment> {
        if self.active() || self.voice {
            return None;
        }
        let name = transcript::attachment_label(name);
        self.recent
            .iter()
            .map(|(k, _, f)| (k, f))
            .chain(self.notes.iter().map(|(k, f)| (k, f)))
            .find_map(|(k, f)| (key == k && f.seconds > 0 && name == f.name).then_some(f))
    }
    pub(super) fn replay_state(&self, key: &DraftKey, name: &str) -> Option<bool> {
        let f = self.note(key, name)?;
        Some(self.replaying.as_ref().is_some_and(|(_, s)| *s == f.name))
    }
    pub(super) fn replay(&mut self, key: &DraftKey, name: &str) {
        let Some(playing) = self.replay_state(key, name) else {
            return;
        };
        self.stop_replay();
        if playing {
            return;
        }
        let Some(f) = self.note(key, name) else {
            return;
        };
        let (name, path) = (f.name.clone(), f.path.clone());
        // Never play a filesystem path supplied by a remote transcript.
        if !local(&path) {
            return;
        }
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1 << 61);
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.requests
            .push_back(json!(["play", id, path]).to_string());
        self.replaying = Some((id, name));
    }
    fn forget_recent(&mut self) {
        if let Some((_, _, file)) = self.recent.take() {
            discard(&file.path);
        }
    }

    pub(super) fn take_queued(&mut self) -> Option<QueuedFile> {
        if !self.ready() {
            return None;
        }
        Some(QueuedFile(Some(self.take_ready()?)))
    }
    pub(super) fn ready_size(&self) -> u64 {
        if let Stage::Ready(file) = &self.stage {
            file.size
        } else {
            0
        }
    }
    pub(super) fn restore_queued(&mut self, mut stored: QueuedFile) -> bool {
        if stored.token().is_none() || self.active() {
            return false;
        }
        self.id = self.id.wrapping_add(1);
        self.stage_file(stored.0.take().unwrap());
        true
    }
    pub(super) fn accepted(&mut self, src: DraftKey, turn: &str) {
        let file = self.take_ready();
        self.remember_accepted(src, turn, file);
    }
    pub(super) fn queued_accepted(&mut self, src: DraftKey, turn: &str, file: Option<QueuedFile>) {
        self.remember_accepted(
            src,
            turn,
            file.and_then(|mut f| {
                f.release_preview();
                f.0.take()
            }),
        );
    }
    fn remember_accepted(&mut self, src: DraftKey, turn: &str, file: Option<Attachment>) {
        if let Some((key, _, file)) = self.recent.take() {
            self.keep_note(key, file);
        }
        if let Some(file) = file {
            self.recent = Some((src, turn.to_owned(), file));
        }
    }

    pub(super) fn rewind(&mut self, src: &DraftKey, turn: &str) -> bool {
        if !self
            .recent
            .as_ref()
            .is_some_and(|(k, t, _)| k == src && t == turn)
        {
            return true;
        }
        if self.active() {
            // Keep the unsent draft first. Never silently overwrite its attachment.
            return false;
        }
        self.stop_replay();
        if let Some((_, _, file)) = self.recent.take() {
            if fs::metadata(&file.path).is_ok_and(|m| m.is_file() && m.len() == file.size) {
                self.id = self.id.wrapping_add(1);
                self.stage_file(file);
            } else {
                discard(&file.path);
                return false;
            }
        }
        true
    }
    // Waiting for a system picker or copying a local file does not use the
    // microphone. It can safely finish offline for this exact draft.
    pub(crate) fn can_wait_for_sync(&self) -> bool {
        matches!(self.stage, Stage::Picking | Stage::Ready(_))
    }

    pub(crate) fn active(&self) -> bool {
        !matches!(self.stage, Stage::Empty)
    }

    pub(super) fn generation(&self) -> u64 {
        self.id
    }

    pub(super) fn display_name(&self) -> Option<&str> {
        if let Stage::Ready(f) = &self.stage {
            Some(&f.name)
        } else {
            None
        }
    }
    pub(crate) fn ready(&self) -> bool {
        matches!(self.stage, Stage::Ready(_))
    }

    fn request(&mut self, op: &str) {
        self.requests.push_back(json!([op, self.id]).to_string());
    }

    fn start(&mut self, kind: &str) {
        if self.active() {
            return;
        }
        self.id = self.id.wrapping_add(1);
        self.stop_replay();
        self.stage = if kind == "voice" {
            Stage::Opening
        } else {
            Stage::Picking
        };
        self.request(kind);
    }

    // Native operations belong to one generation. Only a complete, private
    // file can be moved between the composer and a parked draft.
    fn take_ready(&mut self) -> Option<Attachment> {
        if !self.active() {
            return None;
        }
        self.request("cancel");
        self.id = self.id.wrapping_add(1);
        self.playing = false;
        match std::mem::take(&mut self.stage) {
            Stage::Ready(file) => Some(file),
            _ => None,
        }
    }

    pub(crate) fn clear(&mut self) {
        self.stop_replay();
        self.hold = None;
        if let Some(file) = self.take_ready() {
            discard(&file.path);
        }
    }

    pub(crate) fn retain_devices(&mut self, allowed: impl Fn(&str) -> bool) {
        if self.notes.iter().any(|(key, _)| !allowed(&key.device)) {
            self.stop_replay();
            self.notes.retain(|(key, file)| {
                if allowed(&key.device) {
                    true
                } else {
                    discard(&file.path);
                    false
                }
            });
        }
        self.drafts.retain(|(key, file)| {
            if allowed(&key.device) {
                true
            } else {
                discard(&file.path);
                false
            }
        });
    }

    fn stage_file(&mut self, file: Attachment) {
        let mut bytes = file.size + self.drafts.iter().map(|(_, f)| f.size).sum::<u64>();
        while self.drafts.len() >= MAX_DRAFT_FILES || bytes > MAX_DRAFT_BYTES {
            let Some((_, oldest)) = self.drafts.pop_back() else {
                break;
            };
            bytes -= oldest.size;
            discard(&oldest.path);
        }
        self.stage = Stage::Ready(file);
    }

    pub(super) fn rekey(&mut self, from: &DraftKey, to: DraftKey) -> bool {
        let Some((key, _)) = self.drafts.iter_mut().find(|(key, _)| key == from) else {
            return false;
        };
        *key = to;
        true
    }

    pub(super) fn parked(&self, device: &str, thread: &str) -> bool {
        self.drafts
            .iter()
            .any(|(k, _)| k.device == device && k.thread == thread)
    }
    pub(crate) fn switch_draft(&mut self, from: Option<&DraftKey>, to: Option<&DraftKey>) {
        self.stop_replay();
        self.voice = false;
        self.hold = None;
        if let Some(file) = self.take_ready() {
            if let Some(key) = from {
                self.drafts.push_front((key.clone(), file));
            } else {
                discard(&file.path);
            }
        }
        if let Some(key) = to
            && let Some(i) = self.drafts.iter().position(|(k, _)| k == key)
            && let Some((_, file)) = self.drafts.remove(i)
        {
            // Android can evict private cache files under storage pressure.
            if fs::metadata(&file.path).is_ok_and(|m| m.is_file() && m.len() == file.size) {
                self.id = self.id.wrapping_add(1);
                self.stage_file(file);
            } else {
                discard(&file.path);
            }
        }
    }

    // A failed upload returns the private file to the same draft only. The
    // caller rejects files from a previous account, device or thread.
    pub(crate) fn restore(&mut self, path: PathBuf, name: String) {
        if !local(&path) {
            return;
        }
        if matches!(&self.stage, Stage::Ready(f) if f.path == path) {
            return;
        }
        let size = fs::metadata(&path).map_or(0, |m| m.len());
        if self.active() || !(1..=MAX_BYTES).contains(&size) {
            discard(&path);
            return;
        }
        self.id = self.id.wrapping_add(1);
        let seconds = if path.extension().is_some_and(|ext| ext == "wav") {
            size.saturating_sub(44).div_ceil(32_000)
        } else {
            0
        };
        if self.id >= 1 << 48
            && let Some(clip) = path.to_str().and_then(crate::voice::Clip::register)
        {
            self.live_notes.push_front(clip);
            self.live_notes.truncate(4);
        }
        self.stage_file(Attachment {
            path,
            name,
            size,
            seconds,
            preview: None,
        });
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        if let Stage::Ready(file) = &self.stage {
            discard(&file.path);
        }
        self.forget_recent();
        self.retain_devices(|_| false);
    }
}

fn preview(ctx: &Context, value: &V) -> Option<TextureHandle> {
    let data = array(value);
    if data.len() != 64 * 64 {
        return None;
    }
    let pixels = data
        .iter()
        .map(|v| {
            let [a, r, g, b] = (v.as_i64().unwrap_or(0) as u32).to_be_bytes();
            Color32::from_rgba_unmultiplied(r, g, b, a)
        })
        .collect();
    Some(ctx.load_texture(
        "attachment-preview",
        ColorImage::new([64, 64], pixels),
        TextureOptions::LINEAR,
    ))
}

fn problem(code: &str, en: bool) -> &'static str {
    match code {
        "size" => tr(
            en,
            "文件超过 48 MiB，请选择更小的文件。",
            "Choose a file up to 48 MiB.",
        ),
        "name" => tr(
            en,
            "该文件名无法在电脑端使用。请重命名后重试。",
            "This name is incompatible with the desktop. Rename the file and try again.",
        ),
        "empty" => tr(
            en,
            "文件为空或录音太短，请重试。",
            "Empty file or voice clip too short. Try again.",
        ),
        "silent" => tr(
            en,
            "没有检测到声音，请检查麦克风后重录。",
            "No sound detected. Check your microphone and record again.",
        ),
        "permission" => tr(
            en,
            "请在系统设置中允许麦克风权限后重试。",
            "Allow microphone access in Android settings, then retry.",
        ),
        "interrupted" => tr(
            en,
            "录音因应用切至后台而取消。",
            "Recording cancelled when Link left the foreground.",
        ),
        "mic" => tr(
            en,
            "无法使用麦克风，请检查权限或设备占用。",
            "Microphone unavailable. Check permission and other apps.",
        ),
        "playerror" => tr(
            en,
            "无法试听录音，请重新录制。",
            "Playback failed. Try recording again.",
        ),
        "unavailable" => tr(
            en,
            "没有可用的相机或文件选择器。",
            "Camera or file picker unavailable.",
        ),
        _ => tr(
            en,
            "无法读取附件，请重试。",
            "Could not read the attachment. Please retry.",
        ),
    }
}

impl Link {
    pub fn take_capture_command(&mut self) -> Option<String> {
        self.capture.requests.pop_front()
    }

    pub fn capture_failed(&mut self, en: bool) {
        self.capture.clear();
        self.capture.requests.clear();
        self.error(problem("io", en));
    }

    pub fn capture_event(&mut self, ctx: &Context, event: &str, en: bool) {
        let Ok(v) = serde_json::from_str::<V>(event) else {
            self.capture_failed(en);
            return;
        };
        let capture = &mut self.capture;
        let state = txt(&v[1]);
        if capture
            .replaying
            .as_ref()
            .is_some_and(|(id, _)| v[0].as_u64() == Some(*id))
        {
            if matches!(state, "playerror" | "stopped") {
                capture.replaying = None;
                if state == "playerror" {
                    self.error(problem(state, en));
                }
                ctx.request_repaint();
            }
            return;
        }
        if !capture.active() || v[0].as_u64() != Some(capture.id) {
            if state == "ready" {
                discard(Path::new(txt(&v[2])));
            }
            return;
        }
        match state {
            "recording" if matches!(capture.stage, Stage::Opening) => {
                capture.stage = Stage::Recording(Instant::now());
            }
            "ready" if !capture.ready() => {
                let path = PathBuf::from(txt(&v[2]));
                let name = txt(&v[3]).to_owned();
                let size = v[4].as_u64().unwrap_or(0);
                if local(&path) && (1..=MAX_BYTES).contains(&size) && transfer::valid(&name) {
                    if v[6].as_u64().unwrap_or(0) > 0 {
                        if !matches!(capture.stage, Stage::Finishing) {
                            discard(&path);
                            capture.clear();
                            return;
                        }
                        if capture.id >= 1 << 48
                            && let Some(clip) =
                                crate::voice::Clip::register_with_mime(txt(&v[2]), Some(txt(&v[5])))
                        {
                            capture.live_notes.push_front(clip);
                            capture.live_notes.truncate(4);
                        }
                        capture.released_note = Some(capture.id);
                    } else if capture.id >= 1 << 48
                        && let Some(clip) =
                            crate::voice::Clip::register_with_mime(txt(&v[2]), Some(txt(&v[5])))
                    {
                        capture.live_notes.push_front(clip);
                        capture.live_notes.truncate(4);
                    }
                    capture.voice = false;
                    capture.hold = None;
                    capture.stage_file(Attachment {
                        path,
                        name,
                        size,
                        seconds: v[6].as_u64().unwrap_or(0),
                        preview: preview(ctx, &v[7]),
                    });
                } else {
                    discard(&path);
                    capture.clear();
                    let code = if size > MAX_BYTES {
                        "size"
                    } else if !transfer::valid(&name) {
                        "name"
                    } else {
                        "io"
                    };
                    self.error(problem(code, en));
                }
            }
            "playing" | "stopped" | "playerror" if capture.ready() => {
                capture.playing = state == "playing";
                if state == "playerror" {
                    self.error(problem(state, en));
                }
            }
            "cancel" | "error" => {
                capture.clear();
                if state == "error" {
                    self.error(problem(txt(&v[2]), en));
                }
            }
            _ => {}
        }
        ctx.request_repaint();
    }

    pub(super) fn send_file(&mut self, ctx: &Context, en: bool, mode: SendMode) {
        let Stage::Ready(file) = &self.capture.stage else {
            return;
        };
        let path = file.path.clone();
        let name = file.name.clone();
        let text = if file.seconds > 0 {
            String::new()
        } else {
            self.inputs[5].clone()
        };
        if self.send_attachment(ctx, &text, &path, &name, mode) {
            // Ownership now belongs to the upload worker, never unlink here.
            self.capture.request("cancel");
            self.capture.stage = Stage::Empty;
            self.capture.playing = false;
            self.error.clear();
        } else {
            self.error(if text.len() > 16_000 {
                tr(
                    en,
                    "消息过长。请缩短文字后重试。",
                    "Message is too long. Shorten the text and retry.",
                )
            } else {
                tr(
                    en,
                    "附件暂时无法发送，请重试。",
                    "Cannot send this attachment right now. Try again.",
                )
            });
        }
    }
}

#[derive(Clone)]
struct Menu {
    draft: DraftKey,
    camera: bool,
}

fn menu_id() -> Id {
    Id::new("link-mobile-capture")
}

pub(super) fn dismiss(ctx: &Context) -> bool {
    ctx.data_mut(|d| {
        let present = d.get_temp::<Menu>(menu_id()).is_some();
        d.remove::<Menu>(menu_id());
        present
    })
}

pub(super) fn tool_icon(ui: &Ui, center: Pos2, op: &str, color: Color32) {
    let mask = match op {
        "photo" | "camera" => [
            0x078, 0x0fc, 0x3ff, 0x201, 0x231, 0x249, 0x249, 0x231, 0x201, 0x3ff,
        ],
        "video" => [0, 0x3f0, 0x219, 0x21b, 0x21f, 0x21f, 0x21b, 0x219, 0x3f0, 0],
        "voice" => [
            0x078, 0x0cc, 0x0cc, 0x0cc, 0x2cd, 0x279, 0x102, 0x0fc, 0x030, 0x0fc,
        ],
        _ => [
            0x1f0, 0x118, 0x11c, 0x104, 0x17c, 0x104, 0x17c, 0x104, 0x104, 0x1fc,
        ],
    };
    for (y, row) in mask.into_iter().enumerate() {
        for x in 0..10 {
            if row & (1 << (9 - x)) != 0 {
                block(
                    ui.painter(),
                    center + vec2(2. * x as f32 - 10., 2. * y as f32 - 10.),
                    2.,
                    2.,
                    color,
                );
            }
        }
    }
}

fn picker_content(ui: &mut Ui, en: bool, camera: bool) -> Option<&'static str> {
    let l = |a, b| tr(en, a, b);
    let choices = if camera {
        [
            ("photo", l("拍照片", "Take photo"), palette(ui).sky),
            ("video", l("录视频", "Video"), palette(ui).gold),
        ]
    } else {
        [
            ("camera", l("拍照", "Photo"), palette(ui).sky),
            ("file", l("文件", "File"), palette(ui).mint),
        ]
    };
    let mut choice = None;
    for ((kind, label, color), rect) in choices.into_iter().zip(pair(space(ui, 80.))) {
        let (tap, pressed) = hit(ui, rect, ("attach", kind), label, true);
        panel(
            ui.painter(),
            rect.shrink2(vec2(pressed, 3. + pressed)),
            palette(ui)
                .raised
                .lerp_to_gamma(color, 0.07 + 0.1 * pressed),
            Stroke::new(1_f32, color.gamma_multiply(0.4)),
        );
        tool_icon(ui, rect.center() - vec2(0., 11.), kind, color);
        center(
            ui,
            rect.translate(vec2(0., 15.)),
            label,
            14.,
            palette(ui).text,
        );
        if tap {
            choice = Some(kind);
        }
    }
    choice
}

impl Link {
    pub(super) fn voice_toggle(&mut self, ui: &Ui, r: Rect, en: bool) {
        let keyboard = self.capture.voice;
        let enabled =
            !self.capture.active() && self.send_pending.is_none() && self.branch.is_none();
        let label = if keyboard {
            tr(en, "键盘", "Keyboard")
        } else {
            tr(en, "语音", "Voice")
        };
        let (tap, press) = hit(ui, r, ("voice-toggle", keyboard), label, enabled);
        let color = self.composer_color(true).unwrap_or(palette(ui).mint);
        if keyboard {
            paint(ui, Art::Keyboard, r.center(), 25., press);
        } else {
            tool_icon(
                ui,
                r.center(),
                "voice",
                if enabled { color } else { palette(ui).sub },
            );
        }
        if tap {
            self.commit_edit(None);
            self.capture.stop_replay();
            self.capture.voice = !keyboard;
            ui.ctx().request_repaint();
        }
    }

    pub(super) fn hold_voice(&mut self, ui: &Ui, r: Rect, en: bool) {
        let response = ui.interact(
            r,
            ui.id().with(("hold-voice", &self.target, &self.pin)),
            Sense::click_and_drag(),
        );
        let (pressed, down, released, pos, cancel) = ui.input(|i| {
            (
                i.pointer.primary_pressed(),
                i.pointer.primary_down(),
                i.pointer.primary_released(),
                i.pointer.interact_pos(),
                !i.focused
                    || i.events.iter().any(|e| {
                        matches!(
                            e,
                            egui::Event::Touch {
                                phase: TouchPhase::Cancel,
                                ..
                            }
                        )
                    }),
            )
        });
        if pressed
            && response.is_pointer_button_down_on()
            && !cancel
            && !self.capture.active()
            && let Some(p) = pos
        {
            self.error.clear();
            self.capture.hold = Some(p.y);
            self.capture.start("voice");
        }
        let mut abandon = false;
        if let Some(y) = self.capture.hold {
            abandon = cancel
                || pos
                    .is_none_or(|p| p.y < y - 42. || p.x < r.left() - 32. || p.x > r.right() + 32.);
            if cancel || !down {
                self.capture.hold = None;
                if released && !abandon && matches!(self.capture.stage, Stage::Recording(_)) {
                    self.capture.stage = Stage::Finishing;
                    self.capture.request("finish");
                } else {
                    self.capture.clear();
                }
                ui.ctx().request_repaint();
            }
        }
        let held = self.capture.hold.is_some();
        let color = if abandon {
            palette(ui).rose
        } else {
            self.composer_color(true).unwrap_or(palette(ui).mint)
        };
        panel(
            ui.painter(),
            r,
            palette(ui)
                .face
                .lerp_to_gamma(color, if held { 0.21 } else { 0.06 }),
            Stroke::new(1_f32, color),
        );
        let label = if abandon {
            tr(en, "松开取消", "Release to cancel")
        } else if held {
            tr(
                en,
                "松开发送 · 上滑取消",
                "Release to send · Slide up to cancel",
            )
        } else if self.capture.active() {
            tr(en, "处理中…", "Saving…")
        } else {
            tr(en, "按住说话", "Hold to talk")
        };
        center(
            ui,
            r.shrink(3.),
            label,
            15.,
            if held { color } else { palette(ui).text },
        );
        if let Stage::Recording(start) = self.capture.stage {
            let hint = format!(
                "{}  {}s",
                tr(en, "正在录音", "Recording"),
                start.elapsed().as_secs()
            );
            let badge = Rect::from_center_size(r.center_top() - vec2(0., 42.), vec2(192., 54.));
            panel(
                ui.painter(),
                badge,
                palette(ui).raised,
                Stroke::new(1_f32, color),
            );
            center(ui, badge.with_min_x(badge.left() + 44.), &hint, 15., color);
            let motion = ui.style().animation_time > 0.;
            let t = if motion {
                start.elapsed().as_secs_f32() * 7.
            } else {
                0.
            };
            for i in 0..7 {
                let h = 3. + 9. * (i as f32 * 1.37 + t).sin().abs();
                ui.painter().vline(
                    badge.left() + 14. + i as f32 * 5.,
                    badge.center().y - h..=badge.center().y + h,
                    Stroke::new(2.5_f32, color),
                );
            }
            ui.ctx()
                .request_repaint_after(Duration::from_millis(if motion { 40 } else { 250 }));
        }
    }

    pub(super) fn attachment_button(&mut self, ui: &Ui, rect: Rect, en: bool) {
        let enabled =
            !self.capture.active() && self.send_pending.is_none() && self.branch.is_none();
        let (add, press) = hit(ui, rect, "attach", tr(en, "添加附件", "Attach"), enabled);
        let color = if enabled {
            palette(ui).mint
        } else {
            palette(ui).sub
        };
        panel(
            ui.painter(),
            rect.shrink2(vec2(press, 1. + press)),
            color.gamma_multiply(press * 0.15),
            Stroke::NONE,
        );
        if self.capture.active() {
            tool_icon(ui, rect.center(), "file", palette(ui).mint);
        } else {
            center(ui, rect, "+", 25., color);
        }
        if add && let Some(key) = self.destination.clone() {
            if self.edit.as_ref().is_some_and(Editor::multiline) {
                self.commit_edit(None);
            }
            self.error.clear();
            ui.ctx().data_mut(|d| {
                d.insert_temp(
                    menu_id(),
                    Menu {
                        draft: key,
                        camera: false,
                    },
                )
            });
            ui.ctx().request_repaint();
        }
    }

    pub(super) fn attachment_picker(&mut self, ui: &Ui, en: bool, enabled: bool) {
        let Some(key) = ui.ctx().data(|d| d.get_temp::<Menu>(menu_id())) else {
            return;
        };
        if !enabled || self.destination.as_ref() != Some(&key.draft) || self.capture.active() {
            dismiss(ui.ctx());
            return;
        }
        let r = ui.available_rect_before_wrap();
        let l = |a, b| tr(en, a, b);
        let mut choice = None;
        let response = Modal::new(menu_id())
            .backdrop_color(Color32::from_black_alpha(185))
            .frame(Frame::NONE)
            .show(ui.ctx(), |ui| {
                ui.set_width((r.width() - 16.).clamp(190., 390.));
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                panel_group(ui, |ui| {
                    section(
                        ui,
                        if key.camera {
                            l("拍摄", "Camera")
                        } else {
                            l("添加附件 · 48 MiB 以内", "Attach · up to 48 MiB")
                        },
                    );
                    ScrollArea::vertical()
                        .id_salt("attachment-menu")
                        .max_height((r.height() - 146.).clamp(50., 340.))
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            choice = picker_content(ui, en, key.camera);
                        });
                    ui.add_space(8.);
                    let cancel = space(ui, 48.);
                    if action(
                        ui,
                        cancel,
                        "cancel",
                        l("取消", "Cancel"),
                        Tone::Subtle,
                        true,
                    ) {
                        dismiss(ui.ctx());
                    }
                });
            });
        if response.should_close() {
            dismiss(ui.ctx());
        } else if choice == Some("camera") {
            ui.ctx().data_mut(|d| {
                d.insert_temp(
                    menu_id(),
                    Menu {
                        camera: true,
                        ..key
                    },
                )
            });
            ui.ctx().request_repaint();
        } else if let Some(kind) = choice {
            self.capture.voice = false;
            dismiss(ui.ctx());
            self.capture.start(kind);
            ui.ctx().request_repaint();
        }
    }

    pub(super) fn attachment_card(&mut self, ui: &Ui, rect: Rect, en: bool) {
        let l = |a, b| tr(en, a, b);
        let row = rect.shrink2(vec2(0., 3.));
        panel(
            ui.painter(),
            row,
            palette(ui).face,
            Stroke::new(1_f32, palette(ui).edge),
        );
        let inner = row.shrink2(vec2(6., 3.));
        let op = if self.capture.ready() {
            l("移除", "Remove")
        } else {
            l("取消", "Cancel")
        };
        let measured = ui.painter().layout_no_wrap(
            op.to_owned(),
            FontId::proportional(15.5),
            palette(ui).rose,
        );
        let [mut details, remove] = split(inner, (measured.size().x.ceil() + 16.).clamp(49., 84.));
        if action(
            ui,
            remove,
            ("discard", self.capture.id),
            op,
            Tone::Danger,
            true,
        ) {
            self.capture.clear();
            ui.ctx().request_repaint();
            return;
        }
        match &self.capture.stage {
            Stage::Ready(file) => {
                if file.seconds > 0 {
                    let [left, play] = split(details, 51.);
                    details = left;
                    let label = if self.capture.playing {
                        l("停止", "Stop")
                    } else {
                        l("试听", "Play")
                    };
                    if action(
                        ui,
                        play,
                        ("listen", self.capture.id),
                        label,
                        Tone::Subtle,
                        true,
                    ) {
                        let op = if self.capture.playing { "stop" } else { "play" };
                        self.capture
                            .requests
                            .push_back(json!([op, self.capture.id, file.path]).to_string());
                    }
                }
                let icon =
                    Rect::from_center_size(details.left_center() + vec2(21., 0.), vec2(42., 42.));
                let ext = Path::new(&file.name)
                    .extension()
                    .and_then(|s| s.to_str())
                    .filter(|s| !s.is_empty() && s.len() <= 6)
                    .unwrap_or("FILE")
                    .to_ascii_uppercase();
                if let Some(tex) = &file.preview {
                    ui.painter().image(
                        tex.id(),
                        icon,
                        Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                        Color32::WHITE,
                    );
                } else if file.seconds > 0 && details.width() > 141. {
                    tool_icon(ui, icon.center(), "voice", palette(ui).rose);
                } else if file.seconds == 0 {
                    let color = match ext.as_str() {
                        "PDF" => palette(ui).rose,
                        "DOC" | "DOCX" => palette(ui).sky,
                        "ZIP" | "RAR" | "7Z" => palette(ui).gold,
                        _ => palette(ui).mint,
                    };
                    panel(ui.painter(), icon, palette(ui).raised, Stroke::NONE);
                    block(ui.painter(), icon.min + vec2(5., 0.), 32., 3., color);
                    center(ui, icon, &ext, 11.5, color);
                }
                let shift = if file.seconds > 0 && details.width() <= 141. {
                    2.
                } else {
                    49.
                };
                let pos = details.left_center() + vec2(shift, 0.);
                let width = details.width() - shift;
                let size = if file.size >= 1 << 20 {
                    format!("{:.1} MiB", file.size as f64 / 1048576.)
                } else if file.size >= 1024 {
                    format!("{} KiB", file.size.div_ceil(1024))
                } else {
                    format!("{} B", file.size)
                };
                let summary = if file.seconds > 0 {
                    format!("{}:{:02} · {size}", file.seconds / 60, file.seconds % 60)
                } else {
                    format!("{ext} · {size}")
                };
                line(
                    ui,
                    pos - vec2(0., 10.),
                    width,
                    if file.seconds > 0 {
                        tr(en, "语音消息", "Voice note")
                    } else {
                        &file.name
                    },
                    14.5,
                    palette(ui).text,
                );
                line(
                    ui,
                    pos + vec2(0., 11.),
                    width,
                    &summary,
                    12.5,
                    palette(ui).sub,
                );
            }
            Stage::Recording(start) => {
                let [left, finish] = split(details, 62.);
                let s = start.elapsed().as_secs();
                ui.ctx().request_repaint_after(Duration::from_millis(250));
                block(
                    ui.painter(),
                    left.left_center() + vec2(2., -4.),
                    8.,
                    8.,
                    palette(ui).rose,
                );
                line(
                    ui,
                    left.left_center() + vec2(17., -10.),
                    left.width() - 17.,
                    l("正在录音", "Recording"),
                    13.,
                    palette(ui).rose,
                );
                line(
                    ui,
                    left.left_center() + vec2(17., 10.),
                    left.width() - 17.,
                    &format!("{}:{:02}", s / 60, s % 60),
                    16.,
                    palette(ui).text,
                );
                if action(
                    ui,
                    finish,
                    ("finish", self.capture.id),
                    l("完成", "Done"),
                    Tone::Solid,
                    true,
                ) {
                    self.capture.stage = Stage::Finishing;
                    self.capture.request("finish");
                }
            }
            Stage::Opening | Stage::Picking | Stage::Finishing => {
                dots(ui, details.left_center() + vec2(14., 2.), palette(ui).mint);
                line(
                    ui,
                    details.left_center() + vec2(33., 0.),
                    details.width() - 33.,
                    l("准备附件…", "Preparing…"),
                    14.,
                    palette(ui).sub,
                );
            }
            Stage::Empty => {}
        }
    }
}

impl Link {
    pub(crate) fn forget_mobile_chat(&mut self, id: &str) {
        if id.is_empty() {
            return;
        }
        let target = &self.target;
        let matches = |k: &DraftKey| k.device == *target && k.thread == id;
        self.drafts.retain(|(k, _)| !matches(k));
        let cap = &mut self.capture;
        for files in [&mut cap.drafts, &mut cap.notes] {
            files.retain(|(key, file)| {
                if matches(key) {
                    discard(&file.path);
                    false
                } else {
                    true
                }
            });
        }
        if cap.recent.as_ref().is_some_and(|(k, _, _)| matches(k))
            && let Some((_, _, file)) = cap.recent.take()
        {
            discard(&file.path);
        }
        if self.pin == id {
            cap.clear();
            self.inputs[5].clear();
            self.destination = None;
            self.commit_edit(None);
        }
    }
}
