use super::*;
use anyhow::{Context as _, Result, ensure};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
};
use tokio::io::AsyncReadExt;

mod formats;
mod highlight;
mod office;
mod svg;
mod views;
pub(crate) use formats::{pdf_worker, shutdown_pdf_worker};
pub(in crate::app) use views::paint_checkerboard;
mod reader;
pub(super) use reader::Reader;
pub(super) mod links;

enum Insert {
    Attachment(PathBuf),
    Text(String),
}

// Dropping a picker job cancels queued work. Keep the permit on the blocking
// thread itself, so even a timed out codec cannot flood the worker pool.
async fn read_local<T: Send + 'static>(
    f: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    static LIMIT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
    let permit = LIMIT.acquire().await?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        f()
    })
    .await?
}

const MAX_BYTES: usize = 384 * 1024;
const MAX_LINES: usize = 12000;
const MAX_FILES: usize = 25_000;
const MAX_MATCHES: usize = 500;

#[derive(Clone)]
struct FileHit {
    name: String,
    lower: String,
    line: Option<usize>,
    excerpt: String,
}

impl FileHit {
    fn new(name: &str, line: Option<usize>, excerpt: &str) -> Option<Self> {
        let name = name.trim_start_matches(".\\").trim_start_matches("./");
        let path = Path::new(name);
        if name.is_empty()
            || !path
                .components()
                .all(|p| matches!(p, std::path::Component::Normal(_)))
        {
            return None;
        }
        Some(Self {
            name: name.into(),
            lower: name.replace('\\', "/").to_lowercase(),
            line,
            excerpt: short(excerpt.trim(), 280),
        })
    }
}

struct Listing {
    rows: Vec<FileHit>,
    limited: bool,
    errors: bool,
}

fn parse_rows(bytes: &[u8], content: bool, limit: usize) -> Listing {
    let mut rows = Vec::new();
    let mut limited = false;
    for raw in bytes.split_inclusive(|b| *b == if content { b'\n' } else { 0 }) {
        if !raw.ends_with(&[if content { b'\n' } else { 0 }]) {
            limited = true;
            break;
        }
        if rows.len() >= limit {
            limited = true;
            break;
        }
        let raw = &raw[..raw.len() - 1];
        let row = if content {
            let Some(split) = raw.iter().position(|b| *b == 0) else {
                continue;
            };
            let Ok(name) = std::str::from_utf8(&raw[..split]) else {
                continue;
            };
            let text = String::from_utf8_lossy(&raw[split + 1..]);
            let Some((line, body)) = text.split_once(':') else {
                continue;
            };
            let Ok(line) = line.parse::<usize>() else {
                continue;
            };
            FileHit::new(name, Some(line), body)
        } else {
            let Ok(name) = std::str::from_utf8(raw) else {
                continue;
            };
            FileHit::new(name, None, "")
        };
        if let Some(row) = row {
            rows.push(row);
        }
    }
    if !content {
        rows.sort_unstable_by(|a, b| a.lower.cmp(&b.lower));
    }
    Listing {
        rows,
        limited,
        errors: false,
    }
}

async fn scan(root: &Path, pattern: Option<&str>) -> Result<Listing> {
    ensure!(root.is_absolute());
    let engine = tokio::task::spawn_blocking(crate::runtime::prepare).await??;
    let exe = engine.with_file_name("rg.exe");
    let mut cmd = tokio::process::Command::new(exe);
    cmd.current_dir(root)
        .creation_flags(0x08000000)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .args([
            "--no-config",
            "--no-messages",
            "--color=never",
            "--null",
            "--glob",
            "!**/target/**",
            "--glob",
            "!**/node_modules/**",
        ]);
    if let Some(term) = pattern {
        ensure!(!term.trim().is_empty() && !term.contains(['\n', '\r', '\0']));
        cmd.args([
            "--line-number",
            "--no-heading",
            "--with-filename",
            "--max-filesize=2M",
            "--max-columns=500",
            "--max-columns-preview",
            "--fixed-strings",
            "--ignore-case",
            "--max-count=100",
            "-e",
            term,
        ]);
    } else {
        cmd.arg("--files");
    }
    let mut child = cmd.arg(".").spawn()?;
    const BYTES: u64 = 8 * 1024 * 1024;
    let mut stdout = child.stdout.take().context("stdout")?.take(BYTES);
    let mut buffer = Vec::new();
    stdout.read_to_end(&mut buffer).await?;
    let clipped = stdout.limit() == 0;
    if clipped {
        let _ = child.start_kill();
    }
    let status = child.wait().await?;
    let mut result = parse_rows(
        &buffer,
        pattern.is_some(),
        if pattern.is_some() {
            MAX_MATCHES
        } else {
            MAX_FILES
        },
    );
    result.limited |= clipped;
    result.errors = !clipped && !matches!(status.code(), Some(0 | 1));
    Ok(result)
}

#[derive(Default)]
struct Rows {
    wrap: bool,
    columns: usize,
    max_cols: usize,
    // Source line and UTF-8 offsets. Copy and snippet actions use the original lines.
    spans: Vec<(usize, usize, usize)>,
}

