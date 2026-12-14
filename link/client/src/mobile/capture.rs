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

#[derive(Default)]
enum Stage {
    #[default]
    Empty,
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
    requests: VecDeque<String>,
    drafts: VecDeque<(DraftKey, Attachment)>,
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
    pub(crate) fn active(&self) -> bool {
        !matches!(self.stage, Stage::Empty)
    }

    pub(super) fn generation(&self) -> u64 {
        self.id
    }

    pub(super) fn ready(&self) -> bool {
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
        self.stage = Stage::Opening;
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
        if let Some(file) = self.take_ready() {
            discard(&file.path);
        }
    }

    pub(crate) fn retain_devices(&mut self, allowed: impl Fn(&str) -> bool) {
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

    pub(crate) fn switch_draft(&mut self, from: Option<&DraftKey>, to: Option<&DraftKey>) {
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
        let text = self.inputs[5].clone();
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

fn menu_id() -> Id {
    Id::new("link-mobile-capture")
}

pub(super) fn dismiss(ctx: &Context) -> bool {
    ctx.data_mut(|d| {
        let present = d.get_temp::<DraftKey>(menu_id()).is_some();
        d.remove::<DraftKey>(menu_id());
        present
    })
}

fn tool_icon(ui: &Ui, center: Pos2, op: &str, color: Color32) {
    let mask = match op {
        "photo" => [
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

fn picker_content(ui: &mut Ui, en: bool) -> Option<&'static str> {
    let l = |a, b| tr(en, a, b);
    let mut choice = None;
    for row in [
        [
            ("photo", l("拍照", "Photo"), SKY),
            ("video", l("录像", "Video"), GOLD),
        ],
        [
            ("file", l("原文件", "File"), MINT),
            ("voice", l("录音", "Voice"), ROSE),
        ],
    ] {
        for ((kind, label, color), rect) in row.into_iter().zip(pair(space(ui, 68.))) {
            let (tap, pressed) = hit(ui, rect, ("attach", kind), label, true);
            panel(
                ui.painter(),
                rect.shrink2(vec2(pressed, 3. + pressed)),
                RAISED.lerp_to_gamma(color, 0.12 * pressed),
                Stroke::NONE,
            );
            tool_icon(ui, rect.center() - vec2(0., 10.), kind, color);
            center(ui, rect.translate(vec2(0., 14.)), label, 14., TEXT);
            if tap {
                choice = Some(kind);
            }
        }
    }
    ui.add_space(7.);
    body(
        ui,
        l(
            "每次发送一个原文件。模型只看视频中的 6 帧，不含音轨。录音以音频发送，不自动转文字。",
            "One original file per message. The model sees 6 video frames without audio. Voice clips are sent as audio, without transcription.",
        ),
        13.,
        SUB,
    );
    choice
}

impl Link {
    pub(super) fn attachment_button(&mut self, ui: &Ui, rect: Rect, en: bool) {
        let enabled = !self.capture.active() && self.send_pending.is_none();
        let (add, press) = hit(ui, rect, "attach", tr(en, "添加附件", "Attach"), enabled);
        let color = if enabled { MINT } else { SUB };
        panel(
            ui.painter(),
            rect.shrink2(vec2(press, 1. + press)),
            FACE.lerp_to_gamma(color, 0.06 + press * 0.15),
            Stroke::NONE,
        );
        if self.capture.active() {
            tool_icon(ui, rect.center(), "file", MINT);
        } else {
            center(ui, rect, "+", 25., color);
        }
        if add && let Some(key) = self.destination.clone() {
            if self.edit.as_ref().is_some_and(Editor::multiline) {
                self.commit_edit(None);
            }
            self.error.clear();
            ui.ctx().data_mut(|d| d.insert_temp(menu_id(), key));
            ui.ctx().request_repaint();
        }
    }

    pub(super) fn attachment_picker(&mut self, ui: &Ui, en: bool, enabled: bool) {
        let Some(key) = ui.ctx().data(|d| d.get_temp::<DraftKey>(menu_id())) else {
            return;
        };
        if !enabled || self.destination.as_ref() != Some(&key) || self.capture.active() {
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
                    section(ui, l("添加附件 · 48 MiB 以内", "Attach · up to 48 MiB"));
                    ScrollArea::vertical()
                        .id_salt("attachment-menu")
                        .max_height((r.height() - 146.).clamp(50., 340.))
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            choice = picker_content(ui, en);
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
        } else if let Some(kind) = choice {
            dismiss(ui.ctx());
            self.capture.start(kind);
            ui.ctx().request_repaint();
        }
    }

    pub(super) fn attachment_card(&mut self, ui: &Ui, rect: Rect, en: bool) {
        let l = |a, b| tr(en, a, b);
        let row = rect.shrink2(vec2(0., 3.));
        panel(ui.painter(), row, FACE, Stroke::new(1_f32, EDGE));
        let inner = row.shrink2(vec2(6., 3.));
        let [mut details, remove] = split(inner, if en { 65. } else { 49. });
        let op = if self.capture.ready() {
            l("移除", "Remove")
        } else {
            l("取消", "Cancel")
        };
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
                    tool_icon(ui, icon.center(), "voice", ROSE);
                } else if file.seconds == 0 {
                    let color = match ext.as_str() {
                        "PDF" => ROSE,
                        "DOC" | "DOCX" => SKY,
                        "ZIP" | "RAR" | "7Z" => GOLD,
                        _ => MINT,
                    };
                    panel(ui.painter(), icon, RAISED, Stroke::NONE);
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
                } else {
                    format!("{} KiB", file.size.div_ceil(1024))
                };
                let summary = if file.seconds > 0 {
                    format!("{}:{:02} · {size}", file.seconds / 60, file.seconds % 60)
                } else {
                    format!("{ext} · {size}")
                };
                line(ui, pos - vec2(0., 10.), width, &file.name, 14.5, TEXT);
                line(ui, pos + vec2(0., 11.), width, &summary, 12.5, SUB);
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
                    ROSE,
                );
                line(
                    ui,
                    left.left_center() + vec2(17., -10.),
                    left.width() - 17.,
                    l("正在录音", "Recording"),
                    13.,
                    ROSE,
                );
                line(
                    ui,
                    left.left_center() + vec2(17., 10.),
                    left.width() - 17.,
                    &format!("{}:{:02}", s / 60, s % 60),
                    16.,
                    TEXT,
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
            Stage::Opening | Stage::Finishing => {
                dots(ui, details.left_center() + vec2(14., 2.), MINT);
                line(
                    ui,
                    details.left_center() + vec2(33., 0.),
                    details.width() - 33.,
                    l("准备附件…", "Preparing…"),
                    14.,
                    SUB,
                );
            }
            Stage::Empty => {}
        }
    }
}
