//! File selection and decoding stay separate from RPC. Never interpret arbitrary
//! text in a model response as a trusted path or fetch a remote image.
pub(crate) mod workspace;
use anyhow::{Context as _, Result, ensure};
use eframe::egui::{self, ColorImage, TextureHandle};
use image::{DynamicImage, ImageReader};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};
use tokio::sync::mpsc;
use windows::{
    Foundation::TimeSpan,
    Media::Editing::{MediaClip, MediaComposition, VideoFramePrecision},
    Storage::{StorageFile, Streams::DataReader},
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
    core::HSTRING,
};

pub const TYPES: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "bmp", "mp4", "m4v", "mov", "mkv", "avi", "webm", "wmv",
    "wav", "mp3", "m4a", "ogg", "flac",
];
pub const MAX_ATTACHMENTS: usize = 16;
const MAX: u64 = 48 * 1024 * 1024;
const MAX_TEXTURES: usize = 40;
static DECODE: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);

pub fn image_source(item: &serde_json::Value, cwd: &str) -> Option<String> {
    let path = item["savedPath"].as_str().or_else(|| item["path"].as_str());
    if let Some(p) = path.filter(|v| {
        !v.is_empty()
            && Path::new(v).is_absolute()
            && !v.starts_with(r"\\")
            && !v.starts_with("//")
            && !video(v)
            && !audio(v)
    }) {
        return Some(p.into());
    }
    let url = item["result"].as_str().or_else(|| {
        item["url"]
            .as_str()
            .filter(|url| url.starts_with("data:image/"))
    })?;
    embedded_image(url, cwd)
}

// Extract only protocol-defined image fields. Never follow URLs or paths in
// tool text, and never send a megabyte of base64 through the text layouter.
pub fn tool_images(result: &mut serde_json::Value, paths: &mut Vec<String>, cwd: &str) {
    let items = if result.is_array() {
        result.as_array_mut()
    } else if result.get("content").is_some() {
        result["content"].as_array_mut()
    } else {
        result.get_mut("contents").and_then(|v| v.as_array_mut())
    };
    for part in items.into_iter().flatten() {
        let key = if part["type"] == "image" {
            "data"
        } else if part["type"] == "inputImage" {
            "imageUrl"
        } else if part["mimeType"]
            .as_str()
            .is_some_and(|m| m.starts_with("image/"))
        {
            "blob"
        } else {
            continue;
        };
        if let Some(url) = part[key].as_str() {
            if paths.len() < 12
                && let Some(file) = embedded_image(url, cwd)
            {
                paths.push(file);
                part[key] = serde_json::json!("[image]");
            } else if url.len() > 4096 {
                part[key] = serde_json::json!("[image omitted]");
            }
        }
    }
}
fn embedded_image(url: &str, cwd: &str) -> Option<String> {
    let data = if url.starts_with("data:image/") {
        url.split_once(";base64,")?.1
    } else {
        url
    };
    if data.is_empty() || data.len() > MAX as usize {
        return None;
    }
    use sha2::{Digest, Sha256};
    let kind = match data.as_bytes().get(..4)? {
        b"iVBO" => "png",
        b"/9j/" => "jpg",
        b"UklG" => "webp",
        b"R0lG" => "gif",
        bytes if bytes.starts_with(b"Qk") => "bmp",
        _ => return None,
    };
    let digest = Sha256::digest(data.as_bytes());
    let dir = workspace::folder(cwd).ok()?;
    let dest = dir.join(format!("output-{digest:x}.{kind}"));
    let output = dest.display().to_string();
    let data = data.to_owned();
    // The visible entry can arrive before the write completes.
    let decode = move || -> Result<()> {
        use base64::Engine as _;
        if workspace::existing(&dest) {
            return Ok(());
        }
        let raw = base64::engine::general_purpose::STANDARD.decode(data)?;
        ensure!(image::guess_format(&raw).is_ok());
        workspace::prepare(&dir)?;
        let mut f = tempfile::NamedTempFile::new_in(dir)?;
        std::io::Write::write_all(&mut f, &raw)?;
        if let Err(e) = f.persist_noclobber(&dest)
            && !workspace::existing(&dest)
        {
            return Err(e.into());
        }
        Ok(())
    };
    if let Ok(rt) = tokio::runtime::Handle::try_current() {
        rt.spawn_blocking(decode);
    } else {
        decode().ok()?
    }
    Some(output)
}
pub fn ext(path: &str) -> String {
    Path::new(path)
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
}
pub fn video(path: &str) -> bool {
    matches!(
        ext(path).as_str(),
        "mp4" | "m4v" | "mov" | "mkv" | "avi" | "webm" | "wmv"
    )
}
pub fn audio(path: &str) -> bool {
    matches!(ext(path).as_str(), "wav" | "mp3" | "m4a" | "ogg" | "flac")
}
/// Documents and unsupported formats are local path references. Never ask
/// the image decoder or audio codec to open them.
pub fn file(path: &str) -> bool {
    !TYPES.contains(&ext(path).as_str())
}