impl Rows {
    fn prepare(&mut self, lines: &[String], width: f32, advance: f32, gutter: f32) {
        let columns = if self.wrap {
            (((width - gutter - 14.) / advance.max(1.)).floor() as usize).clamp(12, 240)
        } else {
            1024
        };
        if self.columns == columns {
            return;
        }
        self.columns = columns;
        self.max_cols = 0;
        self.spans.clear();
        for (line, s) in lines.iter().enumerate() {
            let mut start = 0;
            let mut count = 0;
            if s.len() > columns / 4 || !self.wrap {
                for (i, c) in s.char_indices() {
                    let n = if c == '\t' {
                        4
                    } else if c.is_ascii() {
                        1
                    } else {
                        2
                    };
                    if count + n > columns {
                        self.max_cols = self.max_cols.max(count);
                        self.spans.push((line, start, i));
                        start = i;
                        count = 0;
                    }
                    count += n;
                }
            }
            self.max_cols = self.max_cols.max(count);
            self.spans.push((line, start, s.len()));
        }
    }
}

#[derive(Default)]
struct SourceFind {
    open: bool,
    focus: bool,
    query: String,
    searched: String,
    matches: Vec<(usize, usize)>,
    current: usize,
}

impl SourceFind {
    fn sync(&mut self, lines: &[String]) -> bool {
        let trimmed = self.query.trim();
        if self.searched == trimmed {
            return false;
        }
        self.searched = trimmed.to_owned();
        self.matches.clear();
        self.current = 0;
        if trimmed.is_empty() {
            return false;
        }
        let needle = trimmed.to_ascii_lowercase();
        for (li, line) in lines.iter().enumerate() {
            let lower = line.to_ascii_lowercase();
            let mut pos = 0;
            if lower.len() == line.len() {
                while let Some(rel) = lower[pos..].find(&needle) {
                    let at = pos + rel;
                    self.matches.push((li, at));
                    pos = at + needle.len().max(1);
                    if self.matches.len() >= 2_000 {
                        return true;
                    }
                }
            } else {
                let q_chars: Vec<char> = needle.chars().collect();
                let s_chars: Vec<(usize, char)> = line.char_indices().collect();
                let mut ci = 0;
                while ci + q_chars.len() <= s_chars.len() {
                    if s_chars[ci..ci + q_chars.len()]
                        .iter()
                        .zip(&q_chars)
                        .all(|((_, sc), qc)| sc.to_lowercase().next() == Some(*qc))
                    {
                        self.matches.push((li, s_chars[ci].0));
                        ci += q_chars.len();
                        if self.matches.len() >= 2_000 {
                            return true;
                        }
                    } else {
                        ci += 1;
                    }
                }
            }
        }
        true
    }
}

struct Preview {
    markdown: Option<reader::Markdown>,
    rows: Rows,
    info: formats::Info,
    show_rich: bool,
    name: String,
    lines: Vec<String>,
    line_states: Vec<highlight::LineState>,
    galleys: highlight::GalleyCache,
    find: SourceFind,
    limited: bool,
    anchor: usize,
    cursor: usize,
    scroll: bool,
}

impl Preview {
    #[cfg(test)]
    fn read(root: &Path, hit: &FileHit) -> Result<Self> {
        Self::page(root, hit, 0)
    }
    fn page(root: &Path, hit: &FileHit, page: u32) -> Result<Self> {
        let root = root.canonicalize()?;
        let src = root.join(&hit.name).canonicalize()?;
        ensure!(src.starts_with(&root) && src.is_file());
        let (info, mut text, mut limited) =
            formats::decode(&src, &hit.name, page, hit.line.is_some())?;
        if text.len() > MAX_BYTES {
            text.truncate(text.floor_char_boundary(MAX_BYTES));
            limited = true;
        }
        let mut lines: Vec<_> = text.lines().take(MAX_LINES + 1).map(String::from).collect();
        if lines.len() > MAX_LINES {
            limited = true;
            lines.truncate(MAX_LINES);
        }
        if lines.is_empty() {
            lines.push(String::new());
        }
        let at = hit.line.unwrap_or(1).saturating_sub(1);
        ensure!(at < lines.len());
        let line_states = highlight::line_states(info.lang, &lines);
        let markdown = (!info.transformed
            && matches!(
                crate::media::ext(&hit.name).as_str(),
                "md" | "markdown" | "mdown" | "mkdn" | "mkd" | "mdx"
            ))
        .then(|| reader::Markdown::new(&lines, &root, &src, hit.line.is_none()));
        let show_rich = info.rich.is_some() && hit.line.is_none();
        Ok(Self {
            markdown,
            rows: Rows {
                wrap: true,
                ..Default::default()
            },
            name: hit.name.clone(),
            info,
            show_rich,
            lines,
            line_states,
            galleys: highlight::GalleyCache::default(),
            find: SourceFind::default(),
            limited,
            anchor: at,
            cursor: at,
            scroll: true,
        })
    }

    fn has_source_toggle(&self) -> bool {
        matches!(
            self.info.rich.as_ref(),
            Some(
                formats::RichView::Table(_)
                    | formats::RichView::Document(_)
                    | formats::RichView::Json(_)
                    | formats::RichView::Svg(_)
                    | formats::RichView::Archive(_)
                    | formats::RichView::Hex(_)
            )
        )
    }

    fn is_source(&self) -> bool {
        if self.info.rich.is_some() {
            return self.has_source_toggle() && !self.show_rich;
        }
        self.markdown.as_ref().is_none_or(|doc| !doc.rendered)
    }

