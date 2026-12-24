//! Bounded, read-only preview decoders. No archive extraction, active content or URLs.
use super::*;
use anyhow::{Result, ensure};
use std::{
    collections::HashMap,
    fmt::Write as _,
    fs::File,
    io::{BufReader, Read},
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::{Duration, Instant, UNIX_EPOCH},
};
use windows::{
    Data::Pdf::{PdfDocument, PdfPageRenderOptions},
    Storage::{
        StorageFile,
        Streams::{DataReader, InMemoryRandomAccessStream},
    },
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
    core::HSTRING,
};

const MAX_HEX_BYTES: usize = 64 * 1024;
const MAX_TAR_DECOMPRESS: u64 = 32 * 1024 * 1024;
const MAX_ARCHIVE_ENTRIES: usize = 5_000;
const MAX_GIF_FRAMES: usize = 48;
const MAX_GIF_RGBA_BYTES: usize = 24 * 1024 * 1024;
const PDF_CACHE_CAP: usize = 12;

pub(super) struct Visual {
    pub pixels: Option<ColorImage>,
    pub handle: Option<TextureHandle>,
    pub orig_size: [u32; 2],
    pub has_alpha: bool,
    pub rotation: u8,
    pub page: u32,
    pub pages: u32,
    pub is_pdf: bool,
    pub pdf_path: Option<PathBuf>,
    pub zoom: f32,
    pub fit_mode: views::FitMode,
    pub checkerboard: bool,
    // Animated GIF frames (optional, empty for static images / PDFs)
    pub frames: Vec<(Option<ColorImage>, Option<TextureHandle>, Duration)>,
    pub frame_idx: usize,
    pub playing: bool,
    pub last_tick: Option<Instant>,
    pub caption: String,
}

impl Visual {
    pub(super) fn from_image(
        img: image::DynamicImage,
        page: u32,
        pages: u32,
        is_pdf: bool,
    ) -> Self {
        let orig_size = [img.width(), img.height()];
        let image = if img.width().max(img.height()) > 2048 {
            img.thumbnail(2048, 2048)
        } else {
            img
        };
        let buf = image.into_rgba8();
        let has_alpha = !is_pdf && buf.pixels().any(|p| p[3] < 250);
        let fit_mode = if is_pdf && orig_size[1] > orig_size[0] {
            views::FitMode::Width
        } else {
            views::FitMode::Contain
        };
        Self {
            pixels: Some(ColorImage::from_rgba_unmultiplied(
                [buf.width() as usize, buf.height() as usize],
                &buf,
            )),
            handle: None,
            orig_size,
            has_alpha,
            rotation: 0,
            page,
            pages,
            is_pdf,
            pdf_path: None,
            zoom: 1.,
            fit_mode,
            checkerboard: has_alpha,
            frames: Vec::new(),
            frame_idx: 0,
            playing: false,
            last_tick: None,
            caption: String::new(),
        }
    }

    fn from_color_image(
        pixels: ColorImage,
        orig_size: [u32; 2],
        page: u32,
        pages: u32,
        is_pdf: bool,
        pdf_path: Option<PathBuf>,
    ) -> Self {
        let fit_mode = if is_pdf && orig_size[1] > orig_size[0] {
            views::FitMode::Width
        } else {
            views::FitMode::Contain
        };
        Self {
            pixels: Some(pixels),
            handle: None,
            orig_size,
            has_alpha: false,
            rotation: 0,
            page,
            pages,
            is_pdf,
            pdf_path,
            zoom: 1.,
            fit_mode,
            checkerboard: false,
            frames: Vec::new(),
            frame_idx: 0,
            playing: false,
            last_tick: None,
            caption: String::new(),
        }
    }

    pub(super) fn rotate_cw(&mut self) {
        self.rotation = (self.rotation + 1) % 4;
        self.handle = None;
    }
}

pub(super) struct JsonData {
    pub root: serde_json::Value,
    pub total_nodes: usize,
    pub jsonl: bool,
    pub filter: String,
    pub expanded: std::collections::HashSet<String>,
    pub selected_path: String,
    pub selected_value: String,
    pub expand_gen: u32,
}

#[derive(Clone, Debug)]
pub(super) struct ArchiveEntry {
    pub name: String,
    pub size: u64,
    pub compressed: u64,
    pub is_dir: bool,
}

pub(super) enum ArchiveInline {
    Text {
        name: String,
        lang: highlight::Lang,
        lines: Vec<String>,
        states: Vec<highlight::LineState>,
        truncated: bool,
    },
    Image {
        name: String,
        pixels: Option<ColorImage>,
        handle: Option<TextureHandle>,
        orig_size: [u32; 2],
    },
    Error(String),
}

pub(super) struct ArchiveData {
    pub format: String,
    pub archive_path: PathBuf,
    pub can_inspect: bool,
    pub entries: Vec<ArchiveEntry>,
    pub total_files: usize,
    pub total_dirs: usize,
    pub total_size: u64,
    pub total_compressed: u64,
    pub limited: bool,
    pub filter: String,
    pub sort_by_size: bool,
    pub selected: Option<String>,
    pub inline: Option<ArchiveInline>,
}

pub(super) struct AudioData {
    pub format: String,
    pub path: PathBuf,
    pub duration_secs: Option<f64>,
    pub sample_rate: Option<u32>,
    pub channels: Option<u16>,
    pub bits_per_sample: Option<u16>,
    pub bitrate_kbps: Option<u32>,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub waveform: Vec<f32>,
    pub playable_wav: bool,
    pub playing: bool,
    pub started_at: Option<Instant>,
    pub player_stop: Option<mpsc::Sender<()>>,
}

impl Drop for AudioData {
    fn drop(&mut self) {
        if let Some(tx) = self.player_stop.take() {
            let _ = tx.send(());
        }
    }
}

pub(super) struct HexData {
    pub signature: &'static str,
    pub bytes: Vec<u8>,
    pub total_size: u64,
    pub hovered_offset: Option<usize>,
}

pub(super) enum RichView {
    Visual(Visual),
    Table(office::TableData),
    Document(office::DocumentData),
    Json(JsonData),
    Svg(svg::SvgDoc),
    Archive(ArchiveData),
    Audio(AudioData),
    Hex(HexData),
}

#[derive(Default)]
pub(super) struct Info {
    pub kind: String,
    pub size: u64,
    pub rich: Option<RichView>,
    pub transformed: bool,
    pub lang: highlight::Lang,
}

impl Info {
    pub(super) fn visual(&self) -> Option<&Visual> {
        match self.rich.as_ref() {
            Some(RichView::Visual(v)) => Some(v),
            _ => None,
        }
    }
    pub(super) fn visual_mut(&mut self) -> Option<&mut Visual> {
        match self.rich.as_mut() {
            Some(RichView::Visual(v)) => Some(v),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// Persistent Isolated PDF Worker + Bounded LRU Page Cache
// ---------------------------------------------------------------------------

#[derive(Clone, PartialEq, Eq, Hash)]
struct PdfCacheKey {
    path: String,
    len: u64,
    mtime: u64,
    page: u32,
}

struct PdfCacheEntry {
    tick: u64,
    pages: u32,
    orig_size: [u32; 2],
    image: ColorImage,
}

#[derive(Default)]
struct PdfCache {
    tick: u64,
    entries: HashMap<PdfCacheKey, PdfCacheEntry>,
}

impl PdfCache {
    fn get(&mut self, key: &PdfCacheKey) -> Option<(u32, [u32; 2], ColorImage)> {
        self.tick += 1;
        let entry = self.entries.get_mut(key)?;
        entry.tick = self.tick;
        Some((entry.pages, entry.orig_size, entry.image.clone()))
    }

    fn contains(&self, key: &PdfCacheKey) -> bool {
        self.entries.contains_key(key)
    }

    fn insert(&mut self, key: PdfCacheKey, pages: u32, orig_size: [u32; 2], image: ColorImage) {
        self.tick += 1;
        if self.entries.len() >= PDF_CACHE_CAP
            && !self.entries.contains_key(&key)
            && let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, v)| v.tick)
                .map(|(k, _)| k.clone())
        {
            self.entries.remove(&oldest);
        }
        self.entries.insert(
            key,
            PdfCacheEntry {
                tick: self.tick,
                pages,
                orig_size,
                image,
            },
        );
    }
}

fn pdf_cache() -> &'static Mutex<PdfCache> {
    static CACHE: OnceLock<Mutex<PdfCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(PdfCache::default()))
}

fn pdf_cache_key(path: &str, page: u32) -> Result<PdfCacheKey> {
    let meta = std::fs::metadata(path)?;
    ensure!(
        meta.is_file() && meta.len() <= 128 * 1024 * 1024,
        "PDF exceeds 128 MiB"
    );
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());
    Ok(PdfCacheKey {
        path: path.to_owned(),
        len: meta.len(),
        mtime,
        page,
    })
}

