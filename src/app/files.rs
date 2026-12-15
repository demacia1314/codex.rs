use super::*;
use anyhow::{Context as _, Result, ensure};
use std::{
    io::Read,
    path::{Path, PathBuf},
    process::Stdio,
};
use tokio::io::AsyncReadExt;

mod formats;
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
    // Source line and UTF-8 offsets. Copy and snippet actions use the original lines.
    spans: Vec<(usize, usize, usize)>,
}
impl Rows {
    fn prepare(&mut self, lines: &[String], width: f32, advance: f32) {
        let columns = if self.wrap {
            (((width - 60.) / advance.max(1.)).floor() as usize).clamp(12, 240)
        } else {
            1024
        };
        if self.columns == columns {
            return;
        }
        self.columns = columns;
        self.spans.clear();
        for (line, s) in lines.iter().enumerate() {
            let mut start = 0;
            if s.len() > columns / 4 {
                let mut count = 0;
                for (i, c) in s.char_indices() {
                    let n = if c == '\t' {
                        4
                    } else if c.is_ascii() {
                        1
                    } else {
                        2
                    };
                    if count + n > columns {
                        self.spans.push((line, start, i));
                        start = i;
                        count = 0;
                    }
                    count += n;
                }
            }
            self.spans.push((line, start, s.len()));
        }
    }
}
struct Preview {
    rows: Rows,
    info: formats::Info,
    name: String,
    lines: Vec<String>,
    limited: bool,
    anchor: usize,
    cursor: usize,
    scroll: bool,
}