    fn art(&self) -> Art {
        match self.info.rich.as_ref() {
            Some(formats::RichView::Visual(_) | formats::RichView::Svg(_)) => Art::Monitor,
            Some(formats::RichView::Archive(_)) => Art::Folder,
            Some(formats::RichView::Document(_)) => Art::Write,
            Some(formats::RichView::Table(_) | formats::RichView::Json(_)) => Art::Files,
            _ if self.markdown.is_some() => Art::Write,
            _ if !matches!(self.info.lang, highlight::Lang::Plain) => Art::Terminal,
            _ => Art::Files,
        }
    }

    // Use the same viewer for search results and links in the conversation.
    fn body(&mut self, ui: &mut Ui, append: Option<&mut String>) -> Option<u32> {
        if let Some(formats::RichView::Visual(visual)) = &mut self.info.rich {
            return views::show_visual(ui, visual, &self.name);
        }
        if let Some(formats::RichView::Audio(audio)) = &mut self.info.rich {
            views::show_audio(ui, audio, &self.name);
            return None;
        }

        // Ctrl+F opens in-file search in Source mode
        if self.is_source()
            && ui.input(|i| (i.modifiers.ctrl || i.modifiers.command) && i.key_pressed(Key::F))
        {
            self.find.open = true;
            self.find.focus = true;
        }

        let (a, b) = self.range();
        let has_toggle = self.has_source_toggle();
        let rich_label = match self.info.rich.as_ref() {
            Some(formats::RichView::Table(_)) => tr("表格", "Table"),
            Some(formats::RichView::Json(_)) => tr("树形", "Tree"),
            Some(formats::RichView::Archive(_)) => tr("归档", "Archive"),
            Some(formats::RichView::Hex(_)) => tr("十六进制", "Hex"),
            Some(formats::RichView::Document(d)) if d.slides => tr("幻灯片", "Slides"),
            _ => tr("预览", "Preview"),
        };
        let source_label = match self.info.rich.as_ref() {
            Some(formats::RichView::Document(_) | formats::RichView::Archive(_)) => {
                tr("纯文本", "Text")
            }
            Some(formats::RichView::Hex(_)) => tr("文本转储", "Dump"),
            _ => tr("源码", "Source"),
        };

        ui.horizontal_wrapped(|ui| {
            if has_toggle {
                if ui
                    .pixel_selectable_label(self.show_rich, rich_label)
                    .clicked()
                {
                    self.show_rich = true;
                }
                if ui
                    .pixel_selectable_label(!self.show_rich, source_label)
                    .clicked()
                {
                    self.show_rich = false;
                }
                if !self.show_rich {
                    ui.separator();
                }
            } else if let Some(doc) = &mut self.markdown {
                doc.toggle(ui);
            }
            if self.is_source() {
                if ui
                    .pixel_selectable_label(self.rows.wrap, tr("换行", "Wrap"))
                    .clicked()
                {
                    self.rows.wrap = !self.rows.wrap;
                    self.scroll = true;
                }
                if ui
                    .pixel_selectable_label(self.find.open, tr("查找", "Find"))
                    .on_hover_text("Ctrl+F")
                    .clicked()
                {
                    self.find.open = !self.find.open;
                    if self.find.open {
                        self.find.focus = true;
                    } else {
                        self.find.query.clear();
                        self.find.searched.clear();
                        self.find.matches.clear();
                    }
                }
                ui.weak(if a == b {
                    format!("L{}", a + 1)
                } else {
                    format!("L{} – L{}", a + 1, b + 1)
                })
                .on_hover_text(tr("按住 Shift 点选多行", "Shift-click to select a range"));
                if let Some(append) = append {
                    if tool(ui, Icon::Copy, tr("复制选中行", "Copy selection")).clicked() {
                        ui.ctx().copy_text(self.selected());
                    }
                    if tool(ui, Icon::Files, tr("复制全部文本", "Copy all")).clicked() {
                        ui.ctx().copy_text(self.lines.join("\n"));
                    }
                    if tool(ui, Icon::Plus, tr("追加选中行到输入框", "Append selection")).clicked()
                    {
                        *append = self.excerpt();
                    }
                }
            }
            if self.limited {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    tr("预览已截断", "Truncated preview"),
                );
            }
        });

        // Inline Find bar in Source mode
        if self.is_source() && self.find.open {
            let mut jump = false;
            ui.horizontal(|ui| {
                let resp = ui.add(
                    crate::widgets::TextEdit::singleline(&mut self.find.query)
                        .hint_text(tr("文件内查找…", "Find in file…"))
                        .desired_width((ui.available_width() - 180.).clamp(96., 240.))
                        .char_limit(128),
                );
                if self.find.focus {
                    resp.request_focus();
                    self.find.focus = false;
                }
                if self.find.sync(&self.lines) && !self.find.matches.is_empty() {
                    jump = true;
                }
                let enter = resp.has_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                let esc = resp.has_focus() && ui.input(|i| i.key_pressed(Key::Escape));
                let shift = ui.input(|i| i.modifiers.shift);
                if esc {
                    self.find.open = false;
                    self.find.query.clear();
                    self.find.searched.clear();
                    self.find.matches.clear();
                }
                let count = self.find.matches.len();
                if count > 0 {
                    ui.weak(format!("{} / {count}", self.find.current + 1));
                    if tool(ui, Icon::ChevronUp, tr("上一个", "Previous")).clicked()
                        || (enter && shift)
                    {
                        self.find.current = (self.find.current + count - 1) % count;
                        jump = true;
                    }
                    if tool(ui, Icon::ChevronDown, tr("下一个", "Next")).clicked()
                        || (enter && !shift)
                    {
                        self.find.current = (self.find.current + 1) % count;
                        jump = true;
                    }
                } else if !self.find.searched.is_empty() {
                    ui.colored_label(ui.visuals().warn_fg_color, tr("无匹配", "No matches"));
                }
                if tool(ui, Icon::X, tr("关闭查找", "Close find")).clicked() {
                    self.find.open = false;
                    self.find.query.clear();
                    self.find.searched.clear();
                    self.find.matches.clear();
                }
            });
            if jump && let Some(&(line, _)) = self.find.matches.get(self.find.current) {
                self.anchor = line;
                self.cursor = line;
                self.scroll = true;
            }
        }

