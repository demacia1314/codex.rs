//! Structured read-only decoders for spreadsheets (XLSX, ODS, CSV, TSV) and
//! rich documents (DOCX, ODT, PPTX, ODP, EPUB, HTML).
//! Never resolves external references, macros, scripts, or network URLs.
use super::*;
use anyhow::{Result, ensure};
use quick_xml::{Reader as XmlReader, events::Event};
use std::{
    collections::{HashMap, HashSet},
    fmt::Write as _,
    fs::File,
    io::{BufReader, Read},
    path::Path,
};

type ZipArch = zip::ZipArchive<BufReader<File>>;

const XML_BUDGET: usize = 12 * 1024 * 1024;
const MAX_SHEETS: usize = 32;
const MAX_TABLE_ROWS: usize = 5_000;
const MAX_TABLE_COLS: usize = 64;
const MAX_CSV_ROWS: usize = 10_000;
const MAX_CSV_COLS: usize = 128;
const MAX_DOC_IMAGES: usize = 16;
const MAX_DOC_IMAGE_BYTES: u64 = 6 * 1024 * 1024;

#[derive(Clone, Debug)]
pub(super) struct SheetData {
    pub name: String,
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub numeric_cols: Vec<bool>,
    pub col_letters: bool,
    pub limited: bool,
}

pub(super) struct TableData {
    pub sheets: Vec<SheetData>,
    pub active: usize,
    pub filter: String,
    pub selected: Option<(usize, usize)>,
}

#[derive(Clone, Debug)]
pub(super) struct TextRun {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
}

pub(super) enum DocBlock {
    Heading {
        level: u8,
        text: String,
    },
    Paragraph {
        runs: Vec<TextRun>,
    },
    ListItem {
        depth: u8,
        bullet: String,
        runs: Vec<TextRun>,
    },
    Quote(String),
    Code {
        lang: String,
        text: String,
    },
    Table {
        rows: Vec<Vec<String>>,
    },
    Image {
        caption: String,
        pixels: Option<ColorImage>,
        handle: Option<TextureHandle>,
        size: [usize; 2],
    },
    Divider,
}

pub(super) struct DocSection {
    pub title: String,
    pub blocks: Vec<DocBlock>,
    pub notes: Option<String>,
}

pub(super) struct DocumentData {
    pub title: String,
    pub subtitle: String,
    pub slides: bool,
    pub sections: Vec<DocSection>,
    pub active_section: usize,
}

fn read_zip_text(ar: &mut ZipArch, key: &str, budget: &mut usize) -> Result<String> {
    let entry = ar.by_name(key)?;
    ensure!(entry.size() <= *budget as u64);
    let mut body = String::new();
    entry.take(*budget as u64 + 1).read_to_string(&mut body)?;
    ensure!(body.len() <= *budget);
    *budget -= body.len();
    Ok(body)
}