/// Only recognise literal drive paths in user history, never network shares,
/// URLs, device namespaces or the contents of an assistant response. This
/// check is syntactic and doesn't stat files or resolve links.
pub fn local_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() > 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/')
        && !path[2..].contains(['"', ':'])
        && !path.chars().any(char::is_control)
}

// Keep a single editable text input for the queue and the engine's existing
// @"path" syntax. File-only messages also require a non-empty text part.
pub fn with_files(text: &str, paths: &[String]) -> String {
    let mut body = text.to_owned();
    for path in paths.iter().filter(|p| file(p)) {
        if !body.is_empty() {
            body.push('\n');
        }
        body.push_str("@\"");
        body.push_str(path);
        body.push('"');
    }
    body
}

pub fn user_text(text: &serde_json::Value, media: &mut Vec<String>) -> String {
    split_user_text(text.as_str().unwrap_or_default(), media).to_owned()
}

pub fn split_user_text<'a>(mut body: &'a str, media: &mut Vec<String>) -> &'a str {
    let first = media.len();
    // Only consume the exact trailing lines emitted by with_files. Normal
    // inline mentions and examples embedded in prose stay editable text.
    while !body.is_empty() && media.len() < MAX_ATTACHMENTS {
        let (head, tail) = body.rsplit_once('\n').unwrap_or(("", body));
        let Some(path) = tail
            .trim_end()
            .strip_prefix("@\"")
            .and_then(|s| s.strip_suffix('"'))
        else {
            break;
        };
        if !local_path(path) || !file(path) {
            break;
        }
        media.push(path.to_owned());
        body = head;
    }
    media[first..].reverse();
    body
}
fn temp(dir: &Path, name: &str, kind: &str) -> PathBuf {
    dir.join(format!("{name}-{}.{kind}", uuid::Uuid::new_v4().simple()))
}
fn save_image(img: &DynamicImage, dest: &Path, format: image::ImageFormat) -> Result<()> {
    let dir = dest.parent().context("Invalid image destination")?;
    workspace::prepare(dir)?;
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    img.write_to(&mut file, format)?;
    file.persist_noclobber(dest)?;
    Ok(())
}