        if self.show_rich
            && let Some(rich) = &mut self.info.rich
        {
            match rich {
                formats::RichView::Table(t) => views::show_table(ui, t, &self.name),
                formats::RichView::Document(d) => views::show_document(ui, d, &self.name),
                formats::RichView::Json(j) => views::show_json(ui, j, &self.name),
                formats::RichView::Svg(s) => s.show(ui, &self.name),
                formats::RichView::Archive(a) => views::show_archive(ui, a, &self.name),
                formats::RichView::Hex(h) => views::show_hex(ui, h, &self.name),
                formats::RichView::Visual(_) | formats::RichView::Audio(_) => {}
            }
            return None;
        }
        if let Some(doc) = &mut self.markdown
            && doc.rendered
        {
            doc.show(ui, &self.name);
            return None;
        }
        self.source(ui, a, b);
        None
    }

    fn source(&mut self, ui: &mut Ui, a: usize, b: usize) {
        let room = ui.available_height().max(50.);
        let line_height = ui.text_style_height(&TextStyle::Monospace).max(17.0) + 4.0;
        let width = (ui.available_width() - 14.).max(1.);
        let font = TextStyle::Monospace.resolve(ui.style());
        let advance = ui
            .painter()
            .layout_no_wrap("M".into(), font.clone(), ink(ui))
            .size()
            .x
            .max(6.);
        let digits = self.lines.len().max(99).to_string().len();
        let gutter = (digits as f32 * advance + 18.).clamp(44., 78.);
        self.rows.prepare(&self.lines, width, advance, gutter);

        let palette = highlight::Palette::for_ui(ui);
        let query_lower = self.find.searched.to_ascii_lowercase();
        let active_match = self.find.matches.get(self.find.current).copied();
        self.galleys.sync((
            ui.visuals().dark_mode,
            font.size.to_bits(),
            accent(ui),
            self.rows.columns,
            highlight::hash_str(&query_lower),
            active_match,
        ));

        let min_content_w = if self.rows.wrap {
            width
        } else {
            width.max(self.rows.max_cols as f32 * advance + gutter + 28.)
        };

        let mut area = ScrollArea::both()
            .auto_shrink([false, false])
            .id_salt(("source-view", &self.name))
            .max_height(room);
        if std::mem::take(&mut self.scroll) {
            let row = self.rows.spans.partition_point(|s| s.0 < self.cursor);
            area = area
                .horizontal_scroll_offset(0.)
                .vertical_scroll_offset((row as f32 * line_height - room / 2.0).max(0.0));
        }
        ui.spacing_mut().item_spacing.y = 0.0;
        let lang = self.info.lang;
        area.show_rows(ui, line_height, self.rows.spans.len(), |ui, range| {
            for row in range {
                let (i, start, end) = self.rows.spans[row];
                let selected = (a..=b).contains(&i);
                let active_col = active_match.and_then(|(ml, mc)| (ml == i).then_some(mc));
                let state = self.line_states.get(i).copied().unwrap_or_default();
                let full_line = &self.lines[i];
                let galley = self.galleys.get_or_insert(row, || {
                    let job = highlight::build_job(
                        lang,
                        state,
                        full_line,
                        start..end,
                        &font,
                        &palette,
                        (&query_lower, active_col),
                    );
                    ui.painter().layout_job(job)
                });
                let row_w = min_content_w.max(galley.size().x + gutter + 18.0);
                let (rect, response) =
                    ui.allocate_exact_size(vec2(row_w, line_height), Sense::click());
                if selected || response.hovered() {
                    ui.painter().rect_filled(
                        rect,
                        0,
                        accent(ui).gamma_multiply(if selected { 0.13 } else { 0.055 }),
                    );
                }
                let left = rect.left_center();
                let dim = if selected { accent(ui) } else { muted(ui) };
                ui.painter().text(
                    left + vec2(gutter - 10., 0.),
                    Align2::RIGHT_CENTER,
                    if start == 0 {
                        (i + 1).to_string()
                    } else {
                        "·".into()
                    },
                    FontId::monospace((font.size - 1.5).clamp(10.5, 13.)),
                    dim,
                );
                ui.painter().vline(
                    left.x + gutter - 3.,
                    rect.y_range(),
                    if selected {
                        Stroke::new(2.0_f32, accent(ui))
                    } else {
                        line(ui)
                    },
                );
                ui.painter().galley(
                    rect.left_top() + vec2(gutter + 6.0, (line_height - galley.size().y) * 0.5),
                    galley,
                    ink(ui),
                );
                if response.clicked() {
                    if !ui.input(|v| v.modifiers.shift) {
                        self.anchor = i;
                    }
                    self.cursor = i;
                }
            }
        });
    }

    fn range(&self) -> (usize, usize) {
        (self.anchor.min(self.cursor), self.anchor.max(self.cursor))
    }
    fn selected(&self) -> String {
        let (a, b) = self.range();
        self.lines[a..=b].join("\n")
    }
    fn excerpt(&self) -> String {
        if self.info.transformed {
            format!("{} · {}\n{}", self.name, self.info.kind, self.selected())
        } else {
            self.snippet()
        }
    }
    fn snippet(&self) -> String {
        let (a, b) = self.range();
        let code = self.selected();
        let fence = "~".repeat(
            3 + code
                .lines()
                .map(|s| s.trim_start().chars().take_while(|&ch| ch == '~').count())
                .max()
                .unwrap_or(0),
        );
        format!(
            "{}#L{}-L{}\n{fence}\n{code}\n{fence}",
            self.name,
            a + 1,
            b + 1
        )
    }
}