fn render_pdf_page_from_doc(doc: &PdfDocument, page: u32) -> Result<(u32, Vec<u8>)> {
    let pages = doc.PageCount()?;
    ensure!(page < pages);
    let p = doc.GetPage(page)?;
    let size = p.Size()?;
    ensure!(
        size.Width.is_finite() && size.Height.is_finite() && size.Width > 0. && size.Height > 0.
    );
    let scale = 1920. / size.Width.max(size.Height);
    let options = PdfPageRenderOptions::new()?;
    options.SetDestinationWidth(((size.Width * scale) as u32).clamp(1, 1920))?;
    options.SetDestinationHeight(((size.Height * scale) as u32).clamp(1, 1920))?;
    let stream = InMemoryRandomAccessStream::new()?;
    p.RenderWithOptionsToStreamAsync(&stream, &options)?
        .join()?;
    p.Close()?;
    let size = stream.Size()?;
    ensure!(size <= 24 * 1024 * 1024);
    let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
    ensure!(reader.LoadAsync(size as u32)?.join()? == size as u32);
    let mut bytes = vec![0; size as usize];
    reader.ReadBytes(&mut bytes)?;
    Ok((pages, bytes))
}

#[cfg(test)]
fn render_pdf(path: &str, page: u32) -> Result<(u32, Vec<u8>)> {
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { RoUninitialize() }
        }
    }
    unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
    let _apartment = Apartment;
    let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path))?.join()?;
    let doc = PdfDocument::LoadFromFileAsync(&file)?.join()?;
    render_pdf_page_from_doc(&doc, page)
}

fn valid_pdf_path(name: &str) -> bool {
    let file = Path::new(name);
    name.as_bytes().get(1) == Some(&b':')
        && file.is_absolute()
        && file
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
        && !name[2..].contains(':')
        && !name.chars().any(char::is_control)
}

// Windows.Data.Pdf can unload a D3D11 device after the GUI's DXGI device
// has shut down. Keep those lifetimes in different processes. The worker
// serves a framed request loop, caching the open PdfDocument across page
// turns and exiting cleanly on stdin EOF.
pub(crate) fn pdf_worker() -> Result<()> {
    use std::io::Write;
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { RoUninitialize() }
        }
    }
    unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
    let _apartment = Apartment;

    let mut stdin = std::io::stdin().lock();
    let mut stdout = std::io::stdout().lock();
    let mut cached_doc: Option<(String, PdfDocument)> = None;

    loop {
        let mut header = [0u8; 8];
        match stdin.read_exact(&mut header) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(()),
            Err(e) => return Err(e.into()),
        }
        let page = u32::from_le_bytes(header[..4].try_into()?);
        let path_len = u32::from_le_bytes(header[4..8].try_into()?) as usize;
        ensure!((1..=32768).contains(&path_len));
        let mut path_buf = vec![0u8; path_len];
        stdin.read_exact(&mut path_buf)?;
        let res = (|| -> Result<(u32, Vec<u8>)> {
            let name = std::str::from_utf8(&path_buf)?;
            ensure!(valid_pdf_path(name));
            let meta = Path::new(name).metadata()?;
            ensure!(meta.is_file() && meta.len() <= 128 * 1024 * 1024);
            let need_open = cached_doc.as_ref().is_none_or(|(p, _)| p != name);
            if need_open {
                let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(name))?.join()?;
                let doc = PdfDocument::LoadFromFileAsync(&file)?.join()?;
                cached_doc = Some((name.to_owned(), doc));
            }
            let (_, doc) = cached_doc.as_ref().context("PDF doc")?;
            render_pdf_page_from_doc(doc, page)
        })();
        match res {
            Ok((pages, bytes)) => {
                stdout.write_all(&0u32.to_le_bytes())?;
                stdout.write_all(&pages.to_le_bytes())?;
                stdout.write_all(&(bytes.len() as u32).to_le_bytes())?;
                stdout.write_all(&bytes)?;
            }
            Err(_) => {
                cached_doc = None;
                stdout.write_all(&1u32.to_le_bytes())?;
                stdout.write_all(&0u32.to_le_bytes())?;
                stdout.write_all(&0u32.to_le_bytes())?;
            }
        }
        stdout.flush()?;
    }
}

#[cfg(not(test))]
struct PersistentPdfWorker {
    child: std::process::Child,
    stdin: std::process::ChildStdin,
    stdout: std::process::ChildStdout,
}

#[cfg(not(test))]
impl Drop for PersistentPdfWorker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(not(test))]
fn pdf_worker_pool() -> &'static Mutex<Option<PersistentPdfWorker>> {
    static WORKER: OnceLock<Mutex<Option<PersistentPdfWorker>>> = OnceLock::new();
    WORKER.get_or_init(|| Mutex::new(None))
}

pub(crate) fn shutdown_pdf_worker() {
    #[cfg(not(test))]
    if let Ok(mut slot) = pdf_worker_pool().lock() {
        *slot = None;
    }
}

#[cfg(not(test))]
fn request_pdf_worker(path: &str, page: u32) -> Result<(u32, Vec<u8>)> {
    use std::io::Write;
    use std::os::windows::process::CommandExt;

    let mut guard = pdf_worker_pool().lock().unwrap_or_else(|e| e.into_inner());

    for attempt in 0..2 {
        if guard.is_none() {
            let mut child = std::process::Command::new(std::env::current_exe()?)
                .arg("--pdf-page")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .creation_flags(0x08000000)
                .spawn()?;
            let stdin = child.stdin.take().context("PDF worker stdin")?;
            let stdout = child.stdout.take().context("PDF worker stdout")?;
            *guard = Some(PersistentPdfWorker {
                child,
                stdin,
                stdout,
            });
        }
        let worker = guard.as_mut().unwrap();
        let io_res = (|| -> Result<(u32, u32, Vec<u8>)> {
            let path_bytes = path.as_bytes();
            worker.stdin.write_all(&page.to_le_bytes())?;
            worker
                .stdin
                .write_all(&(path_bytes.len() as u32).to_le_bytes())?;
            worker.stdin.write_all(path_bytes)?;
            worker.stdin.flush()?;

            let mut resp = [0u8; 12];
            worker.stdout.read_exact(&mut resp)?;
            let status = u32::from_le_bytes(resp[0..4].try_into()?);
            let pages = u32::from_le_bytes(resp[4..8].try_into()?);
            let len = u32::from_le_bytes(resp[8..12].try_into()?) as usize;
            ensure!(len <= 24 * 1024 * 1024);
            let mut bytes = vec![0u8; len];
            if len > 0 {
                worker.stdout.read_exact(&mut bytes)?;
            }
            Ok((status, pages, bytes))
        })();

        match io_res {
            Ok((0, pages, bytes)) if !bytes.is_empty() && page < pages => {
                return Ok((pages, bytes));
            }
            Ok(_) => {
                anyhow::bail!("PDF page render failed");
            }
            Err(e) => {
                *guard = None;
                if attempt == 1 {
                    return Err(e);
                }
            }
        }
    }
    anyhow::bail!("PDF worker unavailable")
}

fn pdf(path: &str, page: u32) -> Result<Visual> {
    let key = pdf_cache_key(path, page)?;
    if let Some((pages, orig_size, image)) = pdf_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&key)
    {
        return Ok(Visual::from_color_image(
            image,
            orig_size,
            page,
            pages,
            true,
            Some(PathBuf::from(path)),
        ));
    }
    #[cfg(test)]
    let (pages, bytes) = render_pdf(path, page)?;
    #[cfg(not(test))]
    let (pages, bytes) = request_pdf_worker(path, page)?;
    let mut bitmap = image::load_from_memory(&bytes)?;
    if bitmap.width().max(bitmap.height()) > 1920 {
        bitmap = bitmap.thumbnail(1920, 1920);
    }
    let orig_size = [bitmap.width(), bitmap.height()];
    let buf = bitmap.into_rgba8();
    let color =
        ColorImage::from_rgba_unmultiplied([buf.width() as usize, buf.height() as usize], &buf);
    pdf_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(key, pages, orig_size, color.clone());
    Ok(Visual::from_color_image(
        color,
        orig_size,
        page,
        pages,
        true,
        Some(PathBuf::from(path)),
    ))
}

