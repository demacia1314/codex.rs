//! Bounded, read-only preview decoders. No archive extraction, active content or URLs.
use super::*;
use std::{fmt::Write as _, fs::File, io::BufReader};
use windows::{
    Data::Pdf::{PdfDocument, PdfPageRenderOptions},
    Storage::{
        StorageFile,
        Streams::{DataReader, InMemoryRandomAccessStream},
    },
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
    core::HSTRING,
};

pub(super) struct Visual {
    pixels: Option<ColorImage>,
    handle: Option<TextureHandle>,
    pub page: u32,
    pub pages: u32,
    pub(super) zoom: f32,
}

impl Visual {
    fn new(img: image::DynamicImage, page: u32, pages: u32) -> Self {
        let image = if img.width().max(img.height()) > 2048 {
            img.thumbnail(2048, 2048)
        } else {
            img
        };
        let buf = image.into_rgba8();
        Self {
            pixels: Some(ColorImage::from_rgba_unmultiplied(
                [buf.width() as usize, buf.height() as usize],
                &buf,
            )),
            handle: None,
            page,
            pages,
            zoom: 1.,
        }
    }

    pub fn show(&mut self, ui: &mut Ui, name: &str) -> Option<u32> {
        if let Some(pixels) = self.pixels.take() {
            self.handle = Some(ui.ctx().load_texture(
                "file-preview",
                pixels,
                TextureOptions::LINEAR,
            ));
        }
        let handle = self.handle.as_ref()?;
        let mut next = None;
        ui.horizontal_wrapped(|ui| {
            if self.pages > 1 {
                if ui
                    .add_enabled(
                        self.page > 0,
                        crate::widgets::Button::new(icon(Icon::ChevronLeft, 15.)),
                    )
                    .clicked()
                {
                    next = Some(self.page.saturating_sub(1));
                }
                let mut page = self.page + 1;
                let edit = ui
                    .add(
                        DragValue::new(&mut page)
                            .range(1..=self.pages)
                            .update_while_editing(false),
                    )
                    .on_hover_text(tr("输入页码", "Go to page"));
                if edit.changed() {
                    next = Some(page.saturating_sub(1));
                }
                ui.weak(format!("/ {}", self.pages));
                if ui
                    .add_enabled(
                        self.page + 1 < self.pages,
                        crate::widgets::Button::new(icon(Icon::ChevronRight, 15.)),
                    )
                    .clicked()
                {
                    next = Some(self.page + 1);
                }
                ui.separator();
            }
            if ui.pixel_button("−").clicked() {
                self.zoom = (self.zoom / 1.25).max(0.25);
            }
            if ui.pixel_button(tr("适应", "Fit")).clicked() {
                self.zoom = 1.;
            }
            if ui.pixel_button("+").clicked() {
                self.zoom = (self.zoom * 1.25).min(8.);
            }
            ui.weak(format!("{:.0}%", self.zoom * 100.));
        });
        let available = vec2(
            (ui.available_width() - 12.).max(32.),
            ui.available_height().max(32.),
        );
        let native = handle.size_vec2();
        let size =
            native * (available.x / native.x).min(available.y / native.y).min(1.) * self.zoom;
        ScrollArea::both()
            .id_salt(("visual", name, self.page))
            .auto_shrink([false, false])
            .max_height(available.y)
            .show(ui, |ui| {
                let (slot, _) = ui.allocate_exact_size(size.max(available), Sense::hover());
                let rect = Rect::from_center_size(slot.center(), size);
                ui.painter()
                    .rect_filled(slot, 2, muted(ui).gamma_multiply(0.055));
                ui.painter().image(
                    handle.id(),
                    rect,
                    Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                    Color32::WHITE,
                );
            });
        next
    }
}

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

// Windows.Data.Pdf can unload a D3D11 device after the GUI's DXGI device
// has shut down. Keep those lifetimes in different processes. The worker
// reads one local file, writes the encoded page to a pipe and never starts
// the application, engine, network or settings service.
pub(crate) fn pdf_worker() -> Result<()> {
    use std::io::Write;
    let mut request = Vec::new();
    std::io::stdin()
        .lock()
        .take(32773)
        .read_to_end(&mut request)?;
    ensure!((5..=32772).contains(&request.len()));
    let page = u32::from_le_bytes(request[..4].try_into()?);
    let name = std::str::from_utf8(&request[4..])?;
    let file = Path::new(name);
    ensure!(
        name.as_bytes().get(1) == Some(&b':')
            && file.is_absolute()
            && file
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
            && !name[2..].contains(':')
            && !name.chars().any(char::is_control)
    );
    let meta = file.metadata()?;
    ensure!(meta.is_file() && meta.len() <= 128 * 1024 * 1024);
    let (pages, bytes) = render_pdf(name, page)?;
    let mut out = std::io::stdout().lock();
    out.write_all(&pages.to_le_bytes())?;
    out.write_all(&bytes)?;
    out.flush()?;
    Ok(())
}