#[derive(Default)]
pub(super) struct Browser {
    pub open: bool,
    cwd: String,
    query: String,
    content: bool,
    searched: String,
    focus: bool,
    rows: Vec<FileHit>,
    visible: Vec<usize>,
    limited: bool,
    message: String,
    scan: Option<Task<Listing>>,
    read: Option<Task<Preview>>,
    preview: Option<Preview>,
    chosen: Option<usize>,
}

struct Task<T> {
    job: tokio::task::JoinHandle<()>,
    rx: mpsc::Receiver<Result<T>>,
}
impl<T> Drop for Task<T> {
    fn drop(&mut self) {
        self.job.abort();
    }
}
impl<T: Send + 'static> Task<T> {
    fn new(
        ctx: &Context,
        future: impl std::future::Future<Output = Result<T>> + Send + 'static,
    ) -> Self {
        let ctx = ctx.clone();
        let (tx, rx) = mpsc::channel();
        let job = tokio::spawn(async move {
            let value = tokio::time::timeout(Duration::from_secs(20), future)
                .await
                .unwrap_or_else(|_| Err(anyhow::anyhow!("timeout")));
            let _ = tx.send(value);
            ctx.request_repaint();
        });
        Self { rx, job }
    }
    fn poll(slot: &mut Option<Self>) -> Option<Result<T>> {
        let result = match slot.as_ref()?.rx.try_recv() {
            Ok(res) => res,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(_) => Err(anyhow::anyhow!("aborted")),
        };
        *slot = None;
        Some(result)
    }
}

impl Browser {
    #[cfg(feature = "ui-smoke")]
    pub(super) fn preview_first(&mut self, ctx: &Context) {
        if self.chosen.is_none() && !self.rows.is_empty() {
            let name = std::env::var("PREVIEW_FILE").unwrap_or_default();
            let target = self
                .rows
                .iter()
                .position(|hit| hit.name == name)
                .unwrap_or(0);
            self.select(target, ctx);
        }
        if let Some(p) = &mut self.preview {
            p.anchor = 2;
            p.cursor = 5.min(p.lines.len() - 1);
            p.anchor = p.anchor.min(p.cursor);
        }
    }
    #[cfg(feature = "ui-smoke")]
    pub(super) fn loading(&self) -> bool {
        self.scan.is_some() || self.read.is_some()
    }
    fn filter(&mut self) {
        let query = self.query.trim().replace('\\', "/").to_lowercase();
        self.visible.clear();
        self.visible.extend(
            self.rows
                .iter()
                .enumerate()
                .filter_map(|(i, h)| (self.content || h.lower.contains(&query)).then_some(i)),
        );
    }
    fn refresh(&mut self, ctx: &Context) {
        self.scan = None;
        self.read = None;
        self.chosen = None;
        self.rows.clear();
        self.visible.clear();
        self.preview = None;
        self.limited = false;
        self.message.clear();
        if self.content && self.query.trim().is_empty() {
            return;
        }
        self.searched = self.query.trim().to_owned();
        let pattern = self.content.then(|| self.searched.clone());
        let root = PathBuf::from(&self.cwd);
        self.scan = Some(Task::new(ctx, async move {
            scan(&root, pattern.as_deref()).await
        }));
    }
    fn select(&mut self, index: usize, ctx: &Context) {
        self.select_page(index, ctx, 0);
    }
    fn select_page(&mut self, index: usize, ctx: &Context, page: u32) {
        let Some(hit) = self.rows.get(index).cloned() else {
            return;
        };
        let root = PathBuf::from(&self.cwd);
        if self.chosen != Some(index) {
            self.preview = None;
        }
        self.chosen = Some(index);
        self.message.clear();
        self.read = Some(Task::new(ctx, async move {
            read_local(move || Preview::page(&root, &hit, page)).await
        }));
    }
    fn update(&mut self) {
        if let Some(res) = Task::poll(&mut self.scan) {
            match res {
                Ok(list) => {
                    self.rows = list.rows;
                    self.limited = list.limited;
                    if list.errors {
                        self.message =
                            tr("部分位置无法读取。", "Some paths could not be read.").into();
                    }
                    self.filter();
                }
                Err(_) => {
                    self.message = tr(
                        "无法搜索，请检查目录或重试。",
                        "Search failed. Check the folder or retry.",
                    )
                    .into()
                }
            }
        }
        if let Some(res) = Task::poll(&mut self.read) {
            match res {
                Ok(mut preview) => {
                    if let Some(old) = self.preview.as_ref().and_then(|v| v.info.visual())
                        && let Some(new) = preview.info.visual_mut()
                    {
                        new.zoom = old.zoom;
                        new.fit_mode = old.fit_mode;
                    }
                    self.preview = Some(preview);
                }
                Err(_) => {
                    self.message = tr(
                        "此处不能预览。请检查文件编码、位置或行号是否超出预览范围。",
                        "Cannot preview this file, encoding or line range.",
                    )
                    .into()
                }
            }
        }
    }