fn read_zip_image(ar: &mut ZipArch, key: &str, max_dim: u32) -> Option<(ColorImage, [usize; 2])> {
    let entry = ar.by_name(key).ok()?;
    if entry.size() == 0 || entry.size() > MAX_DOC_IMAGE_BYTES {
        return None;
    }
    let mut bytes = Vec::with_capacity(entry.size() as usize);
    entry
        .take(MAX_DOC_IMAGE_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    let img = image::load_from_memory(&bytes).ok()?;
    let orig = [img.width() as usize, img.height() as usize];
    let img = if img.width().max(img.height()) > max_dim {
        img.thumbnail(max_dim, max_dim)
    } else {
        img
    };
    let rgba = img.into_rgba8();
    let pixels = ColorImage::from_rgba_unmultiplied(
        [rgba.width() as usize, rgba.height() as usize],
        rgba.as_raw(),
    );
    Some((pixels, orig))
}

fn resolve_zip_rel(base_dir: &str, target: &str) -> String {
    let cleaned = target.replace('\\', "/");
    if let Some(abs) = cleaned.strip_prefix('/') {
        return abs.to_owned();
    }
    let mut parts: Vec<&str> = base_dir.split('/').filter(|s| !s.is_empty()).collect();
    for seg in cleaned.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

fn parse_rels(xml: &str, base_dir: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let mut reader = XmlReader::from_str(xml);
    loop {
        match reader.read_event() {
            Ok(Event::Eof) => break,
            Ok(Event::Empty(tag)) | Ok(Event::Start(tag)) => {
                if tag.local_name().as_ref() == b"Relationship" {
                    let mut id = None;
                    let mut target = None;
                    let mut external = false;
                    for a in tag.attributes().flatten() {
                        let k = a.key.as_ref();
                        if let Ok(v) = a.normalized_value(quick_xml::XmlVersion::Implicit1_0) {
                            if k == b"Id" {
                                id = Some(v.into_owned());
                            } else if k == b"Target" {
                                target = Some(v.into_owned());
                            } else if k == b"TargetMode" && v.eq_ignore_ascii_case("External") {
                                external = true;
                            }
                        }
                    }
                    if !external && let (Some(id), Some(target)) = (id, target) {
                        map.insert(id, resolve_zip_rel(base_dir, &target));
                    }
                }
            }
            Err(_) => break,
            _ => {}
        }
    }
    map
}

fn decode_entity_ref(r: &quick_xml::events::BytesRef<'_>) -> Option<String> {
    if let Ok(Some(c)) = r.resolve_char_ref() {
        return Some(c.to_string());
    }
    if let Ok(name) = r.decode() {
        if let Some(s) = quick_xml::escape::resolve_xml_entity(&name) {
            return Some(s.to_owned());
        }
        return Some(match name.as_ref() {
            "nbsp" => " ".to_owned(),
            "mdash" => "—".to_owned(),
            "ndash" => "–".to_owned(),
            "hellip" => "…".to_owned(),
            "copy" => "©".to_owned(),
            "laquo" => "«".to_owned(),
            "raquo" => "»".to_owned(),
            _ => return None,
        });
    }
    None
}

// ---------------------------------------------------------------------------
// CSV / TSV
// ---------------------------------------------------------------------------

pub(super) fn parse_csv(body: &str, tsv: bool) -> Option<(TableData, bool)> {
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .delimiter(if tsv { b'\t' } else { b',' })
        .from_reader(body.as_bytes());
    let mut all_rows: Vec<Vec<String>> = Vec::new();
    let mut max_cols = 0usize;
    let mut limited = false;

    for record in reader.records() {
        let Ok(record) = record else {
            return None;
        };
        if all_rows.len() > MAX_CSV_ROWS {
            limited = true;
            break;
        }
        let mut row: Vec<String> = record
            .iter()
            .take(MAX_CSV_COLS)
            .map(|f| f.replace("\r\n", "\n").replace('\r', "\n"))
            .collect();
        if record.len() > MAX_CSV_COLS {
            limited = true;
        }
        max_cols = max_cols.max(row.len());
        row.shrink_to_fit();
        all_rows.push(row);
    }
    if all_rows.is_empty() || max_cols == 0 {
        return None;
    }
    for row in &mut all_rows {
        if row.len() < max_cols {
            row.resize(max_cols, String::new());
        }
    }
    let (headers, rows) = if all_rows.len() >= 2 {
        let headers = all_rows.remove(0);
        (headers, all_rows)
    } else {
        let headers = (0..max_cols).map(col_name).collect();
        (headers, all_rows)
    };
    let numeric_cols = detect_numeric_cols(&rows, max_cols);
    Some((
        TableData {
            sheets: vec![SheetData {
                name: if tsv { "TSV" } else { "CSV" }.into(),
                headers,
                rows,
                numeric_cols,
                col_letters: false,
                limited,
            }],
            active: 0,
            filter: String::new(),
            selected: None,
        },
        limited,
    ))
}

pub(super) fn col_name(mut index: usize) -> String {
    let mut out = Vec::new();
    loop {
        out.push((b'A' + (index % 26) as u8) as char);
        if index < 26 {
            break;
        }
        index = index / 26 - 1;
    }
    out.into_iter().rev().collect()
}

fn parse_cell_col(coord: &str) -> Option<usize> {
    let mut col = 0usize;
    let mut any = false;
    for b in coord.bytes() {
        if b.is_ascii_alphabetic() {
            any = true;
            col = col
                .checked_mul(26)?
                .checked_add((b.to_ascii_uppercase() - b'A') as usize + 1)?;
        } else {
            break;
        }
    }
    any.then(|| col - 1)
}

fn looks_numeric(s: &str) -> bool {
    let t = s.trim();
    if t.is_empty() {
        return false;
    }
    let clean = t
        .trim_start_matches(['$', '¥', '€', '£', '+', '-'])
        .trim_end_matches('%');
    let mut digits = false;
    let mut dots = 0;
    for ch in clean.chars() {
        if ch.is_ascii_digit() {
            digits = true;
        } else if ch == ',' {
            continue;
        } else if ch == '.' && dots == 0 {
            dots += 1;
        } else {
            return false;
        }
    }
    digits
}

fn detect_numeric_cols(rows: &[Vec<String>], cols: usize) -> Vec<bool> {
    let mut flags = vec![false; cols];
    for (c, flag) in flags.iter_mut().enumerate() {
        let mut non_empty = 0usize;
        let mut numeric = 0usize;
        for row in rows.iter().take(64) {
            if let Some(cell) = row.get(c)
                && !cell.trim().is_empty()
            {
                non_empty += 1;
                if looks_numeric(cell) {
                    numeric += 1;
                }
            }
        }
        *flag = non_empty > 0 && numeric * 4 >= non_empty * 3;
    }
    flags
}

// ---------------------------------------------------------------------------
// XLSX
// ---------------------------------------------------------------------------

pub(super) fn parse_xlsx(path: &Path) -> Result<(TableData, String, bool)> {
    let mut ar = ZipArch::new(BufReader::new(File::open(path)?))?;
    let mut budget = XML_BUDGET;
    let mut limited = false;

    // 1. Shared strings: strictly one entry per `<si>` (ignoring phonetic `<rPh>`).
    let shared = if ar.index_for_name("xl/sharedStrings.xml").is_some() {
        parse_shared_strings(&read_zip_text(
            &mut ar,
            "xl/sharedStrings.xml",
            &mut budget,
        )?)?
    } else {
        Vec::new()
    };

    // 2. Date-formatted XF style indices from `xl/styles.xml`.
    let date_styles = if ar.index_for_name("xl/styles.xml").is_some() {
        read_zip_text(&mut ar, "xl/styles.xml", &mut budget)
            .ok()
            .map(|xml| parse_xlsx_date_styles(&xml))
            .unwrap_or_default()
    } else {
        HashSet::new()
    };

    // 3. Sheet names & targets from `xl/workbook.xml` + `xl/_rels/workbook.xml.rels`.
    let mut sheet_targets: Vec<(String, String)> = Vec::new();
    if ar.index_for_name("xl/workbook.xml").is_some()
        && let Ok(wb_xml) = read_zip_text(&mut ar, "xl/workbook.xml", &mut budget)
    {
        let rels = if ar.index_for_name("xl/_rels/workbook.xml.rels").is_some() {
            read_zip_text(&mut ar, "xl/_rels/workbook.xml.rels", &mut budget)
                .ok()
                .map(|xml| parse_rels(&xml, "xl"))
                .unwrap_or_default()
        } else {
            HashMap::new()
        };
        sheet_targets = parse_workbook_sheets(&wb_xml, &rels);
    }
    if sheet_targets.is_empty() {
        let mut indexed: Vec<(u32, String)> = ar
            .file_names()
            .take(10_000)
            .flatten()
            .filter_map(|name| {
                let n = name
                    .strip_prefix("xl/worksheets/sheet")?
                    .strip_suffix(".xml")?
                    .parse::<u32>()
                    .ok()?;
                Some((n, name.into_owned()))
            })
            .collect();
        indexed.sort_by_key(|e| e.0);
        for (n, key) in indexed {
            sheet_targets.push((format!("Sheet{n}"), key));
        }
    }
    if sheet_targets.len() > MAX_SHEETS {
        sheet_targets.truncate(MAX_SHEETS);
        limited = true;
    }

    let mut sheets = Vec::new();
    let mut plain = String::new();
    for (name, key) in sheet_targets {
        let Ok(xml) = read_zip_text(&mut ar, &key, &mut budget) else {
            limited = true;
            break;
        };
        let (sheet, cut) = parse_xlsx_sheet(&name, &xml, &shared, &date_styles)?;
        limited |= cut;
        if plain.len() < MAX_BYTES {
            let _ = writeln!(plain, "── {} ──", sheet.name);
            if !sheet.headers.is_empty() {
                let _ = writeln!(plain, "{}", sheet.headers.join("\t"));
            }
            for row in &sheet.rows {
                if plain.len() >= MAX_BYTES {
                    break;
                }
                let _ = writeln!(plain, "{}", row.join("\t"));
            }
        }
        sheets.push(sheet);
    }
    ensure!(!sheets.is_empty());
    Ok((
        TableData {
            sheets,
            active: 0,
            filter: String::new(),
            selected: None,
        },
        plain,
        limited,
    ))
}

fn parse_shared_strings(xml: &str) -> Result<Vec<String>> {
    let mut reader = XmlReader::from_str(xml);
    let mut strings = Vec::new();
    let mut cur = String::new();
    let mut in_si = false;
    let mut in_t = false;
    let mut in_rph = false;
    loop {
        match reader.read_event()? {
            Event::Eof => break,
            Event::Start(tag) => match tag.local_name().as_ref() {
                b"si" => {
                    in_si = true;
                    cur.clear();
                }
                b"rPh" => in_rph = true,
                b"t" if in_si && !in_rph => in_t = true,
                _ => {}
            },
            Event::Empty(tag) => {
                if tag.local_name().as_ref() == b"si" {
                    strings.push(String::new());
                }
            }
            Event::Text(t) if in_t => {
                cur.push_str(&t.decode()?);
            }
            Event::GeneralRef(r) if in_t => {
                if let Some(s) = decode_entity_ref(&r) {
                    cur.push_str(&s);
                }
            }
            Event::End(tag) => match tag.local_name().as_ref() {
                b"t" => in_t = false,
                b"rPh" => in_rph = false,
                b"si" => {
                    in_si = false;
                    strings.push(std::mem::take(&mut cur));
                    if strings.len() >= 200_000 {
                        break;
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }
    Ok(strings)
}

fn parse_xlsx_date_styles(xml: &str) -> HashSet<usize> {
    let mut custom_dates: HashSet<u32> = HashSet::new();
    let mut date_xfs: HashSet<usize> = HashSet::new();
    let mut reader = XmlReader::from_str(xml);
    let mut in_cell_xfs = false;
    let mut xf_idx = 0usize;
    loop {
        match reader.read_event() {
            Ok(Event::Eof) => break,
            Ok(Event::Start(tag)) => match tag.local_name().as_ref() {
                b"cellXfs" => in_cell_xfs = true,
                b"numFmt" => record_custom_fmt(&tag, &mut custom_dates),
                b"xf" if in_cell_xfs => {
                    record_xf(&tag, xf_idx, &custom_dates, &mut date_xfs);
                    xf_idx += 1;
                }
                _ => {}
            },
            Ok(Event::Empty(tag)) => match tag.local_name().as_ref() {
                b"numFmt" => record_custom_fmt(&tag, &mut custom_dates),
                b"xf" if in_cell_xfs => {
                    record_xf(&tag, xf_idx, &custom_dates, &mut date_xfs);
                    xf_idx += 1;
                }
                _ => {}
            },
            Ok(Event::End(tag)) => {
                if tag.local_name().as_ref() == b"cellXfs" {
                    in_cell_xfs = false;
                }
            }
            Err(_) => break,
            _ => {}
        }
    }
    date_xfs
}

fn record_custom_fmt(tag: &quick_xml::events::BytesStart<'_>, custom_dates: &mut HashSet<u32>) {
    let mut id = None;
    let mut code = None;
    for a in tag.attributes().flatten() {
        if let Ok(v) = a.normalized_value(quick_xml::XmlVersion::Implicit1_0) {
            if a.key.as_ref() == b"numFmtId" {
                id = v.parse::<u32>().ok();
            } else if a.key.as_ref() == b"formatCode" {
                code = Some(v.into_owned());
            }
        }
    }
    if let (Some(id), Some(code)) = (id, code) {
        let lower = code.to_ascii_lowercase();
        if (lower.contains("yy") || lower.contains("dd") || lower.contains("mm"))
            && !lower.contains('#')
            && !lower.contains("0.0")
        {
            custom_dates.insert(id);
        }
    }
}

fn record_xf(
    tag: &quick_xml::events::BytesStart<'_>,
    idx: usize,
    custom_dates: &HashSet<u32>,
    date_xfs: &mut HashSet<usize>,
) {
    for a in tag.attributes().flatten() {
        if a.key.as_ref() == b"numFmtId"
            && let Ok(v) = a.normalized_value(quick_xml::XmlVersion::Implicit1_0)
            && let Ok(id) = v.parse::<u32>()
            && (matches!(id, 14..=22 | 45..=47) || custom_dates.contains(&id))
        {
            date_xfs.insert(idx);
        }
    }
}

fn format_excel_serial(raw: &str) -> Option<String> {
    let v = raw.trim().parse::<f64>().ok()?;
    if !(1.0..=2958465.0).contains(&v) {
        return None;
    }
    // Excel epoch is 1899-12-30 (accounts for Excel's 1900 leap-year bug for serial >= 60).
    let days = v.floor() as i64;
    let frac = v - v.floor();
    let base = chrono::NaiveDate::from_ymd_opt(1899, 12, 30)?;
    let date = base.checked_add_signed(chrono::TimeDelta::days(days))?;
    if frac.abs() < 1e-6 {
        Some(date.format("%Y-%m-%d").to_string())
    } else {
        let total_secs = (frac * 86400.0).round() as u32;
        let h = (total_secs / 3600) % 24;
        let m = (total_secs % 3600) / 60;
        Some(format!("{} {:02}:{:02}", date.format("%Y-%m-%d"), h, m))
    }
}

fn parse_workbook_sheets(xml: &str, rels: &HashMap<String, String>) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut reader = XmlReader::from_str(xml);
    loop {
        match reader.read_event() {
            Ok(Event::Eof) => break,
            Ok(Event::Empty(tag)) | Ok(Event::Start(tag)) => {
                if tag.local_name().as_ref() == b"sheet" {
                    let mut name = None;
                    let mut rid = None;
                    for a in tag.attributes().flatten() {
                        if let Ok(v) = a.normalized_value(quick_xml::XmlVersion::Implicit1_0) {
                            if a.key.as_ref() == b"name" {
                                name = Some(v.into_owned());
                            } else if a.key.as_ref().ends_with(b":id") || a.key.as_ref() == b"id" {
                                rid = Some(v.into_owned());
                            }
                        }
                    }
                    if let (Some(name), Some(rid)) = (name, rid)
                        && let Some(target) = rels.get(&rid)
                    {
                        out.push((name, target.clone()));
                    }
                }
            }
            Err(_) => break,
            _ => {}
        }
    }
    out
}

fn parse_xlsx_sheet(
    name: &str,
    xml: &str,
    shared: &[String],
    date_styles: &HashSet<usize>,
) -> Result<(SheetData, bool)> {
    let mut reader = XmlReader::from_str(xml);
    let mut raw_rows: Vec<Vec<String>> = Vec::new();
    let mut cur_row: Vec<String> = Vec::new();
    let mut max_cols = 0usize;
    let mut limited = false;

    let mut cell_col = 0usize;
    let mut cell_type = String::new();
    let mut cell_style: Option<usize> = None;
    let mut in_v = false;
    let mut in_is = false;
    let mut in_t = false;
    let mut cell_buf = String::new();

    loop {
        match reader.read_event()? {
            Event::Eof => break,
            Event::Start(tag) => match tag.local_name().as_ref() {
                b"row" => {
                    cur_row.clear();
                    cell_col = 0;
                }
                b"c" => {
                    cell_type.clear();
                    cell_style = None;
                    cell_buf.clear();
                    let mut explicit_col = None;
                    for a in tag.attributes().flatten() {
                        if let Ok(v) = a.normalized_value(quick_xml::XmlVersion::Implicit1_0) {
                            match a.key.as_ref() {
                                b"r" => explicit_col = parse_cell_col(&v),
                                b"t" => cell_type = v.into_owned(),
                                b"s" => cell_style = v.parse::<usize>().ok(),
                                _ => {}
                            }
                        }
                    }
                    if let Some(c) = explicit_col {
                        cell_col = c;
                    }
                }
                b"v" => in_v = true,
                b"is" => in_is = true,
                b"t" if in_is => in_t = true,
                _ => {}
            },
            Event::Empty(tag) => {
                if tag.local_name().as_ref() == b"c" {
                    cell_col += 1;
                }
            }
            Event::Text(t) if in_v || in_t => {
                cell_buf.push_str(&t.decode()?);
            }
            Event::GeneralRef(r) if in_v || in_t => {
                if let Some(s) = decode_entity_ref(&r) {
                    cell_buf.push_str(&s);
                }
            }
            Event::End(tag) => match tag.local_name().as_ref() {
                b"v" => in_v = false,
                b"is" => in_is = false,
                b"t" => in_t = false,
                b"c" => {
                    if cell_col < MAX_TABLE_COLS {
                        let val = match cell_type.as_str() {
                            "s" => cell_buf
                                .trim()
                                .parse::<usize>()
                                .ok()
                                .and_then(|i| shared.get(i))
                                .cloned()
                                .unwrap_or_default(),
                            "b" => {
                                if cell_buf.trim() == "1" {
                                    "TRUE".into()
                                } else {
                                    "FALSE".into()
                                }
                            }
                            "inlineStr" | "str" | "e" => cell_buf.clone(),
                            _ => {
                                if cell_style.is_some_and(|s| date_styles.contains(&s))
                                    && let Some(date) = format_excel_serial(&cell_buf)
                                {
                                    date
                                } else {
                                    clean_excel_number(&cell_buf)
                                }
                            }
                        };
                        if !val.is_empty() {
                            if cur_row.len() <= cell_col {
                                cur_row.resize(cell_col + 1, String::new());
                            }
                            cur_row[cell_col] = val;
                        }
                    } else {
                        limited = true;
                    }
                    cell_col += 1;
                }
                b"row" => {
                    while cur_row.last().is_some_and(|s| s.is_empty()) {
                        cur_row.pop();
                    }
                    if !cur_row.is_empty() {
                        if raw_rows.len() >= MAX_TABLE_ROWS {
                            limited = true;
                            break;
                        }
                        max_cols = max_cols.max(cur_row.len());
                        raw_rows.push(std::mem::take(&mut cur_row));
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }

    for row in &mut raw_rows {
        if row.len() < max_cols {
            row.resize(max_cols, String::new());
        }
    }
    let (headers, rows) = if raw_rows.len() >= 2 {
        let h = raw_rows.remove(0);
        (h, raw_rows)
    } else if raw_rows.len() == 1 {
        let h = (0..max_cols).map(col_name).collect();
        (h, raw_rows)
    } else {
        (Vec::new(), Vec::new())
    };
    let numeric_cols = detect_numeric_cols(&rows, max_cols);
    Ok((
        SheetData {
            name: name.to_owned(),
            headers,
            rows,
            numeric_cols,
            col_letters: true,
            limited,
        },
        limited,
    ))
}

fn clean_excel_number(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Ok(v) = trimmed.parse::<f64>()
        && v.is_finite()
        && trimmed.contains('.')
        && trimmed.len() > 12
    {
        let formatted = format!("{v:.6}");
        return formatted
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_owned();
    }
    trimmed.to_owned()
}

// ---------------------------------------------------------------------------
// ODS
// ---------------------------------------------------------------------------

pub(super) fn parse_ods(path: &Path) -> Result<(TableData, String, bool)> {
    let mut ar = ZipArch::new(BufReader::new(File::open(path)?))?;
    let mut budget = XML_BUDGET;
    let xml = read_zip_text(&mut ar, "content.xml", &mut budget)?;
    let mut reader = XmlReader::from_str(&xml);
    let mut sheets = Vec::new();
    let mut limited = false;

    let mut cur_name = String::new();
    let mut raw_rows: Vec<Vec<String>> = Vec::new();
    let mut cur_row: Vec<String> = Vec::new();
    let mut in_table = false;
    let mut in_cell = false;
    let mut in_p = false;
    let mut col_repeat = 1usize;
    let mut row_repeat = 1usize;
    let mut cell_buf = String::new();
    let mut max_cols = 0usize;

    loop {
        match reader.read_event()? {
            Event::Eof => break,
            Event::Start(tag) => match tag.local_name().as_ref() {
                b"table" => {
                    in_table = true;
                    raw_rows.clear();
                    max_cols = 0;
                    cur_name = format!("Sheet{}", sheets.len() + 1);
                    for a in tag.attributes().flatten() {
                        if (a.key.as_ref().ends_with(b":name") || a.key.as_ref() == b"name")
                            && let Ok(v) = a.normalized_value(quick_xml::XmlVersion::Implicit1_0)
                            && !v.is_empty()
                        {
                            cur_name = v.into_owned();
                        }
                    }
                }
                b"table-row" if in_table => {
                    cur_row.clear();
                    row_repeat = 1;
                    for a in tag.attributes().flatten() {
                        if a.key.as_ref().ends_with(b"number-rows-repeated")
                            && let Ok(v) = a.normalized_value(quick_xml::XmlVersion::Implicit1_0)
                            && let Ok(n) = v.parse::<usize>()
                        {
                            row_repeat = n.clamp(1, 32);
                        }
                    }
                }
                b"table-cell" if in_table => {
                    in_cell = true;
                    cell_buf.clear();
                    col_repeat = 1;
                    for a in tag.attributes().flatten() {
                        if a.key.as_ref().ends_with(b"number-columns-repeated")
                            && let Ok(v) = a.normalized_value(quick_xml::XmlVersion::Implicit1_0)
                            && let Ok(n) = v.parse::<usize>()
                        {
                            col_repeat = n;
                        }
                    }
                }
                b"p" if in_cell => {
                    if !cell_buf.is_empty() {
                        cell_buf.push('\n');
                    }
                    in_p = true;
                }
                _ => {}
            },
            Event::Empty(tag) => {
                if in_table && tag.local_name().as_ref() == b"table-cell" {
                    let mut rep = 1usize;
                    for a in tag.attributes().flatten() {
                        if a.key.as_ref().ends_with(b"number-columns-repeated")
                            && let Ok(v) = a.normalized_value(quick_xml::XmlVersion::Implicit1_0)
                            && let Ok(n) = v.parse::<usize>()
                        {
                            rep = n;
                        }
                    }
                    let count = rep.min(MAX_TABLE_COLS.saturating_sub(cur_row.len()));
                    cur_row.extend(std::iter::repeat_n(String::new(), count));
                }
            }
            Event::Text(t) if in_p => {
                cell_buf.push_str(&t.decode()?);
            }
            Event::GeneralRef(r) if in_p => {
                if let Some(s) = decode_entity_ref(&r) {
                    cell_buf.push_str(&s);
                }
            }
            Event::End(tag) => match tag.local_name().as_ref() {
                b"p" => in_p = false,
                b"table-cell" if in_cell => {
                    in_cell = false;
                    let rep = col_repeat.min(MAX_TABLE_COLS.saturating_sub(cur_row.len()));
                    for _ in 0..rep {
                        cur_row.push(cell_buf.clone());
                    }
                }
                b"table-row" if in_table => {
                    while cur_row.last().is_some_and(|s| s.is_empty()) {
                        cur_row.pop();
                    }
                    if !cur_row.is_empty() {
                        max_cols = max_cols.max(cur_row.len());
                        for _ in 0..row_repeat {
                            if raw_rows.len() >= MAX_TABLE_ROWS {
                                limited = true;
                                break;
                            }
                            raw_rows.push(cur_row.clone());
                        }
                    }
                }
                b"table" if in_table => {
                    in_table = false;
                    for row in &mut raw_rows {
                        if row.len() < max_cols {
                            row.resize(max_cols, String::new());
                        }
                    }
                    let (headers, rows) = if raw_rows.len() >= 2 {
                        let h = raw_rows.remove(0);
                        (h, std::mem::take(&mut raw_rows))
                    } else {
                        (
                            (0..max_cols).map(col_name).collect(),
                            std::mem::take(&mut raw_rows),
                        )
                    };
                    let numeric_cols = detect_numeric_cols(&rows, max_cols);
                    sheets.push(SheetData {
                        name: std::mem::take(&mut cur_name),
                        headers,
                        rows,
                        numeric_cols,
                        col_letters: true,
                        limited,
                    });
                    if sheets.len() >= MAX_SHEETS {
                        limited = true;
                        break;
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }
    ensure!(!sheets.is_empty());
    let mut plain = String::new();
    for sheet in &sheets {
        if plain.len() >= MAX_BYTES {
            break;
        }
        let _ = writeln!(plain, "── {} ──", sheet.name);
        if !sheet.headers.is_empty() {
            let _ = writeln!(plain, "{}", sheet.headers.join("\t"));
        }
        for row in &sheet.rows {
            if plain.len() >= MAX_BYTES {
                break;
            }
            let _ = writeln!(plain, "{}", row.join("\t"));
        }
    }
    Ok((
        TableData {
            sheets,
            active: 0,
            filter: String::new(),
            selected: None,
        },
        plain,
        limited,
    ))
}

// ---------------------------------------------------------------------------
// DOCX
// ---------------------------------------------------------------------------

pub(super) fn parse_docx(path: &Path, name: &str) -> Result<(DocumentData, String, bool)> {
    let mut ar = ZipArch::new(BufReader::new(File::open(path)?))?;
    let mut budget = XML_BUDGET;
    let doc_xml = read_zip_text(&mut ar, "word/document.xml", &mut budget)?;
    let heading_styles = if ar.index_for_name("word/styles.xml").is_some() {
        read_zip_text(&mut ar, "word/styles.xml", &mut budget)
            .ok()
            .map(|xml| parse_docx_styles(&xml))
            .unwrap_or_default()
    } else {
        HashMap::new()
    };
    let rels = if ar.index_for_name("word/_rels/document.xml.rels").is_some() {
        read_zip_text(&mut ar, "word/_rels/document.xml.rels", &mut budget)
            .ok()
            .map(|xml| parse_rels(&xml, "word"))
            .unwrap_or_default()
    } else {
        HashMap::new()
    };

    let mut blocks: Vec<DocBlock> = Vec::new();
    let mut plain = String::new();
    let mut reader = XmlReader::from_str(&doc_xml);
    let mut in_table = false;
    let mut table_rows: Vec<Vec<String>> = Vec::new();
    let mut cur_tr: Vec<String> = Vec::new();
    let mut cur_tc = String::new();
    let mut in_tc = false;

    let mut in_p = false;
    let mut p_heading: Option<u8> = None;
    let mut p_list_depth: Option<u8> = None;
    let mut p_runs: Vec<TextRun> = Vec::new();
    let mut p_images: Vec<String> = Vec::new();

    let mut in_r = false;
    let mut r_bold = false;
    let mut r_italic = false;
    let mut r_code = false;
    let mut in_t = false;
    let mut r_buf = String::new();
    let mut loaded_images = 0usize;
    let mut limited = false;

    loop {
        match reader.read_event()? {
            Event::Eof => break,
            Event::Start(tag) => match tag.local_name().as_ref() {
                b"tbl" => {
                    in_table = true;
                    table_rows.clear();
                }
                b"tr" if in_table => cur_tr.clear(),
                b"tc" if in_table => {
                    in_tc = true;
                    cur_tc.clear();
                }
                b"p" => {
                    in_p = true;
                    p_heading = None;
                    p_list_depth = None;
                    p_runs.clear();
                    p_images.clear();
                }
                b"r" if in_p => {
                    in_r = true;
                    r_bold = false;
                    r_italic = false;
                    r_code = false;
                    r_buf.clear();
                }
                b"t" if in_r => in_t = true,
                b"numPr" if in_p => {
                    if p_list_depth.is_none() {
                        p_list_depth = Some(0);
                    }
                }
                b"blip" if in_p && !in_table => {
                    if let Some(rid) = attr_value(&tag, b"embed") {
                        p_images.push(rid);
                    }
                }
                _ => {}
            },
            Event::Empty(tag) => match tag.local_name().as_ref() {
                b"pStyle" if in_p => {
                    if let Some(val) = attr_value(&tag, b"val") {
                        p_heading = heading_styles
                            .get(&val)
                            .copied()
                            .or_else(|| infer_heading_style(&val));
                    }
                }
                b"outlineLvl" if in_p => {
                    if let Some(val) = attr_value(&tag, b"val")
                        && let Ok(lvl) = val.parse::<u8>()
                        && lvl < 4
                    {
                        p_heading = Some(lvl + 1);
                    }
                }
                b"ilvl" if in_p => {
                    if let Some(val) = attr_value(&tag, b"val")
                        && let Ok(lvl) = val.parse::<u8>()
                    {
                        p_list_depth = Some(lvl.min(4));
                    }
                }
                b"b" if in_r => {
                    r_bold = attr_value(&tag, b"val")
                        .is_none_or(|v| v != "0" && !v.eq_ignore_ascii_case("false"));
                }
                b"i" if in_r => {
                    r_italic = attr_value(&tag, b"val")
                        .is_none_or(|v| v != "0" && !v.eq_ignore_ascii_case("false"));
                }
                b"rFonts" if in_r => {
                    if let Some(font) = attr_value(&tag, b"ascii")
                        && (font.contains("Mono")
                            || font.contains("Consolas")
                            || font.contains("Courier"))
                    {
                        r_code = true;
                    }
                }
                b"br" if in_r => r_buf.push('\n'),
                b"tab" if in_r => r_buf.push('\t'),
                b"blip" if in_p && !in_table => {
                    if let Some(rid) = attr_value(&tag, b"embed") {
                        p_images.push(rid);
                    }
                }
                _ => {}
            },
            Event::Text(t) if in_t => {
                r_buf.push_str(&t.decode()?);
            }
            Event::GeneralRef(r) if in_t => {
                if let Some(s) = decode_entity_ref(&r) {
                    r_buf.push_str(&s);
                }
            }
            Event::End(tag) => match tag.local_name().as_ref() {
                b"t" => in_t = false,
                b"r" if in_r => {
                    in_r = false;
                    if !r_buf.is_empty() {
                        push_run(
                            &mut p_runs,
                            TextRun {
                                text: std::mem::take(&mut r_buf),
                                bold: r_bold,
                                italic: r_italic,
                                code: r_code,
                            },
                        );
                    }
                }
                b"p" if in_p => {
                    in_p = false;
                    let text: String = p_runs.iter().map(|r| r.text.as_str()).collect();
                    let trimmed = text.trim();
                    if in_tc {
                        if !trimmed.is_empty() {
                            if !cur_tc.is_empty() {
                                cur_tc.push('\n');
                            }
                            cur_tc.push_str(trimmed);
                        }
                    } else {
                        if !trimmed.is_empty() {
                            if plain.len() < MAX_BYTES {
                                let _ = writeln!(plain, "{trimmed}");
                            } else {
                                limited = true;
                            }
                            if blocks.len() < 4_000 {
                                if let Some(level) = p_heading {
                                    blocks.push(DocBlock::Heading {
                                        level: level.clamp(1, 4),
                                        text: trimmed.to_owned(),
                                    });
                                } else if let Some(depth) = p_list_depth {
                                    blocks.push(DocBlock::ListItem {
                                        depth,
                                        bullet: "•".into(),
                                        runs: std::mem::take(&mut p_runs),
                                    });
                                } else {
                                    blocks.push(DocBlock::Paragraph {
                                        runs: std::mem::take(&mut p_runs),
                                    });
                                }
                            } else {
                                limited = true;
                            }
                        }
                        for rid in p_images.drain(..) {
                            if loaded_images >= MAX_DOC_IMAGES || blocks.len() >= 4_000 {
                                break;
                            }
                            if let Some(target) = rels.get(&rid)
                                && let Some((pixels, size)) = read_zip_image(&mut ar, target, 960)
                            {
                                loaded_images += 1;
                                blocks.push(DocBlock::Image {
                                    caption: file_name(target).to_owned(),
                                    pixels: Some(pixels),
                                    handle: None,
                                    size,
                                });
                            }
                        }
                    }
                }
                b"tc" if in_tc => {
                    in_tc = false;
                    if cur_tr.len() < MAX_TABLE_COLS {
                        cur_tr.push(std::mem::take(&mut cur_tc));
                    }
                }
                b"tr" if in_table => {
                    if !cur_tr.is_empty() && table_rows.len() < 500 {
                        if plain.len() < MAX_BYTES {
                            let _ = writeln!(plain, "{}", cur_tr.join("\t"));
                        }
                        table_rows.push(std::mem::take(&mut cur_tr));
                    }
                }
                b"tbl" if in_table => {
                    in_table = false;
                    if !table_rows.is_empty() && blocks.len() < 4_000 {
                        blocks.push(DocBlock::Table {
                            rows: std::mem::take(&mut table_rows),
                        });
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }

    ensure!(!blocks.is_empty() || !plain.trim().is_empty());
    let title = blocks
        .iter()
        .find_map(|b| match b {
            DocBlock::Heading { level: 1, text } => Some(text.clone()),
            _ => None,
        })
        .unwrap_or_else(|| file_name(name).to_owned());
    Ok((
        DocumentData {
            title,
            subtitle: format!("DOCX · {} {}", blocks.len(), tr("段落块", "blocks")),
            slides: false,
            sections: vec![DocSection {
                title: file_name(name).to_owned(),
                blocks,
                notes: None,
            }],
            active_section: 0,
        },
        plain,
        limited,
    ))
}

fn parse_docx_styles(xml: &str) -> HashMap<String, u8> {
    let mut map = HashMap::new();
    let mut reader = XmlReader::from_str(xml);
    let mut cur_id: Option<String> = None;
    loop {
        match reader.read_event() {
            Ok(Event::Eof) => break,
            Ok(Event::Start(tag)) => {
                if tag.local_name().as_ref() == b"style" {
                    cur_id = attr_value(&tag, b"styleId");
                }
            }
            Ok(Event::Empty(tag)) => {
                if let Some(id) = &cur_id {
                    match tag.local_name().as_ref() {
                        b"name" => {
                            if let Some(val) = attr_value(&tag, b"val")
                                && let Some(lvl) = infer_heading_style(&val)
                            {
                                map.insert(id.clone(), lvl);
                            }
                        }
                        b"outlineLvl" => {
                            if let Some(val) = attr_value(&tag, b"val")
                                && let Ok(lvl) = val.parse::<u8>()
                                && lvl < 4
                            {
                                map.insert(id.clone(), lvl + 1);
                            }
                        }
                        _ => {}
                    }
                }
            }
            Ok(Event::End(tag)) => {
                if tag.local_name().as_ref() == b"style" {
                    cur_id = None;
                }
            }
            Err(_) => break,
            _ => {}
        }
    }
    map
}

fn infer_heading_style(style: &str) -> Option<u8> {
    let lower = style.trim().to_ascii_lowercase();
    if lower == "title" || lower == "标题" {
        return Some(1);
    }
    if lower == "subtitle" || lower == "副标题" {
        return Some(2);
    }
    for prefix in ["heading", "heading ", "标题 ", "标题"] {
        if let Some(rest) = lower.strip_prefix(prefix)
            && let Ok(n) = rest.trim().parse::<u8>()
            && (1..=6).contains(&n)
        {
            return Some(n.min(4));
        }
    }
    None
}

fn attr_value(tag: &quick_xml::events::BytesStart<'_>, local: &[u8]) -> Option<String> {
    for a in tag.attributes().flatten() {
        let k = a.key.as_ref();
        let name = k.rsplit(|&b| b == b':').next().unwrap_or(k);
        if name == local
            && let Ok(v) = a.normalized_value(quick_xml::XmlVersion::Implicit1_0)
        {
            return Some(v.into_owned());
        }
    }
    None
}

fn push_run(runs: &mut Vec<TextRun>, run: TextRun) {
    if let Some(last) = runs.last_mut()
        && last.bold == run.bold
        && last.italic == run.italic
        && last.code == run.code
    {
        last.text.push_str(&run.text);
        return;
    }
    runs.push(run);
}

// ---------------------------------------------------------------------------
// PPTX
// ---------------------------------------------------------------------------

pub(super) fn parse_pptx(path: &Path, name: &str) -> Result<(DocumentData, String, bool)> {
    let mut ar = ZipArch::new(BufReader::new(File::open(path)?))?;
    let mut budget = XML_BUDGET;
    let mut slides_idx: Vec<(u32, String)> = ar
        .file_names()
        .take(20_000)
        .flatten()
        .filter_map(|key| {
            let n = key
                .strip_prefix("ppt/slides/slide")?
                .strip_suffix(".xml")?
                .parse::<u32>()
                .ok()?;
            Some((n, key.into_owned()))
        })
        .collect();
    slides_idx.sort_by_key(|e| e.0);
    let mut limited = slides_idx.len() > 80;
    slides_idx.truncate(80);

    let mut sections = Vec::new();
    let mut plain = String::new();
    let mut loaded_images = 0usize;

    for (num, key) in slides_idx {
        let Ok(xml) = read_zip_text(&mut ar, &key, &mut budget) else {
            limited = true;
            break;
        };
        let rel_key = format!("ppt/slides/_rels/slide{num}.xml.rels");
        let rels = if ar.index_for_name(&rel_key).is_some() {
            read_zip_text(&mut ar, &rel_key, &mut budget)
                .ok()
                .map(|r| parse_rels(&r, "ppt/slides"))
                .unwrap_or_default()
        } else {
            HashMap::new()
        };
        let mut section = parse_pptx_slide(num, &xml, &rels, &mut ar, &mut loaded_images)?;
        let notes_key = format!("ppt/notesSlides/notesSlide{num}.xml");
        if ar.index_for_name(&notes_key).is_some()
            && let Ok(nxml) = read_zip_text(&mut ar, &notes_key, &mut budget)
        {
            let notes = extract_simple_xml_text(&nxml);
            let trimmed = notes.trim();
            if !trimmed.is_empty() && trimmed != num.to_string() {
                section.notes = Some(trimmed.to_owned());
            }
        }
        if plain.len() < MAX_BYTES {
            let _ = writeln!(plain, "── {} ──", section.title);
            for block in &section.blocks {
                append_block_plain(&mut plain, block);
            }
            if let Some(notes) = &section.notes {
                let _ = writeln!(plain, "[Notes] {notes}");
            }
        }
        sections.push(section);
    }
    ensure!(!sections.is_empty());
    let total = sections.len();
    Ok((
        DocumentData {
            title: file_name(name).to_owned(),
            subtitle: format!("PPTX · {total} {}", tr("页幻灯片", "slides")),
            slides: true,
            sections,
            active_section: 0,
        },
        plain,
        limited,
    ))
}

fn parse_pptx_slide(
    num: u32,
    xml: &str,
    rels: &HashMap<String, String>,
    ar: &mut ZipArch,
    loaded_images: &mut usize,
) -> Result<DocSection> {
    let mut reader = XmlReader::from_str(xml);
    let mut blocks = Vec::new();
    let mut slide_title = String::new();

    let mut in_sp = false;
    let mut is_title_shape = false;
    let mut in_p = false;
    let mut p_lvl: u8 = 0;
    let mut p_runs: Vec<TextRun> = Vec::new();
    let mut in_r = false;
    let mut r_bold = false;
    let mut r_italic = false;
    let mut in_t = false;
    let mut r_buf = String::new();

    let mut in_tbl = false;
    let mut tbl_rows: Vec<Vec<String>> = Vec::new();
    let mut cur_tr: Vec<String> = Vec::new();
    let mut cur_tc = String::new();
    let mut in_tc = false;
    let mut image_rids: Vec<String> = Vec::new();

    loop {
        match reader.read_event()? {
            Event::Eof => break,
            Event::Start(tag) => match tag.local_name().as_ref() {
                b"sp" => {
                    in_sp = true;
                    is_title_shape = false;
                }
                b"tbl" => {
                    in_tbl = true;
                    tbl_rows.clear();
                }
                b"tr" if in_tbl => cur_tr.clear(),
                b"tc" if in_tbl => {
                    in_tc = true;
                    cur_tc.clear();
                }
                b"p" => {
                    in_p = true;
                    p_lvl = 0;
                    p_runs.clear();
                }
                b"pPr" if in_p => {
                    if let Some(l) = attr_value(&tag, b"lvl")
                        && let Ok(n) = l.parse::<u8>()
                    {
                        p_lvl = n.min(4);
                    }
                }
                b"r" if in_p => {
                    in_r = true;
                    r_bold = false;
                    r_italic = false;
                    r_buf.clear();
                }
                b"rPr" if in_r => {
                    r_bold = attr_value(&tag, b"b").is_some_and(|v| v == "1" || v == "true");
                    r_italic = attr_value(&tag, b"i").is_some_and(|v| v == "1" || v == "true");
                }
                b"t" if in_r => in_t = true,
                b"blip" => {
                    if let Some(rid) = attr_value(&tag, b"embed") {
                        image_rids.push(rid);
                    }
                }
                _ => {}
            },
            Event::Empty(tag) => match tag.local_name().as_ref() {
                b"ph" if in_sp => {
                    if let Some(t) = attr_value(&tag, b"type")
                        && matches!(t.as_str(), "title" | "ctrTitle" | "subTitle")
                    {
                        is_title_shape = true;
                    }
                }
                b"pPr" if in_p => {
                    if let Some(l) = attr_value(&tag, b"lvl")
                        && let Ok(n) = l.parse::<u8>()
                    {
                        p_lvl = n.min(4);
                    }
                }
                b"rPr" if in_r => {
                    r_bold = attr_value(&tag, b"b").is_some_and(|v| v == "1" || v == "true");
                    r_italic = attr_value(&tag, b"i").is_some_and(|v| v == "1" || v == "true");
                }
                b"br" if in_r => r_buf.push('\n'),
                b"blip" => {
                    if let Some(rid) = attr_value(&tag, b"embed") {
                        image_rids.push(rid);
                    }
                }
                _ => {}
            },
            Event::Text(t) if in_t => {
                r_buf.push_str(&t.decode()?);
            }
            Event::GeneralRef(r) if in_t => {
                if let Some(s) = decode_entity_ref(&r) {
                    r_buf.push_str(&s);
                }
            }
            Event::End(tag) => match tag.local_name().as_ref() {
                b"t" => in_t = false,
                b"r" if in_r => {
                    in_r = false;
                    if !r_buf.is_empty() {
                        push_run(
                            &mut p_runs,
                            TextRun {
                                text: std::mem::take(&mut r_buf),
                                bold: r_bold,
                                italic: r_italic,
                                code: false,
                            },
                        );
                    }
                }
                b"p" if in_p => {
                    in_p = false;
                    let text: String = p_runs.iter().map(|r| r.text.as_str()).collect();
                    let trimmed = text.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    if in_tc {
                        if !cur_tc.is_empty() {
                            cur_tc.push('\n');
                        }
                        cur_tc.push_str(trimmed);
                    } else if is_title_shape && slide_title.is_empty() {
                        slide_title = trimmed.to_owned();
                        blocks.push(DocBlock::Heading {
                            level: 1,
                            text: trimmed.to_owned(),
                        });
                    } else if p_lvl > 0 || !is_title_shape {
                        blocks.push(DocBlock::ListItem {
                            depth: p_lvl,
                            bullet: if p_lvl == 0 { "•" } else { "◦" }.into(),
                            runs: std::mem::take(&mut p_runs),
                        });
                    } else {
                        blocks.push(DocBlock::Paragraph {
                            runs: std::mem::take(&mut p_runs),
                        });
                    }
                }
                b"tc" if in_tc => {
                    in_tc = false;
                    if cur_tr.len() < MAX_TABLE_COLS {
                        cur_tr.push(std::mem::take(&mut cur_tc));
                    }
                }
                b"tr" if in_tbl => {
                    if !cur_tr.is_empty() && tbl_rows.len() < 100 {
                        tbl_rows.push(std::mem::take(&mut cur_tr));
                    }
                }
                b"tbl" if in_tbl => {
                    in_tbl = false;
                    if !tbl_rows.is_empty() {
                        blocks.push(DocBlock::Table {
                            rows: std::mem::take(&mut tbl_rows),
                        });
                    }
                }
                b"sp" => {
                    in_sp = false;
                    is_title_shape = false;
                }
                _ => {}
            },
            _ => {}
        }
    }
    for rid in image_rids {
        if *loaded_images >= MAX_DOC_IMAGES {
            break;
        }
        if let Some(target) = rels.get(&rid)
            && let Some((pixels, size)) = read_zip_image(ar, target, 800)
        {
            *loaded_images += 1;
            blocks.push(DocBlock::Image {
                caption: file_name(target).to_owned(),
                pixels: Some(pixels),
                handle: None,
                size,
            });
        }
    }
    let title = if slide_title.is_empty() {
        format!("{} {num}", tr("第", "Slide"))
    } else {
        format!("{num}. {slide_title}")
    };
    Ok(DocSection {
        title,
        blocks,
        notes: None,
    })
}

fn extract_simple_xml_text(xml: &str) -> String {
    let mut reader = XmlReader::from_str(xml);
    let mut out = String::new();
    let mut in_t = false;
    loop {
        match reader.read_event() {
            Ok(Event::Eof) => break,
            Ok(Event::Start(tag)) => {
                if tag.local_name().as_ref() == b"t" {
                    in_t = true;
                }
            }
            Ok(Event::Text(t)) if in_t => {
                if let Ok(s) = t.decode() {
                    out.push_str(&s);
                }
            }
            Ok(Event::GeneralRef(r)) if in_t => {
                if let Some(s) = decode_entity_ref(&r) {
                    out.push_str(&s);
                }
            }
            Ok(Event::End(tag)) => match tag.local_name().as_ref() {
                b"t" => in_t = false,
                b"p" if !out.ends_with('\n') && !out.is_empty() => out.push('\n'),
                _ => {}
            },
            Err(_) => break,
            _ => {}
        }
    }
    out
}

// ---------------------------------------------------------------------------
// ODT / ODP
// ---------------------------------------------------------------------------

pub(super) fn parse_odf_doc(
    path: &Path,
    name: &str,
    slides: bool,
) -> Result<(DocumentData, String, bool)> {
    let mut ar = ZipArch::new(BufReader::new(File::open(path)?))?;
    let mut budget = XML_BUDGET;
    let xml = read_zip_text(&mut ar, "content.xml", &mut budget)?;
    let mut reader = XmlReader::from_str(&xml);

    let mut sections: Vec<DocSection> = Vec::new();
    let mut cur_blocks: Vec<DocBlock> = Vec::new();
    let mut cur_title = file_name(name).to_owned();
    let mut plain = String::new();

    let mut in_h: Option<u8> = None;
    let mut in_p = false;
    let mut in_list_depth = 0u8;
    let mut in_tbl = false;
    let mut tbl_rows: Vec<Vec<String>> = Vec::new();
    let mut cur_tr: Vec<String> = Vec::new();
    let mut cur_tc = String::new();
    let mut in_tc = false;
    let mut buf = String::new();

    loop {
        match reader.read_event()? {
            Event::Eof => break,
            Event::Start(tag) => match tag.local_name().as_ref() {
                b"page" if slides => {
                    if !cur_blocks.is_empty() {
                        sections.push(DocSection {
                            title: std::mem::take(&mut cur_title),
                            blocks: std::mem::take(&mut cur_blocks),
                            notes: None,
                        });
                    }
                    cur_title = attr_value(&tag, b"name")
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| format!("Slide {}", sections.len() + 1));
                }
                b"list" => in_list_depth = in_list_depth.saturating_add(1),
                b"table" => {
                    in_tbl = true;
                    tbl_rows.clear();
                }
                b"table-row" if in_tbl => cur_tr.clear(),
                b"table-cell" if in_tbl => {
                    in_tc = true;
                    cur_tc.clear();
                }
                b"h" => {
                    let lvl = attr_value(&tag, b"outline-level")
                        .and_then(|v| v.parse::<u8>().ok())
                        .unwrap_or(1)
                        .clamp(1, 4);
                    in_h = Some(lvl);
                    buf.clear();
                }
                b"p" => {
                    in_p = true;
                    buf.clear();
                }
                _ => {}
            },
            Event::Text(t) if in_p || in_h.is_some() => {
                buf.push_str(&t.decode()?);
            }
            Event::GeneralRef(r) if in_p || in_h.is_some() => {
                if let Some(s) = decode_entity_ref(&r) {
                    buf.push_str(&s);
                }
            }
            Event::End(tag) => match tag.local_name().as_ref() {
                b"list" => in_list_depth = in_list_depth.saturating_sub(1),
                b"h" if in_h.is_some() => {
                    let lvl = in_h.take().unwrap();
                    let t = buf.trim().to_owned();
                    if !t.is_empty() {
                        if plain.len() < MAX_BYTES {
                            let _ = writeln!(plain, "{t}");
                        }
                        cur_blocks.push(DocBlock::Heading {
                            level: lvl,
                            text: t,
                        });
                    }
                }
                b"p" if in_p => {
                    in_p = false;
                    let t = buf.trim().to_owned();
                    if t.is_empty() {
                        continue;
                    }
                    if in_tc {
                        if !cur_tc.is_empty() {
                            cur_tc.push('\n');
                        }
                        cur_tc.push_str(&t);
                    } else {
                        if plain.len() < MAX_BYTES {
                            let _ = writeln!(plain, "{t}");
                        }
                        let run = vec![TextRun {
                            text: t,
                            bold: false,
                            italic: false,
                            code: false,
                        }];
                        if in_list_depth > 0 {
                            cur_blocks.push(DocBlock::ListItem {
                                depth: in_list_depth.saturating_sub(1).min(4),
                                bullet: "•".into(),
                                runs: run,
                            });
                        } else {
                            cur_blocks.push(DocBlock::Paragraph { runs: run });
                        }
                    }
                }
                b"table-cell" if in_tc => {
                    in_tc = false;
                    if cur_tr.len() < MAX_TABLE_COLS {
                        cur_tr.push(std::mem::take(&mut cur_tc));
                    }
                }
                b"table-row" if in_tbl => {
                    if !cur_tr.is_empty() && tbl_rows.len() < 300 {
                        if plain.len() < MAX_BYTES {
                            let _ = writeln!(plain, "{}", cur_tr.join("\t"));
                        }
                        tbl_rows.push(std::mem::take(&mut cur_tr));
                    }
                }
                b"table" if in_tbl => {
                    in_tbl = false;
                    if !tbl_rows.is_empty() {
                        cur_blocks.push(DocBlock::Table {
                            rows: std::mem::take(&mut tbl_rows),
                        });
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }
    if !cur_blocks.is_empty() || sections.is_empty() {
        sections.push(DocSection {
            title: cur_title,
            blocks: cur_blocks,
            notes: None,
        });
    }
    ensure!(!plain.trim().is_empty());
    let ext = if slides { "ODP" } else { "ODT" };
    Ok((
        DocumentData {
            title: file_name(name).to_owned(),
            subtitle: format!("{ext} · {}", sections.len()),
            slides,
            sections,
            active_section: 0,
        },
        plain,
        false,
    ))
}

// ---------------------------------------------------------------------------
// EPUB & HTML
// ---------------------------------------------------------------------------

pub(super) fn parse_epub(path: &Path, name: &str) -> Result<(DocumentData, String, bool)> {
    let mut ar = ZipArch::new(BufReader::new(File::open(path)?))?;
    let mut budget = XML_BUDGET;
    let container = read_zip_text(&mut ar, "META-INF/container.xml", &mut budget)?;
    let opf_path = extract_opf_path(&container).ok_or_else(|| anyhow::anyhow!("Missing OPF"))?;
    let opf_dir = opf_path.rsplit_once('/').map_or("", |(dir, _)| dir);
    let opf = read_zip_text(&mut ar, &opf_path, &mut budget)?;
    let (book_title, author, spine) = parse_opf(&opf, opf_dir);
    ensure!(!spine.is_empty());

    let mut sections = Vec::new();
    let mut plain = String::new();
    let mut limited = spine.len() > 40;
    for (idx, item_path) in spine.into_iter().take(40).enumerate() {
        let Ok(xhtml) = read_zip_text(&mut ar, &item_path, &mut budget) else {
            limited = true;
            break;
        };
        let (title, blocks, text) = parse_html_blocks(&xhtml);
        if blocks.is_empty() {
            continue;
        }
        let sec_title = title.unwrap_or_else(|| format!("{} {}", tr("章节", "Chapter"), idx + 1));
        if plain.len() < MAX_BYTES {
            let _ = writeln!(plain, "── {sec_title} ──");
            plain.push_str(&text);
            plain.push('\n');
        }
        sections.push(DocSection {
            title: sec_title,
            blocks,
            notes: None,
        });
    }
    ensure!(!sections.is_empty());
    let title = book_title.unwrap_or_else(|| file_name(name).to_owned());
    let subtitle = if let Some(author) = author {
        format!(
            "EPUB · {author} · {} {}",
            sections.len(),
            tr("章", "chapters")
        )
    } else {
        format!("EPUB · {} {}", sections.len(), tr("章", "chapters"))
    };
    Ok((
        DocumentData {
            title,
            subtitle,
            slides: false,
            sections,
            active_section: 0,
        },
        plain,
        limited,
    ))
}

fn extract_opf_path(xml: &str) -> Option<String> {
    let mut reader = XmlReader::from_str(xml);
    loop {
        match reader.read_event() {
            Ok(Event::Eof) => break,
            Ok(Event::Start(tag)) | Ok(Event::Empty(tag)) => {
                if tag.local_name().as_ref() == b"rootfile"
                    && let Some(full) = attr_value(&tag, b"full-path")
                {
                    return Some(full);
                }
            }
            Err(_) => break,
            _ => {}
        }
    }
    None
}

fn parse_opf(xml: &str, opf_dir: &str) -> (Option<String>, Option<String>, Vec<String>) {
    let mut reader = XmlReader::from_str(xml);
    let mut title = None;
    let mut creator = None;
    let mut manifest: HashMap<String, String> = HashMap::new();
    let mut spine_ids: Vec<String> = Vec::new();
    let mut capture: Option<&'static str> = None;

    loop {
        match reader.read_event() {
            Ok(Event::Eof) => break,
            Ok(Event::Start(tag)) => match tag.local_name().as_ref() {
                b"title" if title.is_none() => capture = Some("title"),
                b"creator" if creator.is_none() => capture = Some("creator"),
                b"item" => {
                    if let (Some(id), Some(href)) =
                        (attr_value(&tag, b"id"), attr_value(&tag, b"href"))
                    {
                        manifest.insert(id, resolve_zip_rel(opf_dir, &href));
                    }
                }
                b"itemref" => {
                    if let Some(idref) = attr_value(&tag, b"idref") {
                        spine_ids.push(idref);
                    }
                }
                _ => {}
            },
            Ok(Event::Empty(tag)) => match tag.local_name().as_ref() {
                b"item" => {
                    if let (Some(id), Some(href)) =
                        (attr_value(&tag, b"id"), attr_value(&tag, b"href"))
                    {
                        manifest.insert(id, resolve_zip_rel(opf_dir, &href));
                    }
                }
                b"itemref" => {
                    if let Some(idref) = attr_value(&tag, b"idref") {
                        spine_ids.push(idref);
                    }
                }
                _ => {}
            },
            Ok(Event::Text(t)) if capture.is_some() => {
                if let Ok(s) = t.decode() {
                    let trimmed = s.trim();
                    if !trimmed.is_empty() {
                        match capture {
                            Some("title") => title = Some(trimmed.to_owned()),
                            Some("creator") => creator = Some(trimmed.to_owned()),
                            _ => {}
                        }
                    }
                }
            }
            Ok(Event::End(_)) => capture = None,
            Err(_) => break,
            _ => {}
        }
    }
    let spine = spine_ids
        .into_iter()
        .filter_map(|id| manifest.get(&id).cloned())
        .collect();
    (title, creator, spine)
}

/// Safe read-only HTML semantic extractor (zero script/style/external URL execution).
pub(super) fn parse_html_document(src: &str, name: &str) -> Option<DocumentData> {
    let (title, blocks, _) = parse_html_blocks(src);
    if blocks.is_empty() {
        return None;
    }
    Some(DocumentData {
        title: title.unwrap_or_else(|| file_name(name).to_owned()),
        subtitle: format!(
            "HTML · {} {}",
            blocks.len(),
            tr("内容块（安全纯文本渲染）", "blocks (safe read-only view)")
        ),
        slides: false,
        sections: vec![DocSection {
            title: file_name(name).to_owned(),
            blocks,
            notes: None,
        }],
        active_section: 0,
    })
}

fn parse_html_blocks(src: &str) -> (Option<String>, Vec<DocBlock>, String) {
    let mut reader = XmlReader::from_str(src);
    reader.config_mut().check_end_names = false;
    let mut title = None;
    let mut blocks = Vec::new();
    let mut plain = String::new();

    let mut skip_depth = 0usize;
    let mut in_title = false;
    let mut in_pre = false;
    let mut in_blockquote = false;
    let mut bold_depth = 0usize;
    let mut italic_depth = 0usize;
    let mut code_depth = 0usize;
    let mut heading: Option<u8> = None;
    let mut list_depth = 0u8;
    let mut in_li = false;
    let mut runs: Vec<TextRun> = Vec::new();
    let mut pre_buf = String::new();

    let mut in_table = false;
    let mut table_rows: Vec<Vec<String>> = Vec::new();
    let mut cur_tr: Vec<String> = Vec::new();
    let mut cur_cell = String::new();
    let mut in_cell = false;

    let flush_runs = |runs: &mut Vec<TextRun>,
                      blocks: &mut Vec<DocBlock>,
                      plain: &mut String,
                      heading: &mut Option<u8>,
                      in_li: bool,
                      list_depth: u8,
                      in_blockquote: bool| {
        if runs.is_empty() {
            return;
        }
        let text: String = runs.iter().map(|r| r.text.as_str()).collect();
        let trimmed = text.trim();
        if trimmed.is_empty() {
            runs.clear();
            return;
        }
        if plain.len() < MAX_BYTES {
            let _ = writeln!(plain, "{trimmed}");
        }
        if blocks.len() < 3_000 {
            if let Some(lvl) = heading.take() {
                blocks.push(DocBlock::Heading {
                    level: lvl,
                    text: trimmed.to_owned(),
                });
                runs.clear();
            } else if in_blockquote {
                blocks.push(DocBlock::Quote(trimmed.to_owned()));
                runs.clear();
            } else if in_li {
                blocks.push(DocBlock::ListItem {
                    depth: list_depth.saturating_sub(1).min(4),
                    bullet: "•".into(),
                    runs: std::mem::take(runs),
                });
            } else {
                blocks.push(DocBlock::Paragraph {
                    runs: std::mem::take(runs),
                });
            }
        } else {
            runs.clear();
        }
    };

    loop {
        match reader.read_event() {
            Ok(Event::Eof) => break,
            Ok(Event::Start(tag)) => {
                let name = String::from_utf8_lossy(tag.local_name().as_ref()).to_ascii_lowercase();
                if skip_depth > 0 {
                    skip_depth += 1;
                    continue;
                }
                if matches!(
                    name.as_str(),
                    "script" | "style" | "noscript" | "template" | "svg"
                ) {
                    skip_depth = 1;
                    continue;
                }
                match name.as_str() {
                    "title" => in_title = true,
                    "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                        flush_runs(
                            &mut runs,
                            &mut blocks,
                            &mut plain,
                            &mut heading,
                            in_li,
                            list_depth,
                            in_blockquote,
                        );
                        heading = Some(name[1..].parse::<u8>().unwrap_or(2).min(4));
                    }
                    "p" | "div" | "section" | "article" | "header" | "footer" => {
                        if !in_cell {
                            flush_runs(
                                &mut runs,
                                &mut blocks,
                                &mut plain,
                                &mut heading,
                                in_li,
                                list_depth,
                                in_blockquote,
                            );
                        }
                    }
                    "ul" | "ol" => list_depth = list_depth.saturating_add(1),
                    "li" => {
                        flush_runs(
                            &mut runs,
                            &mut blocks,
                            &mut plain,
                            &mut heading,
                            in_li,
                            list_depth,
                            in_blockquote,
                        );
                        in_li = true;
                    }
                    "blockquote" => {
                        flush_runs(
                            &mut runs,
                            &mut blocks,
                            &mut plain,
                            &mut heading,
                            in_li,
                            list_depth,
                            in_blockquote,
                        );
                        in_blockquote = true;
                    }
                    "pre" => {
                        flush_runs(
                            &mut runs,
                            &mut blocks,
                            &mut plain,
                            &mut heading,
                            in_li,
                            list_depth,
                            in_blockquote,
                        );
                        in_pre = true;
                        pre_buf.clear();
                    }
                    "b" | "strong" => bold_depth += 1,
                    "i" | "em" => italic_depth += 1,
                    "code" | "kbd" | "samp" => code_depth += 1,
                    "table" => {
                        flush_runs(
                            &mut runs,
                            &mut blocks,
                            &mut plain,
                            &mut heading,
                            in_li,
                            list_depth,
                            in_blockquote,
                        );
                        in_table = true;
                        table_rows.clear();
                    }
                    "tr" if in_table => cur_tr.clear(),
                    "td" | "th" if in_table => {
                        in_cell = true;
                        cur_cell.clear();
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(tag)) => {
                if skip_depth > 0 {
                    continue;
                }
                let name = String::from_utf8_lossy(tag.local_name().as_ref()).to_ascii_lowercase();
                match name.as_str() {
                    "br" => {
                        if in_pre {
                            pre_buf.push('\n');
                        } else if in_cell {
                            cur_cell.push(' ');
                        } else {
                            push_run(
                                &mut runs,
                                TextRun {
                                    text: "\n".into(),
                                    bold: false,
                                    italic: false,
                                    code: false,
                                },
                            );
                        }
                    }
                    "hr" => {
                        flush_runs(
                            &mut runs,
                            &mut blocks,
                            &mut plain,
                            &mut heading,
                            in_li,
                            list_depth,
                            in_blockquote,
                        );
                        blocks.push(DocBlock::Divider);
                    }
                    _ => {}
                }
            }
            Ok(Event::Text(t)) if skip_depth == 0 => {
                let Ok(decoded) = t.decode() else { continue };
                if in_title {
                    let s = decoded.trim();
                    if !s.is_empty() && title.is_none() {
                        title = Some(s.to_owned());
                    }
                } else if in_pre {
                    pre_buf.push_str(&decoded);
                } else if in_cell {
                    let collapsed = collapse_ws(&decoded);
                    if !collapsed.is_empty() {
                        if !cur_cell.is_empty() && !cur_cell.ends_with(' ') {
                            cur_cell.push(' ');
                        }
                        cur_cell.push_str(&collapsed);
                    }
                } else {
                    let collapsed = collapse_ws(&decoded);
                    if !collapsed.is_empty() {
                        push_run(
                            &mut runs,
                            TextRun {
                                text: collapsed,
                                bold: bold_depth > 0,
                                italic: italic_depth > 0,
                                code: code_depth > 0,
                            },
                        );
                    }
                }
            }
            Ok(Event::GeneralRef(r)) if skip_depth == 0 => {
                if let Some(s) = decode_entity_ref(&r) {
                    if in_pre {
                        pre_buf.push_str(&s);
                    } else if in_cell {
                        cur_cell.push_str(&s);
                    } else if !in_title {
                        push_run(
                            &mut runs,
                            TextRun {
                                text: s,
                                bold: bold_depth > 0,
                                italic: italic_depth > 0,
                                code: code_depth > 0,
                            },
                        );
                    }
                }
            }
            Ok(Event::End(tag)) => {
                if skip_depth > 0 {
                    skip_depth -= 1;
                    continue;
                }
                let name = String::from_utf8_lossy(tag.local_name().as_ref()).to_ascii_lowercase();
                match name.as_str() {
                    "title" => in_title = false,
                    "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "p" | "div" | "section"
                    | "article" => {
                        if !in_cell {
                            flush_runs(
                                &mut runs,
                                &mut blocks,
                                &mut plain,
                                &mut heading,
                                in_li,
                                list_depth,
                                in_blockquote,
                            );
                        }
                    }
                    "li" => {
                        flush_runs(
                            &mut runs,
                            &mut blocks,
                            &mut plain,
                            &mut heading,
                            in_li,
                            list_depth,
                            in_blockquote,
                        );
                        in_li = false;
                    }
                    "ul" | "ol" => list_depth = list_depth.saturating_sub(1),
                    "blockquote" => {
                        flush_runs(
                            &mut runs,
                            &mut blocks,
                            &mut plain,
                            &mut heading,
                            in_li,
                            list_depth,
                            in_blockquote,
                        );
                        in_blockquote = false;
                    }
                    "pre" => {
                        in_pre = false;
                        let code = pre_buf.trim_end().to_owned();
                        if !code.is_empty() && blocks.len() < 3_000 {
                            if plain.len() < MAX_BYTES {
                                let _ = writeln!(plain, "{code}");
                            }
                            blocks.push(DocBlock::Code {
                                lang: String::new(),
                                text: code,
                            });
                        }
                        pre_buf.clear();
                    }
                    "b" | "strong" => bold_depth = bold_depth.saturating_sub(1),
                    "i" | "em" => italic_depth = italic_depth.saturating_sub(1),
                    "code" | "kbd" | "samp" => code_depth = code_depth.saturating_sub(1),
                    "td" | "th" if in_cell => {
                        in_cell = false;
                        if cur_tr.len() < MAX_TABLE_COLS {
                            cur_tr.push(cur_cell.trim().to_owned());
                        }
                    }
                    "tr" if in_table => {
                        if !cur_tr.is_empty() && table_rows.len() < 300 {
                            if plain.len() < MAX_BYTES {
                                let _ = writeln!(plain, "{}", cur_tr.join("\t"));
                            }
                            table_rows.push(std::mem::take(&mut cur_tr));
                        }
                    }
                    "table" if in_table => {
                        in_table = false;
                        if !table_rows.is_empty() && blocks.len() < 3_000 {
                            blocks.push(DocBlock::Table {
                                rows: std::mem::take(&mut table_rows),
                            });
                        }
                    }
                    _ => {}
                }
            }
            Err(_) => break,
            _ => {}
        }
    }
    flush_runs(
        &mut runs,
        &mut blocks,
        &mut plain,
        &mut heading,
        in_li,
        list_depth,
        in_blockquote,
    );
    (title, blocks, plain)
}

fn collapse_ws(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_ws = false;
    for ch in s.chars() {
        if ch.is_whitespace() {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            out.push(ch);
            prev_ws = false;
        }
    }
    out
}

fn append_block_plain(out: &mut String, block: &DocBlock) {
    if out.len() >= MAX_BYTES {
        return;
    }
    match block {
        DocBlock::Heading { text, .. } => {
            let _ = writeln!(out, "{text}");
        }
        DocBlock::Paragraph { runs } | DocBlock::ListItem { runs, .. } => {
            for r in runs {
                out.push_str(&r.text);
            }
            out.push('\n');
        }
        DocBlock::Quote(q) => {
            let _ = writeln!(out, "> {q}");
        }
        DocBlock::Code { text, .. } => {
            let _ = writeln!(out, "{text}");
        }
        DocBlock::Table { rows } => {
            for r in rows {
                let _ = writeln!(out, "{}", r.join("\t"));
            }
        }
        DocBlock::Image { caption, .. } => {
            let _ = writeln!(out, "[Image: {caption}]");
        }
        DocBlock::Divider => {
            let _ = writeln!(out, "---");
        }
    }
}