impl Preview {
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
        Ok(Self {
            info,
            rows: Rows::default(),
            name: hit.name.clone(),
            lines,
            limited,
            anchor: at,
            cursor: at,
            scroll: true,
        })
    }

    fn range(&self) -> (usize, usize) {
        (self.anchor.min(self.cursor), self.anchor.max(self.cursor))
    }
    fn selected(&self) -> String {
        let (a, b) = self.range();
        self.lines[a..=b].join("\n")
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
    direct: bool,
    link: Option<Task<links::Target>>,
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
        self.scan.is_some() || self.read.is_some() || self.link.is_some()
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
        self.chosen = Some(index);
        self.message.clear();
        self.preview = None;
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
                Ok(preview) => self.preview = Some(preview),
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
        let w = (ui.ctx().content_rect().width() - 72.0).min(990.0);
        let h = (ui.ctx().content_rect().height() - 252.0).clamp(190.0, 515.0);
        ui.set_width(w);
        self.update();
        let mut insert = None;
        let mut next_page = None;
        ui.horizontal(|ui| {
            let (icon, _) = ui.allocate_exact_size(Vec2::splat(25.), Sense::hover());
            pixel::paint(ui, Art::Folder, icon.center(), 24., 0.);
            ui.heading(if self.direct {
                tr("文件预览", "File preview")
            } else {
                tr("项目文件", "Project files")
            });
            ui.weak(short(file_name(&self.cwd), 30))
                .on_hover_text(&self.cwd);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if tool(ui, Icon::X, tr("关闭", "Close")).clicked() {
                    self.open = false;
                }
                if !self.direct && tool(ui, Icon::RefreshCw, tr("刷新", "Refresh")).clicked() {
                    self.refresh(ui.ctx());
                }
            });
        });
        if !self.direct {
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
            if !self.direct {
                let lw = split::preview_width(ui, "files-split", w, (w * 0.34).min(318.0));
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
                                    "png" | "jpg" | "jpeg" | "webp" | "bmp" | "gif" | "mp4"
                                    | "mkv" => Art::Monitor,
                                    "rs" | "py" | "js" | "ts" | "go" | "java" | "cpp" | "ps1" => {
                                        Art::Terminal
                                    }
                                    "zip" | "jar" | "apk" | "epub" => Art::Folder,
                                    "md" | "docx" | "odt" => Art::Write,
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
                    if self.read.is_some() || self.link.is_some() {
                        ui.spinner();
                        return;
                    }
                    if let Some(view) = &mut self.preview {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(&view.info.kind)
                                    .size(12.)
                                    .color(accent(ui))
                                    .strong(),
                            );
                            let n = view.info.size;
                            ui.weak(if n < 1024 {
                                format!("{n} B")
                            } else if n < 1024 * 1024 {
                                format!("{:.1} KiB", n as f64 / 1024.)
                            } else {
                                format!("{:.1} MiB", n as f64 / 1048576.)
                            });
                            ui.add(Label::new(file_name(&view.name)).truncate())
                                .on_hover_text(&view.name);
                        });
                        let left = ui.available_height();
                        if let Some(visual) = &mut view.info.visual {
                            next_page = visual.show(ui, left, &view.name);
                            return;
                        }
                        let (a, b) = view.range();
                        ui.horizontal(|ui| {
                            if ui
                                .pixel_selectable_label(view.rows.wrap, tr("换行", "Wrap"))
                                .clicked()
                            {
                                view.rows.wrap = !view.rows.wrap;
                                view.scroll = true;
                            }
                            ui.weak(format!("L{} – L{}", a + 1, b + 1));
                            if view.limited {
                                ui.colored_label(
                                    ui.visuals().warn_fg_color,
                                    tr("预览已截断", "Truncated preview"),
                                );
                            } else {
                                ui.add(
                                    Label::new(
                                        RichText::new(tr(
                                            "按住 Shift 点选多行",
                                            "Shift-click to select a range",
                                        ))
                                        .color(muted(ui))
                                        .size(12.),
                                    )
                                    .truncate(),
                                );
                            }
                        });
                        let room = ui.available_height().max(50.);
                        let line_height =
                            ui.text_style_height(&TextStyle::Monospace).max(17.0) + 4.0;
                        let width = (ui.available_width() - 14.).max(1.);
                        let font = TextStyle::Monospace.resolve(ui.style());
                        let advance = ui
                            .painter()
                            .layout_no_wrap("M".into(), font.clone(), ink(ui))
                            .size()
                            .x;
                        view.rows.prepare(&view.lines, width, advance);
                        let mut area = ScrollArea::both()
                            .auto_shrink([false, false])
                            .id_salt(("source-view", &view.name))
                            .max_height(room);
                        if std::mem::take(&mut view.scroll) {
                            let row = view.rows.spans.partition_point(|s| s.0 < view.cursor);
                            area = area.horizontal_scroll_offset(0.).vertical_scroll_offset(
                                (row as f32 * line_height - room / 2.0).max(0.0),
                            );
                        }
                        ui.spacing_mut().item_spacing.y = 0.0;
                        area.show_rows(ui, line_height, view.rows.spans.len(), |ui, range| {
                            for row in range {
                                let (i, start, end) = view.rows.spans[row];
                                let text = view.lines[i][start..end].replace('\t', "    ");
                                let comment = ["//", "# ", "-- "]
                                    .iter()
                                    .any(|prefix| text.trim_start().starts_with(prefix));
                                let selected = (a..=b).contains(&i);
                                let galley = ui.painter().layout_no_wrap(
                                    text,
                                    font.clone(),
                                    if selected {
                                        accent(ui)
                                    } else if comment {
                                        muted(ui)
                                    } else {
                                        ink(ui)
                                    },
                                );
                                let (rect, response) = ui.allocate_exact_size(
                                    vec2(width.max(galley.size().x + 58.0), line_height),
                                    Sense::click(),
                                );
                                if selected || response.hovered() {
                                    ui.painter().rect_filled(
                                        rect,
                                        0,
                                        accent(ui).gamma_multiply(if selected {
                                            0.12
                                        } else {
                                            0.06
                                        }),
                                    );
                                }
                                let left = rect.left_center();
                                let dim = muted(ui);
                                ui.painter().text(
                                    left + vec2(40., 0.),
                                    Align2::RIGHT_CENTER,
                                    if start == 0 {
                                        (i + 1).to_string()
                                    } else {
                                        "·".into()
                                    },
                                    FontId::monospace(12.),
                                    dim,
                                );
                                ui.painter().vline(
                                    left.x + 46.,
                                    rect.y_range(),
                                    if selected {
                                        Stroke::new(2.0_f32, accent(ui))
                                    } else {
                                        line(ui)
                                    },
                                );
                                ui.painter().galley(
                                    rect.left_top() + vec2(53.0, 1.0),
                                    galley,
                                    ink(ui),
                                );
                                if response.clicked() {
                                    if !ui.input(|v| v.modifiers.shift) {
                                        view.anchor = i;
                                    }
                                    view.cursor = i;
                                }
                            }
                        });
                    } else {
                        ui.centered_and_justified(|ui| {
                            ui.weak(tr(
                                "选择文件预览 · 文本、图片、视频、PDF、文档和压缩包",
                                "Select a file · Text, images, video, PDF, documents & archives",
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
            if ui.pixel_button(tr("复制路径", "Copy path")).clicked() {
                ui.ctx()
                    .copy_text(Path::new(&self.cwd).join(&hit.name).display().to_string());
            }
            if ui.pixel_button(tr("添加附件", "Attach file")).clicked() {
                insert = Some(Insert::Attachment(Path::new(&self.cwd).join(&hit.name)));
            }
            if let Some(preview) = &self.preview
                && preview.info.visual.is_none()
            {
                if ui
                    .pixel_button(tr("复制选中行", "Copy selection"))
                    .clicked()
                {
                    ui.ctx().copy_text(preview.selected());
                }
                if primary(ui, tr("追加选中行到输入框", "Append selection")).clicked() {
                    insert = Some(Insert::Text(if preview.info.transformed {
                        format!(
                            "{} · {}\n{}",
                            preview.name,
                            preview.info.kind,
                            preview.selected()
                        )
                    } else {
                        preview.snippet()
                    }));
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
        if let Some(result) = Task::poll(&mut self.files.link) {
            match result {
                Ok(links::Target::File(hit, preview)) => {
                    self.files.rows.push(hit);
                    self.files.chosen = Some(0);
                    self.files.preview = Some(*preview);
                }
                Ok(links::Target::Reveal(path, select)) => {
                    self.files = Browser::default();
                    let mut explorer = std::process::Command::new("explorer.exe");
                    if select {
                        explorer.arg("/select,");
                    }
                    if let Err(e) = explorer.arg(path).spawn() {
                        self.notice = e.to_string();
                    }
                    return;
                }
                Ok(links::Target::Media(path)) => {
                    self.files = Browser::default();
                    self.chat.media.expanded = Some(path);
                    return;
                }
                Err(_) => {
                    self.files = Browser::default();
                    self.notice = tr(
                        "无法预览，请检查项目路径、文件格式或行号。",
                        "Cannot preview this project path, file type or line range.",
                    )
                    .into();
                    ctx.request_repaint();
                    return;
                }
            }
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
            rows.prepare(&lines, 345., 9.);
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
            for (preview, direct) in [(false, false), (true, false), (true, true)] {
                browser.direct = direct;
                if preview {
                    browser.preview = Some(Preview {
                        info: Default::default(),
                        rows: Rows::default(),
                        name: "project.rs".into(),
                        lines: vec!["// 中文 and Latin".into(); 500],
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