    fn show(&mut self, ui: &mut Ui) -> Option<Insert> {
        let w = (ui.ctx().content_rect().width() - 72.0).min(1060.0);
        let h = (ui.ctx().content_rect().height() - 236.0).clamp(210.0, 560.0);
        ui.set_width(w);
        self.update();
        let mut insert = None;
        let mut next_page = None;
        ui.horizontal(|ui| {
            let (icon, _) = ui.allocate_exact_size(Vec2::splat(25.), Sense::hover());
            pixel::paint(ui, Art::Folder, icon.center(), 24., 0.);
            ui.heading(tr("项目文件", "Project files"));
            ui.weak(short(file_name(&self.cwd), 30))
                .on_hover_text(&self.cwd);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if tool(ui, Icon::X, tr("关闭", "Close")).clicked() {
                    self.open = false;
                }
                if tool(ui, Icon::RefreshCw, tr("刷新", "Refresh")).clicked() {
                    self.refresh(ui.ctx());
                }
            });
        });
        {
            ui.horizontal(|ui| {
                for (mode, title) in [
                    (false, tr("文件名", "File names")),
                    (true, tr("文件内容", "Contents")),
                ] {
                    if ui
                        .pixel_selectable_label(mode == self.content, title)
                        .clicked()
                        && mode != self.content
                    {
                        self.content = mode;
                        self.focus = true;
                        self.refresh(ui.ctx());
                    }
                }
                let response = ui.add(
                    crate::widgets::TextEdit::singleline(&mut self.query)
                        .hint_text(if self.content {
                            tr("输入正文，按回车搜索", "Search file contents with Enter")
                        } else {
                            tr("按名称或路径筛选", "Filter by name or path")
                        })
                        .desired_width((ui.available_width() - 125.0).max(105.0))
                        .char_limit(512)
                        .submit_on_enter(ui.ctx()),
                );
                if self.focus {
                    response.request_focus();
                    self.focus = false;
                }
                if response.changed() {
                    if !self.content {
                        self.filter();
                        if self.chosen.is_some_and(|n| !self.visible.contains(&n)) {
                            self.chosen = None;
                            self.preview = None;
                            self.read = None;
                        }
                    } else if self.searched != self.query.trim() {
                        self.rows.clear();
                        self.visible.clear();
                        self.preview = None;
                        self.chosen = None;
                        self.scan = None;
                        self.read = None;
                        self.message.clear();
                        self.limited = false;
                    }
                }
                let enter = response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                if self.content {
                    if ui.pixel_button(tr("查找", "Search")).clicked() || enter {
                        self.refresh(ui.ctx());
                        self.focus = true;
                    }
                } else if enter && let Some(index) = self.visible.first().copied() {
                    self.select(index, ui.ctx());
                }
            });
            ui.horizontal_wrapped(|ui| {
                if self.scan.is_some() {
                    ui.spinner();
                }
                ui.weak(format!(
                    "{} · {}{}",
                    tr("结果", "Results"),
                    self.visible.len(),
                    if self.limited { "+" } else { "" }
                ));
                if !self.message.is_empty() {
                    ui.colored_label(ui.visuals().warn_fg_color, &self.message);
                } else if self.content {
                    ui.weak(tr(
                        "按字面搜索 · 2 MiB 以内 · 每文件 100 行，最多 500 行",
                        "Literal search · 2 MiB per file · 100 hits per file, 500 total",
                    ));
                } else {
                    ui.weak(tr(
                        "遵守忽略规则，跳过隐藏文件、target 和 node_modules",
                        "Respects ignores, skips hidden files, target and node_modules",
                    ));
                }
            });
        }
        ui.separator();
        ui.allocate_ui_with_layout(vec2(w, h), Layout::left_to_right(Align::Min), |ui| {
            ui.set_height(h);
            {
                let lw = split::preview_width(ui, "files-split", w, (w * 0.32).min(310.0));
                let mut select = None;
                ui.allocate_ui_with_layout(vec2(lw, h), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(lw);
                    let height = if self.content { 51.0 } else { 28.0 };
                    ScrollArea::vertical()
                        .id_salt(("file-hits", self.content, &self.query))
                        .auto_shrink([false, false])
                        .max_height(h)
                        .show_rows(ui, height, self.visible.len(), |ui, range| {
                            for i in range {
                                let idx = self.visible[i];
                                let row = &self.rows[idx];
                                let (rect, response) =
                                    ui.allocate_exact_size(vec2(lw - 12.0, height), Sense::click());
                                let painter =
                                    ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
                                if self.chosen == Some(idx) || response.hovered() {
                                    painter.rect_filled(
                                        rect,
                                        0,
                                        accent(ui).gamma_multiply(if self.chosen == Some(idx) {
                                            0.20
                                        } else {
                                            0.10
                                        }),
                                    );
                                }
                                let name = if let Some(n) = row.line {
                                    format!("{} · {n}", file_name(&row.name))
                                } else {
                                    row.name.clone()
                                };
                                let label = short(&name, 90);
                                let art = match crate::media::ext(&row.name).as_str() {
                                    "png" | "jpg" | "jpeg" | "webp" | "bmp" | "gif" | "svg"
                                    | "ico" | "mp4" | "mkv" | "mov" | "webm" => Art::Monitor,
                                    "rs" | "py" | "js" | "ts" | "tsx" | "jsx" | "go" | "java"
                                    | "c" | "cpp" | "h" | "hpp" | "cs" | "ps1" | "sh" | "sql"
                                    | "html" | "css" => Art::Terminal,
                                    "zip" | "jar" | "apk" | "vsix" | "tar" | "gz" | "tgz" => {
                                        Art::Folder
                                    }
                                    "md" | "markdown" | "docx" | "odt" | "pptx" | "odp"
                                    | "epub" | "pdf" => Art::Write,
                                    _ => Art::Files,
                                };
                                pixel::paint(ui, art, rect.left_top() + vec2(13., 13.), 18., 0.);
                                painter.text(
                                    rect.min + vec2(28.0, 3.0),
                                    Align2::LEFT_TOP,
                                    label,
                                    FontId::proportional(14.5),
                                    ink(ui),
                                );
                                if row.line.is_some() {
                                    painter.text(
                                        rect.min + vec2(6.0, 25.0),
                                        Align2::LEFT_TOP,
                                        &row.excerpt,
                                        FontId::monospace(12.0),
                                        muted(ui),
                                    );
                                }
                                if response.on_hover_text(&row.name).clicked() {
                                    select = Some(idx);
                                }
                            }
                        });
                });
                if let Some(index) = select {
                    self.select(index, ui.ctx());
                }
                split::preview_edge(ui, "files-split", lw, w, h);
            }
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), h),
                Layout::top_down(Align::Min),
                |ui| {
                    if self.read.is_some() && self.preview.is_none() {
                        ui.centered_and_justified(|ui| {
                            ui.spinner();
                        });
                        return;
                    }
                    if let Some(view) = &mut self.preview {
                        ui.horizontal(|ui| {
                            if self.read.is_some() {
                                ui.spinner();
                            }
                            ui.label(
                                RichText::new(&view.info.kind)
                                    .size(12.)
                                    .color(accent(ui))
                                    .strong(),
                            );
                            ui.weak(formats::format_size(view.info.size));
                            ui.add(Label::new(file_name(&view.name)).truncate())
                                .on_hover_text(&view.name);
                        });
                        next_page = view.body(ui, None);
                    } else {
                        ui.centered_and_justified(|ui| {
                            ui.weak(tr(
                                "选择文件预览 · 代码高亮、表格、PDF、Office、SVG、JSON、音频和归档",
                                "Select a file · Code, tables, PDF, Office, SVG, JSON, audio & archives",
                            ));
                        });
                    }
                },
            );
        });
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            let Some(hit) = self.chosen.and_then(|idx| self.rows.get(idx)) else {
                ui.weak(tr(
                    "只在本机预览。追加到输入框后可继续编辑。",
                    "Local preview only. You can edit the draft before sending.",
                ));
                return;
            };
            let full = Path::new(&self.cwd).join(&hit.name);
            if ui.pixel_button(tr("复制路径", "Copy path")).clicked() {
                ui.ctx().copy_text(full.display().to_string());
            }
            if ui.pixel_button(tr("在文件夹中定位", "Reveal")).clicked() {
                let _ = std::process::Command::new("explorer.exe")
                    .arg("/select,")
                    .arg(&full)
                    .spawn();
            }
            if ui.pixel_button(tr("添加附件", "Attach file")).clicked() {
                insert = Some(Insert::Attachment(full));
            }
            if let Some(preview) = &self.preview
                && preview.is_source()
            {
                if ui
                    .pixel_button(tr("复制选中行", "Copy selection"))
                    .clicked()
                {
                    ui.ctx().copy_text(preview.selected());
                }
                if primary(ui, tr("追加选中行到输入框", "Append selection")).clicked() {
                    insert = Some(Insert::Text(preview.excerpt()));
                }
            }
        });
        if let (Some(page), Some(index)) = (next_page, self.chosen) {
            self.select_page(index, ui.ctx(), page);
        }
        insert
    }
}