pub(crate) fn video_sheet(
    path: &str,
    destination: Option<&Path>,
) -> Result<(DynamicImage, String)> {
    video_sheet_while_open(path, destination, &|| false)
}
fn video_sheet_while_open(
    path: &str,
    destination: Option<&Path>,
    cancelled: &impl Fn() -> bool,
) -> Result<(DynamicImage, String)> {
    let full = destination.is_none();
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { RoUninitialize() }
        }
    }
    // Blocking pool threads may be reused. Balance each successful initialization.
    unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
    let _apartment = Apartment;
    let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path))?.join()?;
    let clip = MediaClip::CreateFromFileAsync(&file)?.join()?;
    let duration = clip.OriginalDuration()?.Duration;
    let props = clip.GetVideoEncodingProperties()?;
    let (w, h) = (props.Width()?, props.Height()?);
    ensure!(duration > 0 && w > 0 && h > 0);
    let scale = (640. / w as f64).min(540. / h as f64).min(1.);
    let (w, h) = (
        ((w as f64 * scale) as u32).max(1),
        ((h as f64 * scale) as u32).max(1),
    );
    let cols = if w > h { 2 } else { 3 };
    let composition = MediaComposition::new()?;
    composition.Clips()?.Append(&clip)?;
    let mut sheet = image::RgbImage::new((w + 2) * cols - 2, (h + 2) * (6 / cols) - 2);
    for i in 0..6u32 {
        ensure!(!cancelled());
        let time = TimeSpan {
            Duration: (duration / 12) * i64::from(i * 2 + 1),
        };
        let stream = composition
            .GetThumbnailAsync(time, w as i32, h as i32, VideoFramePrecision::NearestFrame)?
            .join()?;
        ensure!(stream.Size()? <= 8 * 1024 * 1024);
        let len = stream.Size()? as u32;
        let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
        ensure!(reader.LoadAsync(len)?.join()? == len);
        let mut bytes = vec![0u8; len as usize];
        reader.ReadBytes(&mut bytes)?;
        let image = image::load_from_memory(&bytes)?.to_rgb8();
        image::imageops::replace(
            &mut sheet,
            &image,
            i64::from(i % cols * (w + 2)),
            i64::from(i / cols * (h + 2)),
        );
    }
    let image = DynamicImage::ImageRgb8(sheet);
    if full {
        // An in-chat file link only needs the preview, not a new attachment.
        return Ok((image, path.to_owned()));
    }
    ensure!(!cancelled());
    let dest = temp(
        destination.context("Missing video destination")?,
        "frames",
        "jpg",
    );
    save_image(&image, &dest, image::ImageFormat::Jpeg)?;
    // Keep one clear cover in the composer. The full contact sheet remains
    // the file used for zoom, export and the actual multimodal request.
    Ok((image.crop_imm(0, 0, w, h), dest.display().to_string()))
}
pub(crate) fn read(path: &str) -> Result<DynamicImage> {
    read_image(path, None)
}

fn read_image(path: &str, rgba_limit: Option<u64>) -> Result<DynamicImage> {
    let p = Path::new(path);
    ensure!(
        p.is_absolute() && !path.starts_with(r"\\") && !path.starts_with("//"),
        "Local paths only"
    );
    let mut r = ImageReader::open(p)?.with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(192 * 1024 * 1024);
    r.limits(limits);
    let mut d = r.into_decoder()?;
    use image::ImageDecoder;
    ensure!(d.total_bytes() <= 192 * 1024 * 1024);
    if let Some(limit) = rgba_limit {
        let (w, h) = d.dimensions();
        ensure!(
            u64::from(w) * u64::from(h) * 4 <= limit,
            "Decoded image exceeds clipboard limit"
        );
    }
    let orientation = d.orientation()?;
    let mut img = DynamicImage::from_decoder(d)?;
    img.apply_orientation(orientation);
    Ok(img)
}
/// Recover the original oriented pixels. Clipboard content must never be
/// taken from the (premultiplied, downscaled) GPU texture.
fn clipboard_pixels(path: &str) -> Result<arboard::ImageData<'static>> {
    ensure!(local_path(path), "Local paths only");
    ensure!(
        std::fs::metadata(path)?.len() <= MAX,
        "Image exceeds 48 MiB"
    );
    let data = read_image(path, Some(160 * 1024 * 1024))?.into_rgba8();
    Ok(arboard::ImageData {
        width: data.width() as usize,
        height: data.height() as usize,
        bytes: data.into_raw().into(),
    })
}