/// Low-priority background prefetch of an adjacent PDF page into the LRU cache.
pub(super) fn prefetch_pdf_page(path: PathBuf, page: u32) {
    let Some(path_str) = path.to_str().map(str::to_owned) else {
        return;
    };
    let normal = path_str
        .strip_prefix(r"\\?\")
        .unwrap_or(&path_str)
        .to_owned();
    let Ok(key) = pdf_cache_key(&normal, page) else {
        return;
    };
    if pdf_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains(&key)
    {
        return;
    }
    if let Ok(rt) = tokio::runtime::Handle::try_current() {
        rt.spawn_blocking(move || {
            let _ = pdf(&normal, page);
        });
    }
}

// ---------------------------------------------------------------------------
// Animated GIF Decoder
// ---------------------------------------------------------------------------

fn decode_gif(path: &Path) -> Option<Visual> {
    use image::AnimationDecoder;
    use image::codecs::gif::GifDecoder;
    let file = File::open(path).ok()?;
    let decoder = GifDecoder::new(BufReader::new(file)).ok()?;
    let mut frames = Vec::new();
    let mut total_bytes = 0usize;
    let mut orig_size = [0u32; 2];
    let mut has_alpha = false;

    for frame_res in decoder.into_frames().take(MAX_GIF_FRAMES) {
        let frame = frame_res.ok()?;
        let (num, den) = frame.delay().numer_denom_ms();
        let ms = if den == 0 {
            100
        } else {
            ((num as f64 / den as f64).round() as u64).clamp(20, 5_000)
        };
        let rgba = frame.into_buffer();
        if orig_size == [0, 0] {
            orig_size = [rgba.width(), rgba.height()];
        }
        let img = image::DynamicImage::ImageRgba8(rgba);
        let img = if img.width().max(img.height()) > 1024 {
            img.thumbnail(1024, 1024)
        } else {
            img
        };
        let buf = img.into_rgba8();
        if !has_alpha {
            has_alpha = buf.pixels().any(|p| p[3] < 250);
        }
        let byte_len = buf.as_raw().len();
        if total_bytes + byte_len > MAX_GIF_RGBA_BYTES {
            break;
        }
        total_bytes += byte_len;
        let color =
            ColorImage::from_rgba_unmultiplied([buf.width() as usize, buf.height() as usize], &buf);
        frames.push((Some(color), None, Duration::from_millis(ms)));
    }
    if frames.len() <= 1 {
        return None;
    }
    Some(Visual {
        pixels: None,
        handle: None,
        orig_size,
        has_alpha,
        rotation: 0,
        page: 0,
        pages: 1,
        is_pdf: false,
        pdf_path: None,
        zoom: 1.,
        fit_mode: views::FitMode::Contain,
        checkerboard: has_alpha,
        frames,
        frame_idx: 0,
        playing: true,
        last_tick: None,
        caption: String::new(),
    })
}

// ---------------------------------------------------------------------------
// JSON / JSONC / JSONL
// ---------------------------------------------------------------------------

fn strip_json_comments(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let bytes = src.as_bytes();
    let mut i = 0;
    let mut in_str = false;
    while i < bytes.len() {
        if in_str {
            if bytes[i] == b'\\' && i + 1 < bytes.len() {
                out.push(bytes[i] as char);
                out.push(bytes[i + 1] as char);
                i += 2;
                continue;
            }
            if bytes[i] == b'"' {
                in_str = false;
            }
            let ch = src[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        } else if bytes[i] == b'"' {
            in_str = true;
            out.push('"');
            i += 1;
        } else if bytes[i..].starts_with(b"//") {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
        } else if bytes[i..].starts_with(b"/*") {
            i += 2;
            while i + 1 < bytes.len() && !bytes[i..].starts_with(b"*/") {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
        } else {
            let ch = src[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn count_json_nodes(v: &serde_json::Value, cap: usize) -> usize {
    let mut count = 1usize;
    match v {
        serde_json::Value::Array(arr) => {
            for item in arr {
                if count >= cap {
                    break;
                }
                count += count_json_nodes(item, cap - count);
            }
        }
        serde_json::Value::Object(map) => {
            for item in map.values() {
                if count >= cap {
                    break;
                }
                count += count_json_nodes(item, cap - count);
            }
        }
        _ => {}
    }
    count
}

fn parse_json_data(body: &str, ext: &str) -> Option<(JsonData, Option<String>)> {
    if matches!(ext, "jsonl" | "ndjson") {
        let mut records = Vec::new();
        for line in body.lines().take(500) {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let val: serde_json::Value = serde_json::from_str(trimmed).ok()?;
            records.push(val);
        }
        if records.is_empty() {
            return None;
        }
        let root = serde_json::Value::Array(records);
        let total_nodes = count_json_nodes(&root, 50_000);
        let mut expanded = std::collections::HashSet::new();
        expanded.insert("$".to_owned());
        return Some((
            JsonData {
                root,
                total_nodes,
                jsonl: true,
                filter: String::new(),
                expanded,
                selected_path: String::new(),
                selected_value: String::new(),
                expand_gen: 0,
            },
            None,
        ));
    }
    let candidate = if ext == "jsonc" {
        strip_json_comments(body)
    } else {
        body.to_owned()
    };
    let root: serde_json::Value = serde_json::from_str(&candidate).ok()?;
    let total_nodes = count_json_nodes(&root, 50_000);
    let mut expanded = std::collections::HashSet::new();
    expanded.insert("$".to_owned());
    // Auto-expand top-level object children when small so the tree looks rich right away.
    if let serde_json::Value::Object(map) = &root
        && map.len() <= 12
    {
        for k in map.keys() {
            expanded.insert(format!("$.{k}"));
        }
    }
    let pretty = if body.lines().count() <= 2 {
        serde_json::to_string_pretty(&root)
            .ok()
            .filter(|s| s.len() <= MAX_BYTES)
    } else {
        None
    };
    Some((
        JsonData {
            root,
            total_nodes,
            jsonl: false,
            filter: String::new(),
            expanded,
            selected_path: String::new(),
            selected_value: String::new(),
            expand_gen: 0,
        },
        pretty,
    ))
}

// ---------------------------------------------------------------------------
// Archives (ZIP / JAR / APK / VSIX / TAR / TAR.GZ / TGZ / GZ)
// ---------------------------------------------------------------------------

fn parse_zip_archive(path: &Path, ext: &str) -> Result<(ArchiveData, String, bool)> {
    let mut ar = zip::ZipArchive::new(BufReader::new(File::open(path)?))?;
    let total_len = ar.len();
    let limited = total_len > MAX_ARCHIVE_ENTRIES;
    let mut entries = Vec::with_capacity(total_len.min(MAX_ARCHIVE_ENTRIES));
    let mut total_files = 0usize;
    let mut total_dirs = 0usize;
    let mut total_size = 0u64;
    let mut total_compressed = 0u64;
    let mut plain = String::new();

    for i in 0..total_len.min(MAX_ARCHIVE_ENTRIES) {
        let Ok(entry) = ar.by_index_raw(i) else {
            continue;
        };
        let Ok(raw) = entry.name() else {
            continue;
        };
        let raw_name = raw.replace(['\n', '\r'], " ");
        let is_dir = entry.is_dir() || raw_name.ends_with('/');
        let size = entry.size();
        let compressed = entry.compressed_size();
        if is_dir {
            total_dirs += 1;
        } else {
            total_files += 1;
            total_size = total_size.saturating_add(size);
            total_compressed = total_compressed.saturating_add(compressed);
        }
        if plain.len() < MAX_BYTES {
            let _ = writeln!(plain, "{raw_name}");
        }
        entries.push(ArchiveEntry {
            name: raw_name,
            size,
            compressed,
            is_dir,
        });
    }
    Ok((
        ArchiveData {
            format: ext.to_uppercase(),
            archive_path: path.to_path_buf(),
            can_inspect: true,
            entries,
            total_files,
            total_dirs,
            total_size,
            total_compressed,
            limited,
            filter: String::new(),
            sort_by_size: false,
            selected: None,
            inline: None,
        },
        plain,
        limited,
    ))
}

/// Safe bounded read-only inline preview of a single entry inside a ZIP archive.
pub(super) fn read_zip_entry_inline(archive_path: &Path, entry_name: &str) -> ArchiveInline {
    let inner = || -> Result<ArchiveInline> {
        let mut ar = zip::ZipArchive::new(BufReader::new(File::open(archive_path)?))?;
        let entry = ar.by_name(entry_name)?;
        ensure!(!entry.is_dir(), "Directory entry");
        let ext = crate::media::ext(entry_name);
        if matches!(
            ext.as_str(),
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico"
        ) {
            ensure!(entry.size() <= 8 * 1024 * 1024, "Image too large");
            let mut buf = Vec::with_capacity(entry.size() as usize);
            entry.take(8 * 1024 * 1024 + 1).read_to_end(&mut buf)?;
            let img = image::load_from_memory(&buf)?;
            let orig_size = [img.width(), img.height()];
            let img = if img.width().max(img.height()) > 1024 {
                img.thumbnail(1024, 1024)
            } else {
                img
            };
            let rgba = img.into_rgba8();
            let pixels = ColorImage::from_rgba_unmultiplied(
                [rgba.width() as usize, rgba.height() as usize],
                rgba.as_raw(),
            );
            return Ok(ArchiveInline::Image {
                name: entry_name.to_owned(),
                pixels: Some(pixels),
                handle: None,
                orig_size,
            });
        }
        const INLINE_CAP: usize = 128 * 1024;
        let orig_size = entry.size();
        let mut buf = Vec::with_capacity((orig_size as usize).min(INLINE_CAP));
        entry.take(INLINE_CAP as u64).read_to_end(&mut buf)?;
        let truncated = orig_size > buf.len() as u64;
        let Some((text, _)) = decode_text(&buf, truncated) else {
            anyhow::bail!("{}", tr("二进制文件，不支持内联文本预览", "Binary entry"));
        };
        let lang = highlight::Lang::detect(entry_name);
        let lines: Vec<String> = text.lines().take(2_000).map(String::from).collect();
        let states = highlight::line_states(lang, &lines);
        Ok(ArchiveInline::Text {
            name: entry_name.to_owned(),
            lang,
            lines,
            states,
            truncated: truncated || text.lines().count() > 2_000,
        })
    };
    match inner() {
        Ok(v) => v,
        Err(e) => ArchiveInline::Error(e.to_string()),
    }
}

fn parse_tar_stream<R: Read>(
    mut reader: R,
    path: &Path,
    label: &str,
) -> Result<(ArchiveData, String, bool)> {
    let mut entries = Vec::new();
    let mut total_files = 0usize;
    let mut total_dirs = 0usize;
    let mut total_size = 0u64;
    let mut plain = String::new();
    let mut limited = false;
    let mut consumed = 0u64;
    let mut header = [0u8; 512];

    loop {
        if entries.len() >= MAX_ARCHIVE_ENTRIES || consumed >= MAX_TAR_DECOMPRESS {
            limited = true;
            break;
        }
        let mut read = 0usize;
        while read < 512 {
            let n = reader.read(&mut header[read..])?;
            if n == 0 {
                break;
            }
            read += n;
        }
        if read < 512 || header.iter().all(|&b| b == 0) {
            break;
        }
        consumed += 512;
        let raw_name = c_str(&header[0..100]);
        let prefix = c_str(&header[345..500]);
        let name = if prefix.is_empty() {
            raw_name
        } else {
            format!("{prefix}/{raw_name}")
        }
        .replace(['\n', '\r'], " ");
        let size = parse_tar_octal(&header[124..136]);
        let typeflag = header[156];
        let is_dir = typeflag == b'5' || name.ends_with('/');

        if !name.is_empty() && !matches!(typeflag, b'x' | b'g' | b'L') {
            if is_dir {
                total_dirs += 1;
            } else {
                total_files += 1;
                total_size = total_size.saturating_add(size);
            }
            if plain.len() < MAX_BYTES {
                let _ = writeln!(plain, "{name}");
            }
            entries.push(ArchiveEntry {
                name,
                size,
                compressed: 0,
                is_dir,
            });
        }
        let padded = size.div_ceil(512) * 512;
        if consumed + padded > MAX_TAR_DECOMPRESS {
            limited = true;
            break;
        }
        let mut remaining = padded;
        let mut sink = [0u8; 4096];
        while remaining > 0 {
            let chunk = (remaining as usize).min(sink.len());
            let n = reader.read(&mut sink[..chunk])?;
            if n == 0 {
                break;
            }
            remaining -= n as u64;
            consumed += n as u64;
        }
    }
    ensure!(!entries.is_empty());
    let file_len = path.metadata().map_or(0, |m| m.len());
    Ok((
        ArchiveData {
            format: label.to_owned(),
            archive_path: path.to_path_buf(),
            can_inspect: false,
            entries,
            total_files,
            total_dirs,
            total_size,
            total_compressed: file_len,
            limited,
            filter: String::new(),
            sort_by_size: false,
            selected: None,
            inline: None,
        },
        plain,
        limited,
    ))
}

fn c_str(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).trim().to_owned()
}

fn parse_tar_octal(bytes: &[u8]) -> u64 {
    let s = c_str(bytes);
    u64::from_str_radix(s.trim(), 8).unwrap_or(0)
}

// ---------------------------------------------------------------------------
// Audio Metadata & Waveform (WAV / FLAC / MP3 / OGG / M4A)
// ---------------------------------------------------------------------------

fn decode_audio(path: &Path, ext: &str, size: u64) -> AudioData {
    let mut data = AudioData {
        format: ext.to_uppercase(),
        path: path.to_path_buf(),
        duration_secs: None,
        sample_rate: None,
        channels: None,
        bits_per_sample: None,
        bitrate_kbps: None,
        title: None,
        artist: None,
        album: None,
        waveform: Vec::new(),
        playable_wav: false,
        playing: false,
        started_at: None,
        player_stop: None,
    };
    let Ok(file) = File::open(path) else {
        return data;
    };
    let cap = if ext == "wav" {
        (size as usize).min(16 * 1024 * 1024)
    } else {
        (size as usize).min(256 * 1024)
    };
    let mut buf = Vec::with_capacity(cap);
    if file.take(cap as u64).read_to_end(&mut buf).is_err() {
        return data;
    }
    match ext {
        "wav" => parse_wav(&buf, size, &mut data),
        "flac" => parse_flac(&buf, &mut data),
        "mp3" => parse_mp3(&buf, size, &mut data),
        "ogg" => parse_ogg(&buf, &mut data),
        "m4a" => parse_m4a(&buf, size, &mut data),
        _ => {}
    }
    data
}

fn parse_wav(buf: &[u8], total_size: u64, out: &mut AudioData) {
    if buf.len() < 44 || &buf[0..4] != b"RIFF" || &buf[8..12] != b"WAVE" {
        return;
    }
    let mut pos = 12usize;
    let mut audio_fmt = 0u16;
    let mut data_slice: Option<&[u8]> = None;
    let mut data_chunk_len = 0u32;
    while pos + 8 <= buf.len() {
        let id = &buf[pos..pos + 4];
        let len = u32::from_le_bytes(buf[pos + 4..pos + 8].try_into().unwrap_or([0; 4])) as usize;
        pos += 8;
        let end = (pos + len).min(buf.len());
        if id == b"fmt " && end - pos >= 16 {
            audio_fmt = u16::from_le_bytes([buf[pos], buf[pos + 1]]);
            out.channels = Some(u16::from_le_bytes([buf[pos + 2], buf[pos + 3]]));
            out.sample_rate = Some(u32::from_le_bytes(
                buf[pos + 4..pos + 8].try_into().unwrap(),
            ));
            let byte_rate = u32::from_le_bytes(buf[pos + 8..pos + 12].try_into().unwrap());
            if byte_rate > 0 {
                out.bitrate_kbps = Some((byte_rate * 8) / 1000);
            }
            out.bits_per_sample = Some(u16::from_le_bytes([buf[pos + 14], buf[pos + 15]]));
        } else if id == b"data" {
            data_chunk_len = len as u32;
            data_slice = Some(&buf[pos..end]);
            break;
        }
        pos = pos.saturating_add(len).saturating_add(len % 2);
    }
    if let (Some(sr), Some(ch), Some(bps)) = (out.sample_rate, out.channels, out.bits_per_sample)
        && sr > 0
        && ch > 0
        && bps > 0
    {
        let bytes_per_sec = f64::from(sr) * f64::from(ch) * (f64::from(bps) / 8.0);
        if bytes_per_sec > 0. && data_chunk_len > 0 {
            out.duration_secs = Some(f64::from(data_chunk_len) / bytes_per_sec);
        }
        out.playable_wav = audio_fmt == 1 && total_size <= 16 * 1024 * 1024;
        if audio_fmt == 1
            && bps == 16
            && let Some(pcm) = data_slice
        {
            out.waveform = compute_pcm16_waveform(pcm, 72);
        }
    }
}

fn compute_pcm16_waveform(pcm: &[u8], bars: usize) -> Vec<f32> {
    let samples = pcm.len() / 2;
    if samples < bars {
        return Vec::new();
    }
    let step = (samples / bars).max(1);
    let mut peaks = Vec::with_capacity(bars);
    let mut max_peak = 1.0_f32;
    for b in 0..bars {
        let start = b * step;
        let end = ((b + 1) * step).min(samples);
        let stride = ((end - start) / 64).max(1);
        let mut peak = 0.0_f32;
        let mut i = start;
        while i < end {
            let off = i * 2;
            let sample = i16::from_le_bytes([pcm[off], pcm[off + 1]]).unsigned_abs() as f32;
            peak = peak.max(sample);
            i += stride;
        }
        max_peak = max_peak.max(peak);
        peaks.push(peak);
    }
    for p in &mut peaks {
        *p = (*p / max_peak).clamp(0.05, 1.0);
    }
    peaks
}

fn parse_flac(buf: &[u8], out: &mut AudioData) {
    if buf.len() < 42 || &buf[0..4] != b"fLaC" {
        return;
    }
    let mut pos = 4usize;
    while pos + 4 <= buf.len() {
        let header = buf[pos];
        let is_last = (header & 0x80) != 0;
        let block_type = header & 0x7f;
        let len = ((buf[pos + 1] as usize) << 16)
            | ((buf[pos + 2] as usize) << 8)
            | (buf[pos + 3] as usize);
        pos += 4;
        if pos + len > buf.len() {
            break;
        }
        let block = &buf[pos..pos + len];
        if block_type == 0 && block.len() >= 18 {
            let sr =
                ((block[10] as u32) << 12) | ((block[11] as u32) << 4) | ((block[12] as u32) >> 4);
            let ch = (((block[12] >> 1) & 0x07) + 1) as u16;
            let bps = ((((block[12] & 0x01) << 4) | (block[13] >> 4)) + 1) as u16;
            let total_samples = (((block[13] & 0x0f) as u64) << 32)
                | ((block[14] as u64) << 24)
                | ((block[15] as u64) << 16)
                | ((block[16] as u64) << 8)
                | (block[17] as u64);
            out.sample_rate = Some(sr);
            out.channels = Some(ch);
            out.bits_per_sample = Some(bps);
            if sr > 0 && total_samples > 0 {
                out.duration_secs = Some(total_samples as f64 / f64::from(sr));
            }
        } else if block_type == 4 && block.len() >= 8 {
            // VORBIS_COMMENT
            let vlen = u32::from_le_bytes(block[0..4].try_into().unwrap()) as usize;
            let mut p = 4 + vlen;
            if p + 4 <= block.len() {
                let count = u32::from_le_bytes(block[p..p + 4].try_into().unwrap()) as usize;
                p += 4;
                for _ in 0..count.min(64) {
                    if p + 4 > block.len() {
                        break;
                    }
                    let clen = u32::from_le_bytes(block[p..p + 4].try_into().unwrap()) as usize;
                    p += 4;
                    if p + clen > block.len() {
                        break;
                    }
                    if let Ok(s) = std::str::from_utf8(&block[p..p + clen])
                        && let Some((k, v)) = s.split_once('=')
                    {
                        match k.to_ascii_uppercase().as_str() {
                            "TITLE" => out.title = Some(v.trim().to_owned()),
                            "ARTIST" => out.artist = Some(v.trim().to_owned()),
                            "ALBUM" => out.album = Some(v.trim().to_owned()),
                            _ => {}
                        }
                    }
                    p += clen;
                }
            }
        }
        pos += len;
        if is_last {
            break;
        }
    }
}

fn parse_mp3(buf: &[u8], total_size: u64, out: &mut AudioData) {
    let mut offset = 0usize;
    if buf.len() >= 10 && &buf[0..3] == b"ID3" {
        let tag_size = (((buf[6] & 0x7f) as usize) << 21)
            | (((buf[7] & 0x7f) as usize) << 14)
            | (((buf[8] & 0x7f) as usize) << 7)
            | ((buf[9] & 0x7f) as usize);
        let ver = buf[3];
        if ver == 3 || ver == 4 {
            let mut p = 10usize;
            let end = (10 + tag_size).min(buf.len());
            while p + 10 <= end {
                let fid = &buf[p..p + 4];
                if fid[0] == 0 {
                    break;
                }
                let flen = if ver == 4 {
                    (((buf[p + 4] & 0x7f) as usize) << 21)
                        | (((buf[p + 5] & 0x7f) as usize) << 14)
                        | (((buf[p + 6] & 0x7f) as usize) << 7)
                        | ((buf[p + 7] & 0x7f) as usize)
                } else {
                    u32::from_be_bytes(buf[p + 4..p + 8].try_into().unwrap()) as usize
                };
                p += 10;
                if flen == 0 || p + flen > end {
                    break;
                }
                if let Some(val) = decode_id3_text(&buf[p..p + flen]) {
                    match fid {
                        b"TIT2" => out.title = Some(val),
                        b"TPE1" => out.artist = Some(val),
                        b"TALB" => out.album = Some(val),
                        _ => {}
                    }
                }
                p += flen;
            }
        }
        offset = (10 + tag_size).min(buf.len());
    }
    // Find first MPEG-1 Layer III frame sync.
    const BITRATES: [u32; 16] = [
        0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 0,
    ];
    const RATES: [u32; 4] = [44100, 48000, 32000, 0];
    let mut i = offset;
    while i + 4 <= buf.len() && i < offset + 16384 {
        if buf[i] == 0xff && (buf[i + 1] & 0xe0) == 0xe0 {
            let ver = (buf[i + 1] >> 3) & 0x03;
            let layer = (buf[i + 1] >> 1) & 0x03;
            let br_idx = (buf[i + 2] >> 4) as usize;
            let sr_idx = ((buf[i + 2] >> 2) & 0x03) as usize;
            let ch_mode = (buf[i + 3] >> 6) & 0x03;
            if ver == 3 && layer == 1 && BITRATES[br_idx] > 0 && RATES[sr_idx] > 0 {
                let kbps = BITRATES[br_idx];
                out.bitrate_kbps = Some(kbps);
                out.sample_rate = Some(RATES[sr_idx]);
                out.channels = Some(if ch_mode == 3 { 1 } else { 2 });
                let audio_bytes = total_size.saturating_sub(offset as u64);
                out.duration_secs = Some((audio_bytes as f64 * 8.0) / (f64::from(kbps) * 1000.0));
                break;
            }
        }
        i += 1;
    }
}

fn decode_id3_text(raw: &[u8]) -> Option<String> {
    if raw.len() < 2 {
        return None;
    }
    let body = &raw[1..];
    let text = match raw[0] {
        0 => encoding_rs::WINDOWS_1252.decode(body).0.into_owned(),
        1 | 2 => {
            if let Some((enc, skip)) = encoding_rs::Encoding::for_bom(body) {
                enc.decode(&body[skip..]).0.into_owned()
            } else {
                encoding_rs::UTF_16BE.decode(body).0.into_owned()
            }
        }
        3 => String::from_utf8_lossy(body).into_owned(),
        _ => return None,
    };
    let clean = text.trim_matches(['\0', ' ']).to_owned();
    (!clean.is_empty()).then_some(clean)
}

fn parse_ogg(buf: &[u8], out: &mut AudioData) {
    if buf.len() < 58 || &buf[0..4] != b"OggS" {
        return;
    }
    if let Some(pos) = buf.windows(7).position(|w| w == b"\x01vorbis")
        && pos + 16 <= buf.len()
    {
        out.format = "OGG Vorbis".into();
        out.channels = Some(u16::from(buf[pos + 11]));
        out.sample_rate = Some(u32::from_le_bytes(
            buf[pos + 12..pos + 16].try_into().unwrap(),
        ));
    } else if let Some(pos) = buf.windows(8).position(|w| w == b"OpusHead")
        && pos + 16 <= buf.len()
    {
        out.format = "OGG Opus".into();
        out.channels = Some(u16::from(buf[pos + 9]));
        out.sample_rate = Some(48_000);
    }
}

fn parse_m4a(buf: &[u8], total_size: u64, out: &mut AudioData) {
    if let Some(pos) = buf.windows(4).position(|w| w == b"mvhd")
        && pos + 24 <= buf.len()
    {
        let version = buf[pos + 4];
        if version == 0 && pos + 24 <= buf.len() {
            let timescale = u32::from_be_bytes(buf[pos + 16..pos + 20].try_into().unwrap());
            let duration = u32::from_be_bytes(buf[pos + 20..pos + 24].try_into().unwrap());
            if timescale > 0 {
                let secs = f64::from(duration) / f64::from(timescale);
                out.duration_secs = Some(secs);
                if secs > 0.5 {
                    out.bitrate_kbps = Some(((total_size as f64 * 8.0 / secs) / 1000.0) as u32);
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Binary Magic Signature Detection
// ---------------------------------------------------------------------------

pub(super) fn detect_magic(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(b"MZ") {
        return "PE / Windows Executable";
    }
    if bytes.starts_with(b"\x7fELF") {
        return "ELF Executable / Object";
    }
    if bytes.starts_with(b"SQLite format 3\0") {
        return "SQLite 3 Database";
    }
    if bytes.starts_with(b"\x00asm") {
        return "WebAssembly Module (WASM)";
    }
    if bytes.starts_with(b"%PDF-") {
        return "PDF Document";
    }
    if bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(b"PK\x05\x06") {
        return "ZIP / Office Archive";
    }
    if bytes.starts_with(&[0x1f, 0x8b]) {
        return "GZIP Compressed Data";
    }
    if bytes.starts_with(b"7z\xbc\xaf\x27\x1c") {
        return "7-Zip Archive";
    }
    if bytes.starts_with(b"Rar!\x1a\x07") {
        return "RAR Archive";
    }
    if bytes.starts_with(&[0x28, 0xb5, 0x2f, 0xfd]) {
        return "Zstandard Archive";
    }
    if bytes.starts_with(b"\xfd7zXZ\x00") {
        return "XZ Compressed Data";
    }
    if bytes.starts_with(b"BZh") {
        return "BZip2 Compressed Data";
    }
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
        return "PNG Image";
    }
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        return "JPEG Image";
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return "GIF Image";
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return "WebP Image";
    }
    if bytes.starts_with(b"dex\n") {
        return "Android DEX Bytecode";
    }
    if bytes.starts_with(&[0xca, 0xfe, 0xba, 0xbe]) {
        return "Java Class / Mach-O Universal";
    }
    if bytes.starts_with(&[0xcf, 0xfa, 0xed, 0xfe]) || bytes.starts_with(&[0xfe, 0xed, 0xfa, 0xcf])
    {
        return "Mach-O Binary";
    }
    if bytes.starts_with(b"wOF2") {
        return "WOFF2 Font";
    }
    if bytes.starts_with(b"OTTO") || bytes.starts_with(&[0x00, 0x01, 0x00, 0x00]) {
        return "TrueType / OpenType Font";
    }
    "Binary Data"
}

// ---------------------------------------------------------------------------
// Unified Decode Entry Point
// ---------------------------------------------------------------------------

pub(super) fn decode(
    path: &Path,
    name: &str,
    page: u32,
    raw: bool,
) -> Result<(Info, String, bool)> {
    let size = path.metadata()?.len();
    let ext = crate::media::ext(name);
    let mut info = Info {
        size,
        lang: highlight::Lang::detect(name),
        ..Default::default()
    };
    let kind = ext.as_str();
    let absolute = path.to_str().context("file path")?;
    let normal = absolute.strip_prefix(r"\\?\").unwrap_or(absolute);
    ensure!(!normal.starts_with(r"\\") && !normal.starts_with(r"UNC\"));

    // 1. Visual raster media, animated GIFs, PDF, and video contact sheets.
    let visual = match kind {
        "pdf" => {
            ensure!(size <= 128 * 1024 * 1024, "PDF exceeds 128 MiB");
            let v = pdf(normal, page)?;
            info.kind = format!("PDF · {} {}", v.pages, tr("页", "pages"));
            Some(v)
        }
        "gif" if size <= 24 * 1024 * 1024 => decode_gif(path)
            .inspect(|v| {
                info.kind = format!(
                    "GIF · {} × {} · {} {}",
                    v.orig_size[0],
                    v.orig_size[1],
                    v.frames.len(),
                    tr("帧", "frames")
                );
            })
            .or_else(|| {
                crate::media::read(normal).ok().map(|img| {
                    info.kind = format!("GIF · {} × {}", img.width(), img.height());
                    Visual::from_image(img, 0, 1, false)
                })
            }),
        "png" | "jpg" | "jpeg" | "bmp" | "webp" | "ico" | "tif" | "tiff" | "pnm" | "ppm"
        | "pgm" | "tga"
            if size <= 48 * 1024 * 1024 =>
        {
            crate::media::read(normal).ok().map(|img| {
                info.kind = format!(
                    "{} · {} × {}",
                    ext.to_uppercase(),
                    img.width(),
                    img.height()
                );
                Visual::from_image(img, 0, 1, false)
            })
        }
        _ if crate::media::video(name) && size <= 1024 * 1024 * 1024 => {
            crate::media::video_sheet(normal, None)
                .ok()
                .map(|(img, _)| {
                    let mut v = Visual::from_image(img, 0, 1, false);
                    v.caption = tr("6 帧缩略图预览", "6-frame contact sheet").into();
                    info.kind = format!(
                        "{} · {}",
                        ext.to_uppercase(),
                        tr("视频帧预览", "Video sheet")
                    );
                    v
                })
        }
        _ => None,
    };
    if let Some(visual) = visual {
        info.rich = Some(RichView::Visual(visual));
        if info.kind.is_empty() {
            info.kind = ext.to_uppercase();
        }
        return Ok((info, String::new(), false));
    }

    // 2. Audio files (WAV, MP3, FLAC, OGG, M4A) — rich metadata & WAV waveform player.
    if crate::media::audio(name) && size <= 256 * 1024 * 1024 {
        let audio = decode_audio(path, kind, size);
        info.kind = format!(
            "{} · {}",
            audio.format,
            audio
                .duration_secs
                .map_or_else(|| tr("音频", "Audio").into(), format_duration)
        );
        info.transformed = true;
        info.rich = Some(RichView::Audio(audio));
        return Ok((info, String::new(), false));
    }

    // 3. Structured Office documents, spreadsheets, e-books & archives.
    let lower_name = name.to_ascii_lowercase();
    if !raw
        && (lower_name.ends_with(".tar.gz") || lower_name.ends_with(".tgz"))
        && size <= 64 * 1024 * 1024
        && let Ok(file) = File::open(path)
        && let Ok((arch, plain, limited)) = parse_tar_stream(
            flate2::read::GzDecoder::new(BufReader::new(file)),
            path,
            "TAR.GZ",
        )
    {
        info.kind = format!("TAR.GZ · {} {}", arch.total_files, tr("个文件", "files"));
        info.transformed = true;
        info.rich = Some(RichView::Archive(arch));
        return Ok((info, plain, limited));
    }
    if !raw
        && kind == "tar"
        && size <= 64 * 1024 * 1024
        && let Ok(file) = File::open(path)
        && let Ok((arch, plain, limited)) = parse_tar_stream(BufReader::new(file), path, "TAR")
    {
        info.kind = format!("TAR · {} {}", arch.total_files, tr("个文件", "files"));
        info.transformed = true;
        info.rich = Some(RichView::Archive(arch));
        return Ok((info, plain, limited));
    }
    if !raw
        && kind == "gz"
        && size <= 32 * 1024 * 1024
        && let Ok(file) = File::open(path)
    {
        let dec = flate2::read::GzDecoder::new(BufReader::new(file));
        let mut buf = Vec::with_capacity(MAX_BYTES.min(64 * 1024));
        if dec.take(MAX_BYTES as u64 + 1).read_to_end(&mut buf).is_ok() && !buf.is_empty() {
            let limited = buf.len() > MAX_BYTES;
            if limited {
                buf.truncate(MAX_BYTES);
            }
            if let Some((text, codec)) = decode_text(&buf, limited) {
                info.kind = format!("GZIP · {codec}");
                info.transformed = true;
                return Ok((info, text, limited));
            }
        }
    }

    if !raw && size <= 64 * 1024 * 1024 {
        match kind {
            "xlsx" => {
                if let Ok((table, plain, limited)) = office::parse_xlsx(path) {
                    info.kind =
                        format!("XLSX · {} {}", table.sheets.len(), tr("个工作表", "sheets"));
                    info.transformed = true;
                    info.rich = Some(RichView::Table(table));
                    return Ok((info, plain, limited));
                }
            }
            "ods" => {
                if let Ok((table, plain, limited)) = office::parse_ods(path) {
                    info.kind =
                        format!("ODS · {} {}", table.sheets.len(), tr("个工作表", "sheets"));
                    info.transformed = true;
                    info.rich = Some(RichView::Table(table));
                    return Ok((info, plain, limited));
                }
            }
            "docx" => {
                if let Ok((doc, plain, limited)) = office::parse_docx(path, name) {
                    info.kind = doc.subtitle.clone();
                    info.transformed = true;
                    info.rich = Some(RichView::Document(doc));
                    return Ok((info, plain, limited));
                }
            }
            "pptx" => {
                if let Ok((doc, plain, limited)) = office::parse_pptx(path, name) {
                    info.kind = doc.subtitle.clone();
                    info.transformed = true;
                    info.rich = Some(RichView::Document(doc));
                    return Ok((info, plain, limited));
                }
            }
            "odt" | "odp" => {
                if let Ok((doc, plain, limited)) = office::parse_odf_doc(path, name, kind == "odp")
                {
                    info.kind = doc.subtitle.clone();
                    info.transformed = true;
                    info.rich = Some(RichView::Document(doc));
                    return Ok((info, plain, limited));
                }
            }
            "epub" => {
                if let Ok((doc, plain, limited)) = office::parse_epub(path, name) {
                    info.kind = doc.subtitle.clone();
                    info.transformed = true;
                    info.rich = Some(RichView::Document(doc));
                    return Ok((info, plain, limited));
                }
            }
            "zip" | "jar" | "apk" | "xpi" | "vsix" => {
                if let Ok((arch, plain, limited)) = parse_zip_archive(path, kind) {
                    info.kind = format!(
                        "{} · {} {}",
                        ext.to_uppercase(),
                        arch.total_files,
                        tr("个文件", "files")
                    );
                    info.transformed = true;
                    info.rich = Some(RichView::Archive(arch));
                    return Ok((info, plain, limited));
                }
            }
            _ => {}
        }
    }

    // 4. Text-based files (source code, CSV/TSV, JSON/JSONC/JSONL, SVG, HTML, Markdown, plain text).
    let mut bytes = Vec::with_capacity(size.min(MAX_BYTES as u64) as usize);
    File::open(path)?
        .take(MAX_BYTES as u64)
        .read_to_end(&mut bytes)?;
    let limited = size > bytes.len() as u64;
    if let Some((mut body, codec)) = decode_text(&bytes, limited) {
        info.kind = if let Some(lang_label) = info.lang.label() {
            format!("{lang_label} · {codec}")
        } else {
            codec.into()
        };
        if !raw
            && matches!(kind, "csv" | "tsv")
            && let Some((table, clipped)) = office::parse_csv(&body, kind == "tsv")
        {
            let sheet = &table.sheets[0];
            info.kind = format!(
                "{} · {} × {} · {codec}",
                ext.to_uppercase(),
                sheet.rows.len(),
                sheet.headers.len()
            );
            info.rich = Some(RichView::Table(table));
            return Ok((info, body, limited || clipped));
        }
        if !raw
            && matches!(kind, "json" | "jsonc" | "jsonl" | "ndjson")
            && let Some((json_data, pretty)) = parse_json_data(&body, kind)
        {
            info.kind = format!(
                "{} · {} {} · {codec}",
                ext.to_uppercase(),
                json_data.total_nodes,
                tr("节点", "nodes")
            );
            if let Some(pretty) = pretty {
                body = pretty;
            }
            info.rich = Some(RichView::Json(json_data));
            return Ok((info, body, limited));
        }
        if !raw
            && kind == "svg"
            && let Some(svg_doc) = svg::SvgDoc::parse(&body)
        {
            info.kind = format!(
                "SVG · {:.0} × {:.0}",
                svg_doc.view_box.width(),
                svg_doc.view_box.height()
            );
            info.rich = Some(RichView::Svg(svg_doc));
            return Ok((info, body, limited));
        }
        if !raw
            && matches!(kind, "html" | "htm")
            && let Some(doc) = office::parse_html_document(&body, name)
        {
            info.kind = format!("HTML · {codec}");
            info.rich = Some(RichView::Document(doc));
            return Ok((info, body, limited));
        }
        return Ok((info, body, limited));
    }

    // 5. Binary fallback -> color-coded Hex Inspector + text dump for selection/copy.
    let hex_len = bytes.len().min(MAX_HEX_BYTES);
    let sig = detect_magic(&bytes[..hex_len]);
    let mut dump = String::new();
    info.kind = format!("{} · {}", sig, tr("十六进制", "Hex"));
    info.transformed = true;
    for (i, line) in bytes[..hex_len.min(8192)].chunks(16).enumerate() {
        let _ = write!(dump, "{:08X}   ", i * 16);
        for byte in line {
            let _ = write!(dump, "{byte:02X} ");
        }
        for _ in line.len()..16 {
            dump.push_str("   ");
        }
        dump.push_str("  ");
        for &byte in line {
            dump.push(if byte.is_ascii_graphic() {
                byte as char
            } else {
                '.'
            });
        }
        dump.push('\n');
    }
    info.rich = Some(RichView::Hex(HexData {
        signature: sig,
        bytes: bytes[..hex_len].to_vec(),
        total_size: size,
        hovered_offset: None,
    }));
    Ok((info, dump, size > hex_len as u64))
}

pub(super) fn format_duration(secs: f64) -> String {
    let total = secs.max(0.).round() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

pub(super) fn format_size(n: u64) -> String {
    if n < 1024 {
        format!("{n} B")
    } else if n < 1024 * 1024 {
        format!("{:.1} KiB", n as f64 / 1024.)
    } else if n < 1024 * 1024 * 1024 {
        format!("{:.1} MiB", n as f64 / 1048576.)
    } else {
        format!("{:.2} GiB", n as f64 / 1073741824.)
    }
}

pub(super) fn decode_text(bytes: &[u8], limited: bool) -> Option<(String, &'static str)> {
    let (s, codec) = if let Some((encoding, skip)) = encoding_rs::Encoding::for_bom(bytes) {
        let mut data = &bytes[skip..];
        if limited && encoding != encoding_rs::UTF_8 && data.len() >= 2 {
            let last = &data[data.len() - 2..];
            let high = if encoding == encoding_rs::UTF_16LE {
                last[1]
            } else {
                last[0]
            };
            if (0xd8..=0xdb).contains(&high) {
                data = &data[..data.len() - 2];
            }
        }
        (
            encoding
                .decode_without_bom_handling_and_without_replacement(data)?
                .into_owned(),
            encoding.name(),
        )
    } else {
        match std::str::from_utf8(bytes) {
            Ok(s) => (s.to_owned(), "UTF-8"),
            Err(e) if limited && e.error_len().is_none() => (
                std::str::from_utf8(&bytes[..e.valid_up_to()])
                    .ok()?
                    .to_owned(),
                "UTF-8",
            ),
            Err(_) => (
                encoding_rs::GBK
                    .decode_without_bom_handling_and_without_replacement(bytes)?
                    .into_owned(),
                "GBK",
            ),
        }
    };
    (!s.chars()
        .any(|c| c.is_control() && !matches!(c, '\r' | '\n' | '\t' | '\x0c')))
    .then_some((s, codec))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn encodings_binary_and_delimited_fields() {
        assert_eq!(decode_text(&[255, 254, 0x2d, 0x4e], false).unwrap().0, "中");
        assert_eq!(
            decode_text(&[0xd6, 0xd0, 0xce, 0xc4], false).unwrap().0,
            "中文"
        );
        assert!(decode_text(b"MZ\0\0", false).is_none());
        let (table, cut) = office::parse_csv("a,b\n1,\"A,B\"", false).unwrap();
        assert!(!cut);
        assert_eq!(table.sheets[0].headers, ["a", "b"]);
        assert_eq!(table.sheets[0].rows[0], ["1", "A,B"]);
    }

    #[test]
    fn archive_and_pdf_are_previewed_in_process() -> Result<()> {
        use std::io::Write;
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("doc.docx");
        let mut zip = zip::ZipWriter::new(File::create(&path)?);
        zip.start_file(
            "word/document.xml",
            zip::write::SimpleFileOptions::default(),
        )?;
        zip.write_all(b"<w:document><w:p><w:r><w:t>Local only</w:t></w:r></w:p></w:document>")?;
        drop(zip.finish()?);
        let (info, doc, cut) = decode(&path, "doc.docx", 0, false)?;
        assert!(info.transformed && !cut);
        assert_eq!(doc.trim(), "Local only");
        assert!(matches!(info.rich, Some(RichView::Document(_))));
        let (arch, plain, _) = parse_zip_archive(&path, "zip")?;
        assert_eq!(plain.trim(), "word/document.xml");
        assert_eq!(arch.total_files, 1);

        let path = temp.path().join("two pages.pdf");
        let mut data = String::from("%PDF-1.4\n");
        let mut offsets = Vec::new();
        for (index, body) in [
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 80 40] /Resources << >> >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 40 80] /Resources << >> >>",
        ]
        .iter()
        .enumerate()
        {
            offsets.push(data.len());
            data.push_str(&format!("{} 0 obj\n{body}\nendobj\n", index + 1));
        }
        let start = data.len();
        data.push_str("xref\n0 5\n0000000000 65535 f \n");
        for offset in offsets {
            data.push_str(&format!("{offset:010} 00000 n \n"));
        }
        data.push_str(&format!(
            "trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n"
        ));
        std::fs::write(&path, data)?;
        let first = pdf(path.to_str().unwrap(), 0)?;
        assert_eq!(first.pages, 2);
        assert_eq!(first.pixels.unwrap().size, [1920, 960]);
        let last = pdf(path.to_str().unwrap(), 1)?;
        assert_eq!(last.pixels.unwrap().size, [960, 1920]);
        assert!(pdf(path.to_str().unwrap(), 2).is_err());
        Ok(())
    }

    #[test]
    fn syntax_highlighter_handles_multiline_state_and_languages() {
        let lines = vec![
            "/* start comment".into(),
            "   still comment */ fn main() {".into(),
            "    let x: usize = 42; // trailing".into(),
            "}".into(),
        ];
        let states = highlight::line_states(highlight::Lang::Rust, &lines);
        assert_eq!(
            states,
            [
                highlight::LineState::Normal,
                highlight::LineState::BlockComment,
                highlight::LineState::Normal,
                highlight::LineState::Normal,
            ]
        );
        let toks = highlight::tokenize_line(highlight::Lang::Rust, states[1], &lines[1]);
        assert_eq!(toks[0].1, highlight::Token::Comment);
        assert!(toks.iter().any(|(_, t)| *t == highlight::Token::Keyword));
        let json_toks = highlight::tokenize_line(
            highlight::Lang::Json,
            highlight::LineState::Normal,
            r#"  "enabled": true, "count": 12"#,
        );
        assert!(json_toks.iter().any(|(_, t)| *t == highlight::Token::Key));
        assert!(
            json_toks
                .iter()
                .any(|(_, t)| *t == highlight::Token::Keyword)
        );
        assert!(
            json_toks
                .iter()
                .any(|(_, t)| *t == highlight::Token::Number)
        );
    }

    #[test]
    fn xlsx_preserves_sheet_names_sparse_columns_multiline_strings_and_dates() -> Result<()> {
        use std::io::Write;
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("budget.xlsx");
        let mut zip = zip::ZipWriter::new(File::create(&path)?);
        let opts = zip::write::SimpleFileOptions::default();

        zip.start_file("xl/workbook.xml", opts)?;
        zip.write_all(
            r#"<workbook xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
                <sheets><sheet name="预算明细" sheetId="1" r:id="rId1"/></sheets>
            </workbook>"#
                .as_bytes(),
        )?;
        zip.start_file("xl/_rels/workbook.xml.rels", opts)?;
        zip.write_all(
            br#"<Relationships>
                <Relationship Id="rId1" Target="worksheets/sheet1.xml"/>
            </Relationships>"#,
        )?;
        zip.start_file("xl/sharedStrings.xml", opts)?;
        zip.write_all(
            r#"<sst>
                <si><t>第一行&#10;第二行</t></si>
                <si><t>总计</t></si>
            </sst>"#
                .as_bytes(),
        )?;
        zip.start_file("xl/styles.xml", opts)?;
        zip.write_all(
            br#"<styleSheet>
                <cellXfs>
                    <xf numFmtId="0"/>
                    <xf numFmtId="14"/>
                </cellXfs>
            </styleSheet>"#,
        )?;
        zip.start_file("xl/worksheets/sheet1.xml", opts)?;
        zip.write_all(
            r#"<worksheet><sheetData>
                <row r="1">
                    <c r="A1" t="inlineStr"><is><t>项目</t></is></c>
                    <c r="C1" t="inlineStr"><is><t>金额</t></is></c>
                    <c r="D1" t="inlineStr"><is><t>日期</t></is></c>
                </row>
                <row r="2">
                    <c r="A2" t="s"><v>0</v></c>
                    <c r="C2"><v>6500</v></c>
                    <c r="D2" s="1"><v>45658</v></c>
                </row>
                <row r="3">
                    <c r="A3" t="s"><v>1</v></c>
                    <c r="B3" t="b"><v>1</v></c>
                    <c r="C3"><v>6500</v></c>
                </row>
            </sheetData></worksheet>"#
                .as_bytes(),
        )?;
        drop(zip.finish()?);

        let (info, _, limited) = decode(&path, "budget.xlsx", 0, false)?;
        assert!(!limited);
        let Some(RichView::Table(table)) = info.rich else {
            panic!("expected Table view");
        };
        assert_eq!(table.sheets.len(), 1);
        let sheet = &table.sheets[0];
        assert_eq!(sheet.name, "预算明细");
        assert_eq!(sheet.headers, ["项目", "", "金额", "日期"]);
        assert_eq!(sheet.rows[0][0], "第一行\n第二行");
        assert_eq!(sheet.rows[0][1], "");
        assert_eq!(sheet.rows[0][2], "6500");
        assert_eq!(sheet.rows[0][3], "2025-01-01");
        assert_eq!(sheet.rows[1][0], "总计");
        assert_eq!(sheet.rows[1][1], "TRUE");
        Ok(())
    }

    #[test]
    fn pptx_extracts_slides_tables_and_notes() -> Result<()> {
        use std::io::Write;
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("deck.pptx");
        let mut zip = zip::ZipWriter::new(File::create(&path)?);
        let opts = zip::write::SimpleFileOptions::default();

        zip.start_file("ppt/slides/slide1.xml", opts)?;
        zip.write_all(
            br#"<p:sld xmlns:p="p" xmlns:a="a"><p:cSld><p:spTree>
                <p:sp><p:nvSpPr><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr>
                    <p:txBody><a:p><a:r><a:t>Overview</a:t></a:r></a:p></p:txBody>
                </p:sp>
                <p:sp><p:txBody><a:p><a:r><a:t>Bullet item</a:t></a:r></a:p></p:txBody></p:sp>
            </p:spTree></p:cSld></p:sld>"#,
        )?;
        zip.start_file("ppt/notesSlides/notesSlide1.xml", opts)?;
        zip.write_all(br#"<notes><p><t>Mention latency metrics</t></p></notes>"#)?;
        drop(zip.finish()?);

        let (info, plain, _) = decode(&path, "deck.pptx", 0, false)?;
        let Some(RichView::Document(doc)) = info.rich else {
            panic!("expected Document view");
        };
        assert!(doc.slides);
        assert_eq!(doc.sections.len(), 1);
        assert!(doc.sections[0].title.contains("Overview"));
        assert_eq!(
            doc.sections[0].notes.as_deref(),
            Some("Mention latency metrics")
        );
        assert!(plain.contains("Bullet item"));
        Ok(())
    }

    #[test]
    fn rich_formats_decode_and_render_across_dark_and_light_themes() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();

        // 1. SVG
        let svg_path = root.join("icon.svg");
        std::fs::write(
            &svg_path,
            r##"<svg viewBox="0 0 100 100" xmlns="http://www.w3.org/2000/svg">
                <rect x="10" y="10" width="80" height="80" rx="8" fill="#4ceca7" stroke="currentColor" stroke-width="2"/>
                <circle cx="50" cy="50" r="20" fill="rgba(255, 136, 81, 0.8)"/>
                <path d="M20 80 Q50 20 80 80 Z" fill="none" stroke="#ffffff" stroke-width="3"/>
            </svg>"##,
        )?;
        // 2. JSONC
        let json_path = root.join("config.jsonc");
        std::fs::write(
            &json_path,
            "// comment\n{\"name\":\"codex\",\"ports\":[80,443],\"ok\":true}\n",
        )?;
        // 3. HTML (ensure scripts are stripped!)
        let html_path = root.join("page.html");
        std::fs::write(
            &html_path,
            "<html><head><title>Doc</title><script>alert(1)</script></head><body><h1>Hello</h1><p>Safe <b>text</b></p></body></html>",
        )?;
        // 4. WAV PCM audio
        let wav_path = root.join("tone.wav");
        let mut wav = Vec::new();
        let samples = 1600u32;
        let data_len = samples * 2;
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_len).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&1u16.to_le_bytes()); // mono
        wav.extend_from_slice(&16000u32.to_le_bytes());
        wav.extend_from_slice(&32000u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_len.to_le_bytes());
        for i in 0..samples {
            let v = ((i as f32 * 0.2).sin() * 12000.0) as i16;
            wav.extend_from_slice(&v.to_le_bytes());
        }
        std::fs::write(&wav_path, &wav)?;
        // 5. Binary SQLite header
        let bin_path = root.join("store.db");
        let mut db_bytes = b"SQLite format 3\0".to_vec();
        db_bytes.extend_from_slice(&[0u8; 48]);
        std::fs::write(&bin_path, &db_bytes)?;
        // 6. Markdown with YAML frontmatter + headings + scoped local image
        let png_path = root.join("pic.png");
        image::RgbaImage::from_pixel(16, 16, image::Rgba([76, 236, 167, 255])).save(&png_path)?;
        let md_path = root.join("readme.md");
        std::fs::write(
            &md_path,
            "---\ntitle: Demo\nauthor: Codex\n---\n# Intro\n\n![sample](pic.png)\n\n## Details\n\nBody text.\n",
        )?;

        let svg_info = decode(&svg_path, "icon.svg", 0, false)?.0;
        assert!(matches!(svg_info.rich, Some(RichView::Svg(ref s)) if s.shape_count == 3));

        let json_info = decode(&json_path, "config.jsonc", 0, false)?.0;
        assert!(matches!(json_info.rich, Some(RichView::Json(ref j)) if j.total_nodes >= 5));

        let html_info = decode(&html_path, "page.html", 0, false)?.0;
        let Some(RichView::Document(ref hdoc)) = html_info.rich else {
            panic!("expected HTML Document view");
        };
        assert_eq!(hdoc.title, "Doc");
        let mut html_plain = String::new();
        for b in &hdoc.sections[0].blocks {
            if let office::DocBlock::Paragraph { runs } = b {
                for r in runs {
                    html_plain.push_str(&r.text);
                }
            }
        }
        assert!(html_plain.contains("Safe") && !html_plain.contains("alert"));

        let audio_info = decode(&wav_path, "tone.wav", 0, false)?.0;
        assert!(matches!(
            audio_info.rich,
            Some(RichView::Audio(ref a)) if a.playable_wav && a.waveform.len() == 72
        ));

        let bin_info = decode(&bin_path, "store.db", 0, false)?.0;
        assert!(matches!(
            bin_info.rich,
            Some(RichView::Hex(ref h)) if h.signature == "SQLite 3 Database"
        ));

        // Render every preview type headlessly in both dark and light modes.
        for file in [
            "icon.svg",
            "config.jsonc",
            "page.html",
            "tone.wav",
            "store.db",
            "readme.md",
        ] {
            let hit = FileHit::new(file, None, "").unwrap();
            let mut preview = Preview::read(root, &hit)?;
            for dark in [true, false] {
                let ctx = Context::default();
                fonts(&ctx);
                ctx.set_visuals(if dark {
                    Visuals::dark()
                } else {
                    Visuals::light()
                });
                let _ = ctx.run(
                    RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(680., 520.))),
                        ..Default::default()
                    },
                    |ctx| {
                        CentralPanel::default().show(ctx, |ui| {
                            let mut out = String::new();
                            preview.body(ui, Some(&mut out));
                        });
                    },
                );
            }
        }
        Ok(())
    }
}