fn append(text: &mut String, addition: &str) {
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(addition);
}

impl App {
    pub(super) fn open_files(&mut self, content: bool, query: &str) {
        if self.chat.active.cwd.is_empty() {
            self.notice = tr("请先打开项目目录。", "Open a project first.").into();
            return;
        }
        self.page = Page::Chat;
        self.files = Browser {
            open: true,
            content,
            query: query.to_owned(),
            cwd: self.chat.active.cwd.clone(),
            focus: true,
            ..Default::default()
        };
        self.files.refresh(&self.ctx);
    }
    pub(super) fn files_dialog(&mut self, ctx: &Context) {
        if !self.files.open || !self.chat.approvals.is_empty() {
            return;
        }
        if self.files.cwd != self.chat.active.cwd {
            self.files = Browser::default();
            return;
        }
        let mut insert = None;
        let window = crate::app::overlay(ctx, Id::new("project-files")).show(ctx, |ui| {
            insert = self.files.show(ui);
        });
        if let Some(item) = insert {
            match item {
                Insert::Attachment(path) => self.add_files(vec![path]),
                Insert::Text(text) => append(&mut self.chat.draft, &text),
            }
            self.files.open = false;
        }
        if !self.files.open || window.should_close() {
            self.files = Browser::default();
            self.focus_draft = true;
        }
    }

