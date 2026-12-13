//! File selection and decoding stay separate from RPC. Never interpret arbitrary
//! text in a model response as a trusted path or fetch a remote image.
use anyhow::{Context as _, Result, ensure};
use eframe::egui::{self, ColorImage, TextureHandle};
use image::{DynamicImage, ImageReader};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::mpsc,
};
use windows::{
    Foundation::TimeSpan,
    Media::Editing::{MediaClip, MediaComposition, VideoFramePrecision},
    Storage::{StorageFile, Streams::DataReader},
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
    core::HSTRING,
};

pub const TYPES: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "bmp", "mp4", "m4v", "mov", "mkv", "avi", "webm", "wmv",
    "wav", "mp3",
];
const MAX: u64 = 48 * 1024 * 1024;
const MAX_TEXTURES: usize = 40;
static DECODE: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);

pub fn image_source(item: &serde_json::Value) -> Option<String> {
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
    embedded_image(url)
}

// Extract only protocol-defined image fields. Never follow URLs or paths in
// tool text, and never send a megabyte of base64 through the text layouter.
pub fn tool_images(result: &mut serde_json::Value, paths: &mut Vec<String>) {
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
                && let Some(file) = embedded_image(url)
            {
                paths.push(file);
                part[key] = serde_json::json!("[image]");
            } else if url.len() > 4096 {
                part[key] = serde_json::json!("[image omitted]");
            }
        }
    }
}
fn embedded_image(url: &str) -> Option<String> {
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
    let dest = crate::runtime::home()
        .ok()?
        .join("media")
        .join(format!("output-{digest:x}.{kind}"));
    let output = dest.display().to_string();
    let data = data.to_owned();
    // The visible entry can arrive before the write completes.
    let decode = move || -> Result<()> {
        use base64::Engine as _;
        if dest.is_file() {
            return Ok(());
        }
        let raw = base64::engine::general_purpose::STANDARD.decode(data)?;
        ensure!(image::guess_format(&raw).is_ok());
        std::fs::create_dir_all(dest.parent().unwrap())?;
        let mut f = tempfile::NamedTempFile::new_in(dest.parent().unwrap())?;
        std::io::Write::write_all(&mut f, &raw)?;
        f.persist_noclobber(dest)?;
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
    matches!(ext(path).as_str(), "wav" | "mp3")
}
fn temp(name: &str, kind: &str) -> Result<PathBuf> {
    Ok(crate::runtime::home()?
        .join("media")
        .join(format!("{name}-{}.{kind}", uuid::Uuid::new_v4().simple())))
}

pub(crate) fn video_sheet(path: &str, full: bool) -> Result<(DynamicImage, String)> {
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
    let dest = temp("frames", "jpg")?;
    std::fs::create_dir_all(dest.parent().unwrap())?;
    image.save(&dest)?;
    // Keep one clear cover in the composer. The full contact sheet remains
    // the file used for zoom, export and the actual multimodal request.
    Ok((image.crop_imm(0, 0, w, h), dest.display().to_string()))
}
pub(crate) fn read(path: &str) -> Result<DynamicImage> {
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
    let orientation = d.orientation()?;
    let mut img = DynamicImage::from_decoder(d)?;
    img.apply_orientation(orientation);
    Ok(img)
}
pub struct Decoded {
    pixels: ColorImage,
    source: String,
    dimensions: (u32, u32),
}
fn decode(path: &str, clip: Option<arboard::ImageData<'static>>, large: bool) -> Result<Decoded> {
    let (img, source) = if let Some(clip) = clip {
        let img = image::RgbaImage::from_raw(
            clip.width.try_into()?,
            clip.height.try_into()?,
            clip.bytes.into_owned(),
        )
        .context("Invalid clipboard image")?;
        std::fs::create_dir_all(Path::new(path).parent().unwrap())?;
        img.save(path)?;
        (DynamicImage::ImageRgba8(img), path.to_owned())
    } else if video(path) {
        video_sheet(path, large)?
    } else {
        if Path::new(path)
            .file_name()
            .is_some_and(|v| v.to_string_lossy().starts_with("output-"))
        {
            for _ in 0..50 {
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
pub enum Preview {
    Loading(mpsc::Receiver<Result<Decoded>>),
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
    pub expanded: Option<String>,
    large: Option<(String, Preview)>,
}
fn launch(
    ctx: &egui::Context,
    path: String,
    clip: Option<arboard::ImageData<'static>>,
    large: bool,
) -> Preview {
    let (tx, rx) = mpsc::channel();
    let ctx = ctx.clone();
    tokio::spawn(async move {
        let Ok(_permit) = DECODE.acquire().await else {
            return;
        };
        let result = tokio::task::spawn_blocking(move || decode(&path, clip, large)).await;
        let _ = tx.send(result.unwrap_or_else(|e| Err(e.into())));
        ctx.request_repaint();
    });
    Preview::Loading(rx)
}
fn poll(ctx: &egui::Context, value: &mut Preview) {
    if let Preview::Loading(rx) = value {
        *value = match rx.try_recv() {
            Ok(Ok(d)) => Preview::Ready {
                texture: ctx.load_texture("attachment", d.pixels, egui::TextureOptions::LINEAR),
                source: d.source,
                dimensions: d.dimensions,
            },
            Ok(Err(e)) => Preview::Failed(e.to_string()),
            Err(mpsc::TryRecvError::Disconnected) => Preview::Failed("Decoder closed".into()),
            Err(mpsc::TryRecvError::Empty) => return,
        };
    }
}
impl Media {
    #[cfg(feature = "ui-smoke")]
    pub fn pending(&self) -> bool {
        self.items
            .values()
            .any(|(_, v)| matches!(v, Preview::Loading(_)))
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
    pub fn preview(&mut self, ctx: &egui::Context, path: &str) -> &Preview {
        self.serial += 1;
        if !self.items.contains_key(path) {
            if self.items.len() >= MAX_TEXTURES
                && let Some(old) = self
                    .items
                    .iter()
                    .filter(|(_, (_, p))| !matches!(p, Preview::Loading(_)))
                    .min_by_key(|(_, v)| v.0)
                    .map(|(key, _)| key.clone())
            {
                self.items.remove(&old);
            }
            self.items.insert(
                path.into(),
                (self.serial, launch(ctx, path.into(), None, false)),
            );
        }
        let (tick, p) = self.items.get_mut(path).unwrap();
        *tick = self.serial;
        poll(ctx, p);
        p
    }
    pub fn zoom(&mut self, ctx: &egui::Context, path: &str) -> &Preview {
        if self.large.as_ref().is_none_or(|(p, _)| p != path) {
            self.large = Some((path.to_owned(), launch(ctx, path.into(), None, true)));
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
            .map(|p| match self.items.get(p).map(|v| &v.1) {
                Some(Preview::Ready { source, .. }) => Some(source.clone()),
                None if !video(p) => Some(p.clone()),
                _ => None,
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
        let dest = temp("paste", "png")?;
        let path = dest.display().to_string();
        self.items.insert(
            path.clone(),
            (self.serial, launch(ctx, path, Some(data), false)),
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
pub fn message(raw: *const std::ffi::c_void) -> bool {
    use windows_sys::Win32::{
        System::DataExchange::IsClipboardFormatAvailable,
        UI::{
            Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_INSERT, VK_SHIFT},
            WindowsAndMessaging::{MSG, WM_KEYDOWN},
        },
    };
    let m = unsafe { &*raw.cast::<MSG>() };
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
        tool_images(&mut result, &mut paths);
        assert_eq!(paths.len(), 1);
        assert_eq!(
            Some(&paths[0]),
            image_source(&serde_json::json!({"result":data})).as_ref()
        );
        assert_eq!(result["content"][0]["data"], "[image]");
        assert_eq!(result["content"][1]["text"], "example");
        assert!(read(&paths[0]).is_ok());
    }

    #[test]
    fn sampled_video_is_an_image_not_raw_video() {
        if let Ok(file) = std::env::var("CODEX_RS_TEST_VIDEO") {
            let (full, original) = video_sheet(&file, true).unwrap();
            assert_eq!(original, file);
            let (img, path) = video_sheet(&file, false).unwrap();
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