#[cfg(not(test))]
async fn isolated_pdf(path: &str, page: u32) -> Result<(u32, Vec<u8>)> {
    use tokio::io::AsyncWriteExt;
    let mut child = tokio::process::Command::new(std::env::current_exe()?)
        .arg("--pdf-page")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(0x08000000)
        .kill_on_drop(true)
        .spawn()?;
    let mut input = child.stdin.take().context("PDF input")?;
    input.write_all(&page.to_le_bytes()).await?;
    input.write_all(path.as_bytes()).await?;
    drop(input);
    let mut out = child.stdout.take().context("PDF output")?;
    let pages = out.read_u32_le().await?;
    ensure!(page < pages);
    let mut bytes = Vec::new();
    out.take(24 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .await?;
    ensure!(!bytes.is_empty() && bytes.len() <= 24 * 1024 * 1024);
    ensure!(
        child.wait().await?.success(),
        "PDF renderer exited unexpectedly"
    );
    Ok((pages, bytes))
}

fn pdf(path: &str, page: u32) -> Result<Visual> {
    #[cfg(test)]
    let (pages, bytes) = render_pdf(path, page)?;
    #[cfg(not(test))]
    let (pages, bytes) = tokio::runtime::Handle::current().block_on(async {
        tokio::time::timeout(Duration::from_secs(18), isolated_pdf(path, page)).await
    })??;
    let mut bitmap = image::load_from_memory(&bytes)?;
    // WinRT may apply the display scale in addition to the requested logical size.
    if bitmap.width().max(bitmap.height()) > 1920 {
        bitmap = bitmap.thumbnail(1920, 1920);
    }
    Ok(Visual::new(bitmap, page, pages))
}

#[derive(Default)]
pub(super) struct Info {
    pub kind: String,
    pub size: u64,
    pub visual: Option<Visual>,
    pub transformed: bool,
}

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
        ..Default::default()
    };
    let kind = ext.as_str();
    let absolute = path.to_str().context("file path")?;
    let normal = absolute.strip_prefix(r"\\?\").unwrap_or(absolute);
    ensure!(!normal.starts_with(r"\\") && !normal.starts_with(r"UNC\"));
    let visual = match kind {
        "pdf" => {
            ensure!(size <= 128 * 1024 * 1024, "PDF exceeds 128 MiB");
            Some(pdf(normal, page)?)
        }
        "png" | "jpg" | "jpeg" | "bmp" | "gif" | "webp" | "ico" | "tif" | "tiff" | "pnm"
        | "ppm" | "pgm" | "tga"
            if size <= 48 * 1024 * 1024 =>
        {
            crate::media::read(normal).ok().map(|img| {
                info.kind = format!(
                    "{}  ·  {} × {}",
                    ext.to_uppercase(),
                    img.width(),
                    img.height()
                );
                Visual::new(img, 0, 1)
            })
        }
        _ if crate::media::video(name) && size <= 1024 * 1024 * 1024 => {
            crate::media::video_sheet(normal, None)
                .ok()
                .map(|(img, _)| Visual::new(img, 0, 1))
        }
        _ => None,
    };
    if let Some(visual) = visual {
        info.visual = Some(visual);
        if info.kind.is_empty() {
            info.kind = ext.to_uppercase();
        }
        return Ok((info, String::new(), false));
    }
    if !raw
        && matches!(
            kind,
            "zip"
                | "jar"
                | "docx"
                | "pptx"
                | "xlsx"
                | "odt"
                | "ods"
                | "odp"
                | "epub"
                | "apk"
                | "xpi"
                | "vsix"
        )
        && size <= 64 * 1024 * 1024
        && let Ok((doc, limited)) = archive(path, kind)
    {
        info.kind = format!("{} · {}", ext.to_uppercase(), tr("内容摘录", "Extract"));
        info.transformed = true;
        return Ok((info, doc, limited));
    }
    let mut bytes = Vec::with_capacity(size.min(MAX_BYTES as u64) as usize);
    File::open(path)?
        .take(MAX_BYTES as u64)
        .read_to_end(&mut bytes)?;
    let limited = size > bytes.len() as u64;
    if let Some((mut body, codec)) = decode_text(&bytes, limited) {
        info.kind = codec.into();
        if !raw
            && matches!(kind, "csv" | "tsv")
            && let Some((table, clipped)) = tabular(&body, kind == "tsv")
        {
            info.kind = format!("{} · {codec}", ext.to_uppercase());
            info.transformed = true;
            return Ok((info, table, limited || clipped));
        }
        if !raw
            && kind == "json"
            && body.lines().count() == 1
            && let Ok(value) = serde_json::from_str::<serde_json::Value>(&body)
            && let Ok(pretty) = serde_json::to_string_pretty(&value)
            && pretty.len() <= MAX_BYTES
        {
            info.kind = format!("JSON · {codec}");
            info.transformed = true;
            body = pretty;
        }
        return Ok((info, body, limited));
    }
    let mut dump = String::new();
    info.kind = tr("二进制 · 十六进制", "Binary · Hex").into();
    info.transformed = true;
    for (i, line) in bytes.chunks(16).take(512).enumerate() {
        write!(dump, "{:08X}   ", i * 16)?;
        for byte in line {
            write!(dump, "{byte:02X} ")?;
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
    Ok((info, dump, size > 8192))
}

fn decode_text(bytes: &[u8], limited: bool) -> Option<(String, &'static str)> {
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

fn tabular(body: &str, tsv: bool) -> Option<(String, bool)> {
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .delimiter(if tsv { b'\t' } else { b',' })
        .from_reader(body.as_bytes());
    let mut widths = [0; 24];
    let mut rows = Vec::new();
    for record in reader.records().take(1001) {
        let record = record.ok()?;
        if record.len() > 24 || record.iter().any(|f| f.chars().count() > 84) {
            return None;
        }
        let mut row = Vec::new();
        for (i, field) in record.iter().enumerate() {
            let value = field.replace(['\r', '\n'], " ");
            let len = value
                .chars()
                .map(|c| if c.is_ascii() { 1 } else { 2 })
                .sum::<usize>();
            widths[i] = widths[i].max(len);
            row.push((value, len));
        }
        rows.push(row);
    }
    let mut result = String::new();
    for (i, row) in rows.iter().take(1000).enumerate() {
        for (j, (field, len)) in row.iter().enumerate() {
            if j > 0 {
                result.push_str(" │ ");
            }
            result.push_str(field);
            result.extend(std::iter::repeat_n(' ', widths[j] - len));
        }
        result.push('\n');
        if i == 0 {
            result.push_str(
                &"─".repeat(widths.iter().sum::<usize>() + 3 * row.len().saturating_sub(1)),
            );
            result.push('\n');
        }
        if result.len() > MAX_BYTES {
            return Some((result, true));
        }
    }
    Some((result, rows.len() > 1000))
}

// Read selected XML parts only. Never resolve external references or run macros.
type Archive = zip::ZipArchive<BufReader<File>>;
fn part(archive: &mut Archive, key: &str, budget: &mut usize) -> Result<String> {
    let entry = archive.by_name(key)?;
    ensure!(entry.size() <= *budget as u64);
    let mut body = String::new();
    entry.take(*budget as u64 + 1).read_to_string(&mut body)?;
    ensure!(body.len() <= *budget);
    *budget -= body.len();
    Ok(body)
}

fn xml_text(src: &str, shared: &[&str], strings: bool) -> Result<String> {
    use quick_xml::{Reader, events::Event};
    let mut reader = Reader::from_str(src);
    let mut out = String::new();
    let mut indexed = false;
    let mut value = false;
    let mut capture = false;
    let mut depth = 0usize;
    loop {
        match reader.read_event()? {
            Event::Eof => break,
            Event::Start(tag) => {
                depth += 1;
                ensure!(depth < 256);
                match tag.local_name().as_ref() {
                    b"c" => {
                        indexed = tag
                            .try_get_attribute("t")?
                            .is_some_and(|t| t.value.as_ref() == b"s")
                    }
                    b"v" => value = true,
                    b"t" | b"p" | b"h" => capture = true,
                    _ => {}
                }
            }
            Event::Text(t) if value || capture => {
                let contents = t.decode()?;
                if value && indexed {
                    if let Some(s) = contents.parse::<usize>().ok().and_then(|n| shared.get(n)) {
                        out.push_str(s);
                    }
                } else if strings {
                    out.push_str(&contents.replace(['\r', '\n'], " "));
                } else {
                    out.push_str(&contents);
                }
            }
            Event::GeneralRef(r) if capture => {
                if let Some(c) = r.resolve_char_ref()? {
                    out.push(c);
                } else if let Some(s) = quick_xml::escape::resolve_xml_entity(&r.decode()?) {
                    out.push_str(s);
                }
            }
            Event::End(tag) => {
                depth = depth.saturating_sub(1);
                match tag.local_name().as_ref() {
                    b"t" => capture = false,
                    b"v" => value = false,
                    b"c" => {
                        indexed = false;
                        out.push('\t');
                    }
                    b"si" | b"row" => out.push('\n'),
                    b"p" | b"h" => {
                        capture = false;
                        out.push('\n');
                    }
                    _ => {}
                }
            }
            Event::Empty(t) => match t.local_name().as_ref() {
                b"br" => out.push('\n'),
                b"tab" | b"c" => out.push('\t'),
                _ => {}
            },
            _ => {}
        }
        ensure!(out.len() <= 4 * 1024 * 1024);
    }
    Ok(out)
}
fn archive(path: &Path, ext: &str) -> Result<(String, bool)> {
    let mut ar = Archive::new(BufReader::new(File::open(path)?))?;
    let mut budget = 4 * 1024 * 1024;
    let mut output = String::new();
    let mut limited = false;
    let mut keys = Vec::new();
    let mut shared = String::new();
    match ext {
        "docx" => keys.push("word/document.xml".to_owned()),
        "odt" | "ods" | "odp" => keys.push("content.xml".to_owned()),
        "pptx" | "xlsx" => {
            let prefix = if ext == "pptx" {
                "ppt/slides/slide"
            } else {
                "xl/worksheets/sheet"
            };
            let mut indexed = ar
                .file_names()
                .take(20_000)
                .flatten()
                .filter_map(|name| {
                    let number = name
                        .strip_prefix(prefix)?
                        .strip_suffix(".xml")?
                        .parse::<u32>()
                        .ok()?;
                    Some((number, name.into_owned()))
                })
                .collect::<Vec<_>>();
            indexed.sort_by_key(|e| e.0);
            limited = indexed.len() > 64 || ar.len() > 20_000;
            keys.extend(indexed.into_iter().take(64).map(|e| e.1));
            if ext == "xlsx" && ar.index_for_name("xl/sharedStrings.xml").is_some() {
                shared = xml_text(
                    &part(&mut ar, "xl/sharedStrings.xml", &mut budget)?,
                    &[],
                    true,
                )?;
            }
        }
        _ => {
            for name in ar.file_names().take(MAX_LINES).flatten() {
                writeln!(output, "{}", name.replace(['\n', '\r'], " "))?;
                if output.len() > MAX_BYTES {
                    break;
                }
            }
            return Ok((output, ar.len() > MAX_LINES));
        }
    }
    let strings = shared.lines().take(100_000).collect::<Vec<_>>();
    for key in keys {
        let Ok(xml) = part(&mut ar, &key, &mut budget) else {
            limited = true;
            break;
        };
        if matches!(ext, "pptx" | "xlsx") {
            writeln!(output, "── {key} ──")?;
        }
        output.push_str(&xml_text(&xml, &strings, false)?);
        if output.len() > MAX_BYTES {
            limited = true;
            break;
        }
    }
    ensure!(!output.trim().is_empty());
    Ok((output, limited))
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
        assert!(tabular("a,b\n1,\"A,B\"", false).unwrap().0.contains("A,B"));
    }
    #[test]
    fn document_parts_are_text_not_markup() -> Result<()> {
        assert_eq!(
            xml_text(
                "<w:p><w:r><w:t>hello &amp; world</w:t></w:r></w:p>",
                &[],
                false
            )?,
            "hello & world\n"
        );
        assert_eq!(
            xml_text(
                "<row><c t=\"s\"><v>1</v></c><c><v>7</v></c></row>",
                &["A", "B"],
                false
            )?,
            "B\t7\t\n"
        );
        Ok(())
    }
}

#[cfg(test)]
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
    zip.write_all(b"<w:document><w:p><w:t>Local only</w:t></w:p></w:document>")?;
    drop(zip.finish()?);
    let (info, doc, cut) = decode(&path, "doc.docx", 0, false)?;
    assert!(info.transformed && !cut);
    assert_eq!(doc.trim(), "Local only");
    assert_eq!(archive(&path, "zip")?.0.trim(), "word/document.xml");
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