    pub(super) fn dropped_files(&mut self, ctx: &Context) {
        let files = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|file| file.path.clone())
                .take(32)
                .collect()
        });
        self.add_files(files);
    }
    pub(super) fn add_files(&mut self, files: Vec<std::path::PathBuf>) {
        for path in files.into_iter().take(32) {
            if !path.is_absolute() {
                continue;
            }
            let Some(name) = path.to_str() else { continue };
            if self.chat.images.iter().any(|img| Path::new(img) == path) {
                continue;
            }
            if self.chat.images.len() >= crate::media::MAX_ATTACHMENTS {
                self.notice = tr(
                    "每条消息最多添加 16 个附件。",
                    "Up to 16 attachments per message.",
                )
                .into();
                break;
            }
            self.chat.images.push(name.to_owned());
            self.focus_draft = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wrapped_rows_keep_long_unicode_lines_intact() {
        let lines = vec!["文本🌅\t".repeat(1500), String::new(), "end".into()];
        let mut rows = Rows::default();
        for wrap in [false, true, false] {
            rows.wrap = wrap;
            rows.prepare(&lines, 345., 9., 48.);
            assert!(rows.spans.len() > 4);
            for (n, line) in lines.iter().enumerate() {
                let decoded = rows
                    .spans
                    .iter()
                    .filter(|s| s.0 == n)
                    .map(|&(_, a, b)| &line[a..b])
                    .collect::<String>();
                assert_eq!(&decoded, line);
            }
        }
    }

    #[test]
    fn preview_stays_inside_small_and_large_windows_and_uses_fixed_width_code() {
        let ctx = Context::default();
        fonts(&ctx);
        let mut browser = Browser::default();
        browser
            .rows
            .push(FileHit::new("project.rs", None, "").unwrap());
        browser.visible.push(0);
        browser.chosen = Some(0);
        for size in [vec2(790., 550.), vec2(1280., 840.)] {
            for preview in [false, true] {
                if preview {
                    let lines = vec!["// 中文 and Latin".into(); 500];
                    let line_states = highlight::line_states(highlight::Lang::Rust, &lines);
                    browser.preview = Some(Preview {
                        markdown: None,
                        info: formats::Info {
                            lang: highlight::Lang::Rust,
                            ..Default::default()
                        },
                        show_rich: false,
                        rows: Rows::default(),
                        name: "project.rs".into(),
                        lines,
                        line_states,
                        galleys: highlight::GalleyCache::default(),
                        find: SourceFind::default(),
                        limited: false,
                        anchor: 1,
                        cursor: 2,
                        scroll: false,
                    });
                } else {
                    browser.preview = None;
                }
                let screen = Rect::from_min_size(Pos2::ZERO, size);
                let mut panel = Rect::NOTHING;
                for _ in 0..4 {
                    let _ = ctx.run(
                        RawInput {
                            screen_rect: Some(screen),
                            ..Default::default()
                        },
                        |ctx| {
                            panel = Modal::new(Id::new("file-size-test"))
                                .show(ctx, |ui| {
                                    let width = |s: &str| {
                                        ui.painter()
                                            .layout_no_wrap(
                                                s.to_string(),
                                                FontId::monospace(16.),
                                                Color32::WHITE,
                                            )
                                            .size()
                                            .x
                                    };
                                    assert!((width("iii") - width("WWW")).abs() < 0.2);
                                    browser.show(ui)
                                })
                                .response
                                .rect;
                        },
                    );
                }
                assert!(
                    screen.contains_rect(panel) && panel.height() > 300.0,
                    "{panel:?} in {screen:?}"
                );
            }
        }
    }

    #[tokio::test]
    async fn bundled_search_filters_and_previews_selected_lines() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        for skip in ["target", "node_modules", ".hidden"] {
            std::fs::create_dir(root.join(skip))?;
            std::fs::write(root.join(skip).join("ignored.txt"), "needle 下一行")?;
        }
        let path = root.join("hello 中文.rs");
        std::fs::write(&path, "first\r\nneedle 下一行\r\n~~~code\r\nlast")?;
        let files = scan(root, None).await?;
        assert_eq!(files.rows.len(), 1);
        let rows = scan(root, Some("NEEDLE 下一行")).await?.rows;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].line, Some(2));
        let mut view = Preview::read(root, &rows[0])?;
        assert_eq!(view.selected(), "needle 下一行");
        view.cursor = 2;
        assert!(
            view.snippet()
                .contains("#L2-L3\n~~~~~~\nneedle 下一行\n~~~code")
        );
        std::fs::write(path, b"binary\0no")?;
        assert!(Preview::read(root, &rows[0]).is_err());
        assert!(FileHit::new("..\\outside", None, "").is_none());
        assert!(FileHit::new("C:\\outside", None, "").is_none());
        Ok(())
    }

    #[test]
    fn results_are_bounded_and_never_use_incomplete_paths() {
        let rows = parse_rows(b"a\0b\0partial", false, 100);
        assert!(rows.limited && rows.rows.len() == 2);
        assert_eq!(parse_rows(b"a\0b\0", false, 1).rows.len(), 1);
        let mut text = String::from("first");
        append(&mut text, "second");
        assert_eq!(text, "first\nsecond");
    }
}