pub(crate) fn copy_image(path: &str) -> Result<()> {
    let data = clipboard_pixels(path)?;
    arboard::Clipboard::new()?.set_image(data)?;
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ImageAction {
    Preview,
    Copy,
    Save,
    CopyPath,
    Reveal,
}

pub struct Decoded {
    pixels: ColorImage,
    source: String,
    dimensions: (u32, u32),
}
fn decode(
    path: &str,
    clip: Option<arboard::ImageData<'static>>,
    large: bool,
    workspace: &str,
    cancelled: &impl Fn() -> bool,
) -> Result<Decoded> {
    // A clipboard payload is the only copy until save() succeeds.
    ensure!(clip.is_some() || !cancelled());
    let (img, source) = if let Some(clip) = clip {
        let img = image::RgbaImage::from_raw(
            clip.width.try_into()?,
            clip.height.try_into()?,
            clip.bytes.into_owned(),
        )
        .context("Invalid clipboard image")?;
        let img = DynamicImage::ImageRgba8(img);
        save_image(&img, Path::new(path), image::ImageFormat::Png)?;
        (img, path.to_owned())
    } else if video(path) {
        let dir = (!large).then(|| workspace::folder(workspace)).transpose()?;
        video_sheet_while_open(path, dir.as_deref(), cancelled)?
    } else {
        if Path::new(path)
            .file_name()
            .is_some_and(|v| v.to_string_lossy().starts_with("output-"))
        {
            for _ in 0..50 {
                ensure!(!cancelled());
                if Path::new(path).exists() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
        ensure!(
            std::fs::metadata(path)?.len() <= MAX,
            "Image exceeds 48 MiB"
        );
        (read(path)?, path.to_owned())
    };
    ensure!(!cancelled());
    let dimensions = (img.width(), img.height());
    let limit = if large { 2048 } else { 480 };
    let rgba = if dimensions.0.max(dimensions.1) > limit {
        img.thumbnail(limit, limit).to_rgba8()
    } else {
        img.into_rgba8()
    };
    let pixels = ColorImage::from_rgba_unmultiplied(
        [rgba.width() as usize, rgba.height() as usize],
        rgba.as_raw(),
    );
    Ok(Decoded {
        pixels,
        source,
        dimensions,
    })
}
pub struct Loading {
    rx: mpsc::Receiver<Result<Decoded>>,
    clipboard: bool,
}

impl Loading {
    fn pending(&self) -> bool {
        self.rx.is_empty() && !self.rx.is_closed()
    }
}

pub enum Preview {
    Loading(Loading),
    Ready {
        texture: TextureHandle,
        source: String,
        dimensions: (u32, u32),
    },
    Failed(String),
}
#[derive(Default)]
pub struct Media {
    items: HashMap<String, (u64, Preview)>,
    serial: u64,
    frame: Option<u64>,
    visible_after: u64,
    protected: Vec<String>,
    project: String,
    full: Option<Preview>,
    pub expanded: Option<String>,
    pub(crate) image_action: Option<(ImageAction, String)>,
    large: Option<(String, Preview)>,
}
fn launch(
    ctx: &egui::Context,
    path: String,
    clip: Option<arboard::ImageData<'static>>,
    large: bool,
    cwd: &str,
) -> Preview {
    let project = if !large && video(&path) {
        cwd.to_owned()
    } else {
        String::new()
    };
    let (tx, rx) = mpsc::channel(1);
    let clipboard = clip.is_some();
    let ctx = ctx.clone();
    tokio::spawn(async move {
        // Do not let evicted work queue behind the two active decoders.
        let permit = tokio::select! {
            biased;
            _ = tx.closed(), if !clipboard => return,
            permit = DECODE.acquire() => permit,
        };
        let Ok(permit) = permit else { return };
        let watch = tx.clone();
        let result = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            decode(&path, clip, large, &project, &|| watch.is_closed())
        })
        .await;
        if tx
            .try_send(result.unwrap_or_else(|e| Err(e.into())))
            .is_ok()
        {
            ctx.request_repaint();
        }
    });
    Preview::Loading(Loading { rx, clipboard })
}
fn poll(ctx: &egui::Context, value: &mut Preview) {
    if let Preview::Loading(job) = value {
        *value = match job.rx.try_recv() {
            Ok(Ok(d)) => Preview::Ready {
                texture: ctx.load_texture("attachment", d.pixels, egui::TextureOptions::LINEAR),
                source: d.source,
                dimensions: d.dimensions,
            },
            Ok(Err(e)) => Preview::Failed(e.to_string()),
            Err(mpsc::error::TryRecvError::Disconnected) => {
                Preview::Failed("Decoder closed".into())
            }
            Err(mpsc::error::TryRecvError::Empty) => return,
        };
    }
}
impl Media {
    #[cfg(feature = "ui-smoke")]
    pub fn pending(&self) -> bool {
        self.items
            .values()
            .any(|(_, v)| matches!(v, Preview::Loading(job) if job.pending()))
    }
    // The engine echoes the sheet path for a video. Recover the original
    // label and cached cover without decoding or exporting the clip again.
    pub fn original<'a>(&'a self, path: &'a str) -> &'a str {
        if crate::theme::file_name(path).starts_with("frames-")
            && let Some((original, _)) = self
                .items
                .iter()
                .find(|(_, (_, p))| matches!(p,Preview::Ready{source,..} if source==path))
        {
            return original;
        }
        path
    }
    /// Called before drawing or pasting. Omit the copy on steady-state frames.
    pub fn protect(&mut self, files: &[String], cwd: &str) {
        if self.project != cwd {
            // Contact sheets are outputs, scoped to the destination project.
            self.items.retain(|p, _| !video(p));
            cwd.clone_into(&mut self.project);
        }
        if self.protected != files {
            files.clone_into(&mut self.protected);
        }
    }

    fn access(&mut self, frame: u64) {
        if self.frame != Some(frame) {
            self.frame = Some(frame);
            self.visible_after = self.serial;
        }
        self.serial += 1;
    }

    // Loading entries count toward the same hard cap as textures. Evicting
    // one closes its receiver, so queued and in-flight decoders can stop.
    fn reserve(&mut self, input: bool) -> bool {
        if self.items.len() < MAX_TEXTURES {
            return true;
        }
        let oldest = self
            .items
            .iter()
            .filter(|(key, (tick, item))| {
                (input || *tick <= self.visible_after)
                    && !self.protected.contains(key)
                    && self.expanded.as_deref() != Some(key.as_str())
                    && !matches!(item, Preview::Ready { source, .. } if self.expanded.as_ref() == Some(source))
                    && !matches!(item, Preview::Loading(job) if job.clipboard && job.pending())
            })
            .min_by_key(|(_, (tick, _))| *tick)
            .map(|(key, _)| key.clone());
        if let Some(key) = oldest {
            self.items.remove(&key);
            true
        } else {
            false
        }
    }

    pub fn preview(&mut self, ctx: &egui::Context, path: &str) -> &Preview {
        self.access(ctx.cumulative_frame_nr());
        if !self.items.contains_key(path) {
            if !self.reserve(self.protected.iter().any(|s| s == path)) {
                // Avoid repeatedly decoding the same visible set if a dense
                // gallery has more than MAX_TEXTURES entries in one frame.
                return self
                    .full
                    .get_or_insert_with(|| Preview::Failed("Preview cache full".into()));
            }
            self.items.insert(
                path.into(),
                (
                    self.serial,
                    launch(ctx, path.into(), None, false, &self.project),
                ),
            );
        }
        let (tick, p) = self.items.get_mut(path).unwrap();
        *tick = self.serial;
        poll(ctx, p);
        p
    }
    pub fn zoom(&mut self, ctx: &egui::Context, path: &str) -> &Preview {
        if self.large.as_ref().is_none_or(|(p, _)| p != path) {
            self.large = Some((
                path.to_owned(),
                launch(ctx, path.into(), None, true, &self.project),
            ));
        }
        let (_, preview) = self.large.as_mut().unwrap();
        poll(ctx, preview);
        preview
    }
    pub fn close(&mut self) {
        self.large = None;
        self.expanded = None;
    }
    pub fn prepare(&self, files: &[String]) -> Option<Vec<String>> {
        files
            .iter()
            .map(|p| {
                if file(p) || audio(p) {
                    return (!p.is_empty() && !p.contains(['"', '\r', '\n', '\0']))
                        .then(|| p.clone());
                }
                match self.items.get(p).map(|v| &v.1) {
                    Some(Preview::Ready { source, .. }) => Some(source.clone()),
                    None if !video(p) => Some(p.clone()),
                    _ => None,
                }
            })
            .collect()
    }
    pub fn clipboard(&mut self, ctx: &egui::Context) -> Result<Vec<PathBuf>> {
        let mut clipboard = arboard::Clipboard::new()?;
        if let Ok(files) = clipboard.get().file_list()
            && !files.is_empty()
        {
            return Ok(files);
        }
        let data = clipboard.get_image()?;
        ensure!(data.bytes.len() <= 160 * 1024 * 1024);
        let dest = temp(&workspace::folder(&self.project)?, "paste", "png");
        let path = dest.display().to_string();
        self.access(ctx.cumulative_frame_nr());
        ensure!(
            self.reserve(true),
            "Too many images are being saved. Try again shortly."
        );
        self.items.insert(
            path.clone(),
            (
                self.serial,
                launch(ctx, path, Some(data), false, &self.project),
            ),
        );
        Ok(vec![dest])
    }
}

// winit consumes Ctrl+V if no text format is present. Inspect clipboard formats
// only on paste, and only while the composer is the current target.
thread_local! {
    static COMPOSER:std::cell::RefCell<Option<egui::Context>>=const{std::cell::RefCell::new(None)};
}
pub fn paste_target(ctx: &egui::Context, enabled: bool) -> bool {
    COMPOSER.with(|c| *c.borrow_mut() = enabled.then(|| ctx.clone()));
    ctx.data_mut(|d| d.remove_temp::<bool>(egui::Id::new("paste-media")))
        .unwrap_or(false)
        && enabled
}
pub fn message(m: &windows_sys::Win32::UI::WindowsAndMessaging::MSG) -> bool {
    use windows_sys::Win32::{
        System::DataExchange::IsClipboardFormatAvailable,
        UI::{
            Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_INSERT, VK_SHIFT},
            WindowsAndMessaging::WM_KEYDOWN,
        },
    };
    if m.message != WM_KEYDOWN || !(m.wParam == b'V' as usize || m.wParam == VK_INSERT as usize) {
        return false;
    }
    COMPOSER.with(|target| {
        let Some(ctx) = target.borrow().clone() else {
            return false;
        };
        let shift = unsafe { GetKeyState(VK_SHIFT as i32) < 0 };
        if m.wParam == VK_INSERT as usize && !shift
            || m.wParam == b'V' as usize && unsafe { GetKeyState(VK_CONTROL as i32) >= 0 }
        {
            return false;
        }
        let has = |format| unsafe { IsClipboardFormatAvailable(format) != 0 };
        if !has(15) && (!(has(8) || has(17) || has(2)) || (has(13) && !shift)) {
            return false;
        }
        if m.lParam & (1 << 30) == 0 {
            ctx.data_mut(|d| d.insert_temp(egui::Id::new("paste-media"), true));
            ctx.request_repaint();
        }
        true
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn test_image() -> (tempfile::TempDir, String, image::RgbaImage) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("颜色, sample.png");
        let original = image::RgbaImage::from_fn(2157, 9, |x, y| {
            image::Rgba([x as u8, y as u8, 61, (x % 256) as u8])
        });
        original.save(&path).unwrap();
        (dir, path.display().to_string(), original)
    }

    #[test]
    fn image_copy_uses_original_pixels_and_rejects_invalid_or_oversized_input() {
        let (_dir, path, original) = test_image();
        let pixels = clipboard_pixels(&path).unwrap();
        assert_eq!((pixels.width, pixels.height), (2157, 9));
        assert_eq!(pixels.bytes.as_ref(), original.as_raw());
        assert!(read_image(&path, Some(2157 * 9 * 4 - 1)).is_err());
        assert!(clipboard_pixels(r"\\example\hidden\image.png").is_err());
        assert!(clipboard_pixels("data:image/png;base64,a").is_err());
        std::fs::write(&path, b"not an image").unwrap();
        assert!(clipboard_pixels(&path).is_err());
    }

    #[test]
    #[ignore = "Changes the process window station. Run this test alone."]
    fn isolated_image_clipboard_round_trip() {
        use windows_sys::Win32::{
            System::StationsAndDesktops::{
                CloseWindowStation, CreateWindowStationW, GetProcessWindowStation,
                SetProcessWindowStation,
            },
            UI::WindowsAndMessaging::{CWF_CREATE_ONLY, WINSTA_ALL_ACCESS},
        };
        let (_dir, path, original) = test_image();
        let name: Vec<_> = format!("codex-test-{}\0", uuid::Uuid::new_v4())
            .encode_utf16()
            .collect();
        // A private station owns a different clipboard from the interactive
        // user. Never make a clipboard call if either isolation step fails.
        unsafe {
            let prior = GetProcessWindowStation();
            assert!(!prior.is_null());
            let station = CreateWindowStationW(
                name.as_ptr(),
                CWF_CREATE_ONLY,
                WINSTA_ALL_ACCESS as u32,
                std::ptr::null(),
            );
            assert!(
                !station.is_null() && prior != station,
                "{}",
                std::io::Error::last_os_error()
            );
            assert_ne!(SetProcessWindowStation(station), 0);
            assert_eq!(GetProcessWindowStation(), station);
            let result = std::panic::catch_unwind(|| {
                copy_image(&path).unwrap();
                let mut clipboard = arboard::Clipboard::new().unwrap();
                let data = clipboard.get_image().unwrap();
                assert_eq!((data.width, data.height), (2157, 9));
                assert_eq!(data.bytes.as_ref(), original.as_raw());
                assert!(clipboard.get_text().is_err());
                assert!(clipboard.get().file_list().is_err());
                assert!(copy_image(r"C:\missing\file\invalid.png").is_err());
                assert_eq!(clipboard.get_image().unwrap().bytes, data.bytes);
            });
            assert_ne!(SetProcessWindowStation(prior), 0);
            assert_ne!(CloseWindowStation(station), 0);
            result.unwrap();
        }
    }

    fn pending_item(
        media: &mut Media,
        frame: u64,
        n: usize,
        clipboard: bool,
    ) -> mpsc::Sender<Result<Decoded>> {
        let (tx, rx) = mpsc::channel(1);
        media.access(frame);
        assert!(media.reserve(clipboard));
        media.items.insert(
            n.to_string(),
            (media.serial, Preview::Loading(Loading { rx, clipboard })),
        );
        tx
    }

    #[test]
    fn loading_entries_are_bounded_and_evicted_offscreen_in_lru_order() {
        let mut media = Media::default();
        let mut tx: Vec<_> = (0..MAX_TEXTURES)
            .map(|i| pending_item(&mut media, 10, i, i == 2))
            .collect();
        assert!(!media.reserve(false), "all entries in view");
        media.protect(&["0".into()], "");
        media.expanded = Some("1".into());
        // Refresh the oldest evictable entry in the next frame.
        let ctx = egui::Context::default();
        assert!(matches!(media.preview(&ctx, "3"), Preview::Loading(_)));
        tx.push(pending_item(
            &mut media,
            ctx.cumulative_frame_nr(),
            MAX_TEXTURES,
            false,
        ));
        assert!(tx[4].is_closed());
        assert!(tx[..4].iter().all(|t| !t.is_closed()));
        for i in MAX_TEXTURES + 1..MAX_TEXTURES * 3 {
            tx.push(pending_item(&mut media, i as u64, i, false));
            assert_eq!(media.items.len(), MAX_TEXTURES);
        }
        assert!(tx[..3].iter().all(|t| !t.is_closed()));
        assert!(tx[3].is_closed());
        assert_eq!(tx.iter().filter(|t| !t.is_closed()).count(), MAX_TEXTURES);
    }

    #[test]
    fn paste_keeps_unsaved_sources_and_reclaims_completed_offscreen_jobs() {
        let mut media = Media::default();
        let tx: Vec<_> = (0..MAX_TEXTURES)
            .map(|i| pending_item(&mut media, 0, i, true))
            .collect();
        media.access(1);
        assert!(!media.reserve(true));
        assert!(tx.iter().all(|t| !t.is_closed()));
        let decoded = Decoded {
            pixels: ColorImage::filled([1, 1], egui::Color32::GREEN),
            dimensions: (1, 1),
            source: "saved.png".into(),
        };
        assert!(tx[7].try_send(Ok(decoded)).is_ok());
        let _latest = pending_item(&mut media, 1, MAX_TEXTURES, true);
        assert!(tx[7].is_closed());
        assert_eq!(media.items.len(), MAX_TEXTURES);
    }

    #[test]
    fn cancelling_paste_thumbnail_still_saves_the_original_pixels() {
        let project = tempfile::tempdir().unwrap();
        let cwd = project.path().to_str().unwrap();
        let path = temp(&workspace::folder(cwd).unwrap(), "paste", "png");
        let pixels = vec![21, 34, 57, 255];
        let image = arboard::ImageData {
            width: 1,
            height: 1,
            bytes: std::borrow::Cow::Owned(pixels.clone()),
        };
        assert!(decode(path.to_str().unwrap(), Some(image), false, cwd, &|| true).is_err());
        let saved = image::open(&path);
        std::fs::remove_file(path).unwrap();
        assert_eq!(saved.unwrap().to_rgba8().into_raw(), pixels);
    }

    #[test]
    fn only_trailing_local_user_references_become_document_cards() {
        let paths = [r"C:\含空格 路径\报告.pdf", r"D:\计划\预算.xlsx"].map(String::from);
        let mut media = Media::default();
        for path in paths.iter().map(String::as_str).chain([r"C:\voice.wav"]) {
            media
                .items
                .insert(path.to_owned(), (0, Preview::Failed("not an image".into())));
        }
        assert_eq!(media.prepare(&paths).unwrap(), paths);
        assert_eq!(
            media.prepare(&[r"C:\voice.wav".into()]).unwrap(),
            [r"C:\voice.wav"]
        );
        assert!(media.prepare(&[r"C:\clip.mp4".into()]).is_none());
        assert!(media.prepare(&["C:\\bad\n.txt".into()]).is_none());
        for text in ["", "hello\n", "段落\n第二行"] {
            let mut loaded = Vec::new();
            let body = with_files(text, &paths);
            assert_eq!(user_text(&serde_json::json!(body), &mut loaded), text);
            assert_eq!(loaded, paths);
        }
        for text in [
            r#"@"relative.pdf""#,
            r#"@"\\server\share\file.txt""#,
            r#"@"\\?\C:\x.pdf""#,
            r#"@"https://example.invalid/manual""#,
            r#"@"C:\example.jpg""#,
            r#"@"C:\evil.txt:stream""#,
            r#"inline @"C:\file.pdf""#,
            "@\"C:\\file.pdf\"\nmore text",
        ] {
            let mut loaded = Vec::new();
            assert_eq!(user_text(&serde_json::json!(text), &mut loaded), text);
            assert!(loaded.is_empty());
        }
    }
    #[test]
    fn mcp_image_preview_is_local_reused_and_text_is_preserved() {
        use base64::Engine as _;
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(1, 1)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        let data = base64::engine::general_purpose::STANDARD.encode(bytes.into_inner());
        let mut result = serde_json::json!({"content":[{"type":"image","data":data},{"type":"text","text":"example"},{"type":"image","data":"https://example.invalid/image.png"}]});
        let mut paths = Vec::new();
        let project = tempfile::tempdir().unwrap();
        let cwd = project.path().to_str().unwrap();
        tool_images(&mut result, &mut paths, cwd);
        assert_eq!(paths.len(), 1);
        assert_eq!(
            Some(&paths[0]),
            image_source(&serde_json::json!({"result":data}), cwd).as_ref()
        );
        assert_eq!(result["content"][0]["data"], "[image]");
        assert_eq!(result["content"][1]["text"], "example");
        assert!(read(&paths[0]).is_ok());
    }

    #[test]
    fn sampled_video_is_an_image_not_raw_video() {
        if let Ok(file) = std::env::var("CODEX_RS_TEST_VIDEO") {
            let (full, original) = video_sheet(&file, None).unwrap();
            assert_eq!(original, file);
            let project = tempfile::tempdir().unwrap();
            let dir = workspace::folder(project.path().to_str().unwrap()).unwrap();
            let (img, path) = video_sheet(&file, Some(&dir)).unwrap();
            assert!(full.width() > img.width() && full.height() > img.height());
            assert!(img.width() > 100 && img.height() > 100);
            let sheet = read(&path).unwrap();
            let cols = if img.width() > img.height() { 2 } else { 3 };
            assert_eq!(sheet.width() + 2, (img.width() + 2) * cols);
            assert_eq!(sheet.height() + 2, (img.height() + 2) * (6 / cols));
            assert!(!video(&path));
        }
    }
}
