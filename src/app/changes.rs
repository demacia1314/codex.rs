//! File-scoped Git review. All paths originate in NUL-delimited porcelain output.
use super::*;
use sha2::{Digest, Sha256};
use std::{path::Path, process::Stdio};
use tokio::{io::AsyncReadExt, process::Command};

const MAX_STATUS: usize = 2 * 1024 * 1024;
const MAX_DIFF: usize = 384 * 1024;
const MAX_LINES: usize = 10_000;
const MAX_FILES: usize = 8_000;
type Review<T> = Result<T, &'static str>;

fn changed() -> &'static str {
    tr(
        "文件或仓库已变化，请刷新后重试。",
        "File or repository changed. Refresh and try again.",
    )
}

struct Output {
    bytes: Vec<u8>,
    limited: bool,
}

async fn git(cwd: &str, args: &[&str], max: usize) -> Review<Output> {
    if !Path::new(cwd).is_absolute() {
        return Err(changed());
    }
    let mut cmd = Command::new("git.exe");
    cmd.current_dir(cwd)
        .creation_flags(0x08000000)
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .args([
            "--literal-pathspecs",
            "--no-pager",
            "--no-optional-locks",
            "-c",
            "core.quotePath=false",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0");
    for var in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_COMMON_DIR",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_PREFIX",
        "GIT_NAMESPACE",
        "GIT_EXTERNAL_DIFF",
        "GIT_DIFF_OPTS",
        "GIT_CONFIG_PARAMETERS",
        "GIT_CONFIG_COUNT",
        "GIT_GLOB_PATHSPECS",
        "GIT_NOGLOB_PATHSPECS",
        "GIT_ICASE_PATHSPECS",
    ] {
        cmd.env_remove(var);
    }
    #[cfg(test)]
    cmd.env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "NUL");
    let failure = tr(
        "Git 执行失败，请检查仓库和索引锁。",
        "Git failed. Check the repository and index lock.",
    );
    let mut child = cmd.spawn().map_err(|_| {
        tr(
            "无法启动 Git，请检查安装和工作区。",
            "Could not start Git. Check the installation and workspace.",
        )
    })?;
    let mut output = child.stdout.take().ok_or(failure)?.take((max + 1) as u64);
    let mut bytes = Vec::new();
    output.read_to_end(&mut bytes).await.map_err(|_| failure)?;
    let limited = bytes.len() > max;
    if limited {
        bytes.truncate(max);
        let _ = child.start_kill();
    }
    let status = child.wait().await.map_err(|_| failure)?;
    let no_index = args.starts_with(&["diff", "--no-index"]) && status.code() == Some(1);
    if !limited && !status.success() && !no_index {
        return Err(failure);
    }
    Ok(Output { bytes, limited })
}

#[derive(Clone, PartialEq, Eq)]
struct Scope {
    root: String,
    prefix: String,
    git_dir: String,
}

async fn scope(cwd: &str) -> Review<Scope> {
    let data = git(
        cwd,
        &[
            "rev-parse",
            "--show-toplevel",
            "--show-prefix",
            "--absolute-git-dir",
        ],
        128 * 1024,
    )
    .await
    .map_err(|_| {
        tr(
            "无法打开 Git 仓库。请检查 Git 和工作目录。",
            "Cannot open Git repository. Check Git and the workspace.",
        )
    })?;
    let text = std::str::from_utf8(&data.bytes).map_err(|_| changed())?;
    let mut parts = text.lines();
    let root = parts.next().ok_or_else(changed)?.to_owned();
    let prefix = parts.next().ok_or_else(changed)?.to_owned();
    let git_dir = parts.next().ok_or_else(changed)?.to_owned();
    if data.limited
        || parts.next().is_some()
        || !Path::new(&root).is_absolute()
        || !Path::new(&git_dir).is_absolute()
        || !(prefix.is_empty() || prefix.ends_with('/') && relative(prefix.trim_end_matches('/')))
    {
        return Err(changed());
    }
    let project = Path::new(&root).join(&prefix);
    let requested = std::path::PathBuf::from(cwd);
    tokio::task::spawn_blocking(move || {
        let here = requested.canonicalize().map_err(|_| changed())?;
        if here != project.canonicalize().map_err(|_| changed())? {
            return Err(changed());
        }
        Ok(())
    })
    .await
    .map_err(|_| changed())??;
    Ok(Scope {
        root,
        prefix,
        git_dir,
    })
}

fn relative(s: &str) -> bool {
    !s.contains(['\\', ':'])
        && !s.chars().any(char::is_control)
        && s.split('/')
            .all(|p| !p.is_empty() && !p.ends_with([' ', '.']) && !p.eq_ignore_ascii_case(".git"))
}

#[derive(Clone, PartialEq, Eq, Debug)]
struct Entry {
    path: String,
    old: Option<String>,
    x: u8,
    y: u8,
}

impl Entry {
    fn conflict(&self) -> bool {
        self.x == b'U' || self.y == b'U' || matches!((self.x, self.y), (b'A', b'A') | (b'D', b'D'))
    }
    fn staged(&self) -> bool {
        !self.conflict() && !matches!(self.x, b' ' | b'?')
    }
    fn working(&self) -> bool {
        self.conflict() || self.y != b' '
    }
    fn paths(&self, staged: bool) -> Vec<&str> {
        let mut paths = vec![self.path.as_str()];
        // In RM the rename belongs to the index. The working change only concerns the new path.
        if (if staged { self.x } else { self.y }) == b'R'
            && let Some(old) = &self.old
        {
            paths.push(old);
        }
        paths
    }
    fn title(&self) -> String {
        match &self.old {
            Some(old) => format!("{old} → {}", self.path),
            None => self.path.clone(),
        }
    }
}

fn parse_status(data: &Output, prefix: &str) -> (Vec<Entry>, bool) {
    let mut files = Vec::new();
    let mut limited = data.limited;
    let mut pieces = data.bytes.split_inclusive(|b| *b == 0);
    let scoped = |bytes: &[u8]| {
        let name = std::str::from_utf8(bytes.strip_suffix(&[0])?)
            .ok()?
            .strip_prefix(prefix)?;
        relative(name).then(|| name.to_owned())
    };
    while let Some(record) = pieces.next() {
        if files.len() == MAX_FILES || record.len() < 5 || record[2] != b' ' {
            limited = true;
            break;
        }
        let (x, y) = (record[0], record[1]);
        let old = if [x, y].iter().any(|v| matches!(*v, b'R' | b'C')) {
            // With -z rename records are target NUL source NUL.
            let Some(path) = pieces.next().and_then(scoped) else {
                limited = true;
                continue;
            };
            Some(path)
        } else {
            None
        };
        let Some(path) = scoped(&record[3..]) else {
            limited = true;
            continue;
        };
        files.push(Entry { path, old, x, y });
    }
    (files, limited)
}

struct Report {
    scope: Scope,
    files: Vec<Entry>,
    limited: bool,
}

async fn list(cwd: &str) -> Review<Report> {
    let scope = scope(cwd).await?;
    let data = git(
        cwd,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            "--renames",
            "--ignore-submodules=all",
            "--",
            ".",
        ],
        MAX_STATUS,
    )
    .await?;
    let (files, limited) = parse_status(&data, &scope.prefix);
    Ok(Report {
        scope,
        files,
        limited,
    })
}

// Reject junctions/symlinks and paths that became directories. A directory
// pathspec would otherwise silently stage all of its descendants.
fn guard(cwd: &str, file: &Entry, staged: bool) -> Review<()> {
    use std::os::windows::fs::MetadataExt;
    for name in file.paths(staged) {
        if !relative(name) {
            return Err(changed());
        }
        let mut path = Path::new(cwd).to_path_buf();
        let mut parts = name.split('/').peekable();
        while let Some(part) = parts.next() {
            path.push(part);
            match path.symlink_metadata() {
                Ok(meta)
                    if meta.file_attributes() & 0x400 != 0
                        || (parts.peek().is_none() && !meta.is_file()) =>
                {
                    return Err(tr(
                        "无法操作链接或目录。",
                        "Links and directories are not supported.",
                    ));
                }
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
                Err(_) => return Err(changed()),
            }
        }
    }
    Ok(())
}

#[derive(Clone)]
struct Selection {
    scope: Scope,
    file: Entry,
    staged: bool,
}

async fn difference(cwd: &str, selection: &Selection) -> Review<Output> {
    if scope(cwd).await? != selection.scope {
        return Err(changed());
    }
    let here = cwd.to_owned();
    let entry = selection.file.clone();
    let staged = selection.staged;
    tokio::task::spawn_blocking(move || guard(&here, &entry, staged))
        .await
        .map_err(|_| changed())??;
    let mut args = if selection.file.x == b'?' {
        vec![
            "diff",
            "--no-index",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--",
            "/dev/null",
        ]
    } else {
        let mut options = vec![
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--patch",
            "--relative",
            "--find-renames",
            "--ignore-submodules=all",
        ];
        if selection.staged {
            options.push("--cached");
        }
        options.push("--");
        options
    };
    args.extend(selection.file.paths(staged));
    git(cwd, &args, MAX_DIFF).await
}

struct Patch {
    digest: [u8; 32],
    lines: Vec<String>,
    added: usize,
    removed: usize,
    limited: bool,
    binary: bool,
}

impl Patch {
    fn from(output: Output) -> Self {
        let digest = Sha256::digest(&output.bytes).into();
        let text = String::from_utf8_lossy(&output.bytes);
        let binary = std::str::from_utf8(&output.bytes).is_err()
            || text
                .lines()
                .any(|line| line.starts_with("Binary files ") || line == "GIT binary patch");
        let mut limited = output.limited;
        let mut lines = Vec::new();
        let (mut added, mut removed) = (0, 0);
        let mut hunk = false;
        for row in text.lines() {
            if lines.len() >= MAX_LINES {
                limited = true;
                break;
            }
            if row.starts_with("diff --") {
                hunk = false;
            }
            if row.starts_with("@@") {
                hunk = true;
            }
            if hunk {
                added += usize::from(row.starts_with('+'));
                removed += usize::from(row.starts_with('-'));
            }
            let line = short(row, 2000);
            limited |= line != row;
            lines.push(line);
        }
        Self {
            digest,
            lines,
            added,
            removed,
            limited,
            binary,
        }
    }
}

async fn update_index(cwd: &str, selected: &Selection, digest: [u8; 32]) -> Review<()> {
    let current = list(cwd).await?;
    let entry = &selected.file;
    if current.scope != selected.scope
        || !current.files.contains(entry)
        || entry.conflict()
        || (selected.staged && !entry.staged())
        || (!selected.staged && !entry.working())
    {
        return Err(changed());
    }
    let actual = difference(cwd, selected).await?;
    let current_patch = Patch::from(actual);
    if current_patch.binary || current_patch.limited || current_patch.digest != digest {
        return Err(changed());
    }
    // A path-only reset also works before the first commit. Never touch the working tree.
    let mut args = if selected.staged {
        vec!["reset", "--quiet", "--no-refresh", "--"]
    } else {
        vec!["add", "--"]
    };
    args.extend(entry.paths(selected.staged));
    git(cwd, &args, 32 * 1024).await?;
    Ok(())
}

enum Request {
    List,
    Preview(Selection),
    Change(Selection, [u8; 32]),
}

enum Reply {
    List(Report),
    Preview(Patch),
    Changed,
}

struct Worker {
    writing: bool,
    task: tokio::task::JoinHandle<()>,
    rx: mpsc::Receiver<Review<Reply>>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        if !self.writing {
            self.task.abort();
        }
    }
}

#[derive(Default)]
pub(super) struct Changes {
    cwd: String,
    opened: bool,
    dirty: bool,
    report: Option<Report>,
    selected: usize,
    staged: bool,
    patch: Option<Patch>,
    worker: Option<Worker>,
    error: Option<&'static str>,
    closing: bool,
}

impl Changes {
    pub fn visible(&self) -> bool {
        self.opened
    }
    pub fn pending(&self) -> bool {
        self.worker.is_some()
    }
    pub(super) fn writing(&self) -> bool {
        self.worker.as_ref().is_some_and(|job| job.writing)
    }

    pub fn open(&mut self, ctx: &Context, cwd: &str) {
        if self.opened {
            return;
        }
        *self = Self {
            cwd: cwd.into(),
            opened: true,
            ..Default::default()
        };
        self.start(ctx, Request::List);
    }

    fn start(&mut self, ctx: &Context, req: Request) {
        if self.writing() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let cwd = self.cwd.clone();
        let ctx = ctx.clone();
        let writing = matches!(req, Request::Change(..));
        self.error = None;
        if !writing {
            self.patch = None;
        }
        let task = tokio::spawn(async move {
            let run = async {
                match req {
                    Request::List => list(&cwd).await.map(Reply::List),
                    Request::Preview(selected) => difference(&cwd, &selected)
                        .await
                        .map(|data| Reply::Preview(Patch::from(data))),
                    Request::Change(selected, digest) => update_index(&cwd, &selected, digest)
                        .await
                        .map(|()| Reply::Changed),
                }
            };
            let result = tokio::time::timeout(Duration::from_secs(18), run)
                .await
                .unwrap_or_else(|_| {
                    Err(tr(
                        "Git 超时，请刷新后检查索引。",
                        "Git timed out. Refresh to check the index.",
                    ))
                });
            let _ = tx.send(result);
            ctx.request_repaint();
        });
        self.worker = Some(Worker { writing, task, rx });
    }

    fn selection(&self) -> Option<Selection> {
        let report = self.report.as_ref()?;
        Some(Selection {
            scope: report.scope.clone(),
            file: report.files.get(self.selected)?.clone(),
            staged: self.staged,
        })
    }

    fn select(&mut self, ctx: &Context, index: usize, staged: bool) {
        self.selected = index;
        self.staged = staged;
        if let Some(selected) = self.selection() {
            self.start(ctx, Request::Preview(selected));
        }
    }

    fn poll(&mut self, ctx: &Context) {
        let Some(worker) = &self.worker else { return };
        let response = match worker.rx.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(_) => Err(tr("读取中断，请重试。", "Request interrupted. Retry.")),
        };
        self.worker = None;
        match response {
            Err(message) => {
                self.patch = None;
                self.error = Some(message);
            }
            Ok(Reply::List(report)) => {
                let previous = self.selection();
                let index = previous
                    .as_ref()
                    .and_then(|old| {
                        report
                            .files
                            .iter()
                            .position(|row| row.path == old.file.path)
                    })
                    .unwrap_or_else(|| self.selected.min(report.files.len().saturating_sub(1)));
                let staged = report.files.get(index).is_some_and(|row| {
                    !row.working()
                        || (row.staged()
                            && previous
                                .as_ref()
                                .is_some_and(|old| old.staged && row.path == old.file.path))
                });
                self.report = Some(report);
                self.select(ctx, index, staged);
            }
            Ok(Reply::Preview(patch)) => self.patch = Some(patch),
            Ok(Reply::Changed) => {
                self.dirty = true;
                if !self.closing {
                    self.start(ctx, Request::List);
                }
            }
        }
    }

    pub fn show(&mut self, ctx: &Context, cwd: &str) -> bool {
        if !self.visible() {
            return false;
        }
        self.closing |= cwd != self.cwd;
        self.poll(ctx);
        if !self.closing {
            let modal =
                crate::app::overlay(ctx, Id::new("git-file-review")).show(ctx, |ui| self.panel(ui));
            self.closing |= modal.should_close();
        }
        if self.closing && !self.writing() {
            let dirty = self.dirty;
            *self = Self::default();
            return dirty;
        }
        false
    }

    fn panel(&mut self, ui: &mut Ui) {
        let rect = ui.ctx().content_rect();
        let width = (rect.width() - 80.0).clamp(340.0, 1160.0);
        let height = (rect.height() - 248.0).clamp(165.0, 640.0);
        ui.set_width(width);
        ui.horizontal(|ui| {
            ui.label(icon(Icon::GitCompare, 21.0).color(accent(ui)));
            ui.heading(tr("文件变更", "File changes"));
            ui.weak(short(
                file_name(&self.cwd),
                if width < 660.0 { 10 } else { 24 },
            ))
            .on_hover_text(&self.cwd);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if tool(ui, Icon::X, tr("关闭", "Close")).clicked() {
                    self.closing = true;
                }
                if self.pending() {
                    ui.spinner();
                } else if tool(ui, Icon::RefreshCw, tr("刷新", "Refresh")).clicked() {
                    self.start(ui.ctx(), Request::List);
                }
            });
        });
        ui.separator();
        if let Some(message) = self.error {
            ui.colored_label(ui.visuals().warn_fg_color, message);
        }
        let Some(report) = &self.report else {
            if self.pending() {
                ui.weak(tr("正在读取 Git 状态…", "Reading Git status…"));
            }
            return;
        };
        if report.limited {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                tr(
                    "仅显示部分可用文件。",
                    "Only a subset of supported files is shown.",
                ),
            );
        }
        let Some(file) = report.files.get(self.selected) else {
            if !self.pending() && self.error.is_none() && !report.limited {
                ui.add_space(12.0);
                ui.label(tr(
                    "工作目录干净，没有待处理的文件。",
                    "No pending changes in this workspace.",
                ));
                ui.add_space(12.0);
            }
            return;
        };
        let mut next = None;
        let mut change = None;
        let action_enabled = self
            .patch
            .as_ref()
            .is_some_and(|view| !view.limited && !view.binary)
            && !self.pending();
        ui.horizontal_wrapped(|ui| {
            ui.weak(format!("{} / {}", self.selected + 1, report.files.len()));
            if file.conflict() {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    tr("合并冲突 · 只读", "Merge conflict · Read only"),
                );
            } else {
                for (staged, title, available) in [
                    (false, tr("工作区", "Working tree"), file.working()),
                    (true, tr("已暂存", "Staged"), file.staged()),
                ] {
                    if available
                        && ui
                            .add_enabled_ui(!self.pending(), |ui| {
                                ui.pixel_selectable_label(self.staged == staged, title)
                            })
                            .inner
                            .clicked()
                        && self.staged != staged
                    {
                        next = Some((self.selected, staged));
                    }
                }
            }
            if let Some(patch) = &self.patch {
                ui.colored_label(green(ui), format!("+{}", patch.added));
                ui.colored_label(ui.visuals().error_fg_color, format!("−{}", patch.removed));
            }
        });
        ui.allocate_ui_with_layout(
            vec2(width, height),
            Layout::left_to_right(Align::Min),
            |ui| {
                ui.set_height(height);
                let left = split::preview_width(
                    ui,
                    "changes-split",
                    width,
                    (width * 0.31).clamp(146.0, 315.0),
                );
                ui.allocate_ui_with_layout(
                    vec2(left, height),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_width(left);
                        if let Some(index) = file_list(ui, report, self.selected, left, height)
                            && index != self.selected
                            && !self.writing()
                        {
                            next = Some((index, !report.files[index].working()));
                        }
                    },
                );
                split::preview_edge(ui, "changes-split", left, width, height);
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), height),
                    Layout::top_down(Align::Min),
                    |ui| {
                        let title = file.title();
                        ui.add(Label::new(RichText::new(&title).strong()).truncate())
                            .on_hover_text(title);
                        if let Some(patch) = &self.patch {
                            diff_view(
                                ui,
                                patch,
                                (height - 38.0).max(80.0),
                                self.selected,
                                self.staged,
                            );
                        } else if self.pending() {
                            ui.weak(tr("正在读取差异…", "Loading diff…"));
                        }
                    },
                );
            },
        );
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            if !file.conflict() {
                let caption = if self.staged {
                    tr("取消暂存", "Unstage file")
                } else {
                    tr("暂存文件", "Stage file")
                };
                if ui
                    .add_enabled_ui(action_enabled, |ui| primary(ui, caption))
                    .inner
                    .clicked()
                    && let (Some(selected), Some(patch)) = (self.selection(), &self.patch)
                {
                    change = Some(Request::Change(selected, patch.digest));
                }
            }
            if self.patch.as_ref().is_some_and(|p| p.binary) {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    tr(
                        "二进制或非 UTF-8 差异 · 只读",
                        "Binary or non-UTF-8 diff · Read only",
                    ),
                );
            } else if self.patch.as_ref().is_some_and(|p| p.limited) {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    tr("差异已截断 · 只读", "Truncated diff · Read only"),
                );
            } else {
                ui.weak(tr(
                    "仅更改所选文件的暂存状态。",
                    "Only the selected file’s index entry changes.",
                ));
            }
        });
        if let Some(req) = change {
            self.start(ui.ctx(), req);
        } else if let Some((idx, staged)) = next {
            self.select(ui.ctx(), idx, staged);
        }
    }
}

fn green(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(111, 211, 158)
    } else {
        Color32::from_rgb(16, 117, 70)
    }
}

fn file_list(
    ui: &mut Ui,
    report: &Report,
    selected: usize,
    width: f32,
    height: f32,
) -> Option<usize> {
    let mut next = None;
    let row_h =
        (ui.text_style_height(&TextStyle::Body) + ui.text_style_height(&TextStyle::Small) + 10.0)
            .max(44.0);
    ScrollArea::vertical()
        .id_salt(("review-files", &report.scope.prefix))
        .auto_shrink([false, false])
        .max_height(height)
        .show_rows(ui, row_h, report.files.len(), |ui, range| {
            for i in range {
                let file = &report.files[i];
                let (rect, response) =
                    ui.allocate_exact_size(vec2(width - 12.0, row_h), Sense::click());
                let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
                let active = i == selected;
                if active || response.hovered() {
                    let shade = accent(ui).gamma_multiply(if active { 0.17 } else { 0.07 });
                    crate::widgets::panel(&painter, rect, shade, Stroke::NONE);
                    if active {
                        painter.rect_filled(
                            Rect::from_min_size(rect.min, vec2(3.0, row_h)),
                            0,
                            accent(ui),
                        );
                    }
                }
                let code = if file.conflict() {
                    b'U'
                } else if file.working() {
                    file.y
                } else {
                    file.x
                };
                let tint = match code {
                    b'A' | b'?' => green(ui),
                    b'D' | b'U' => ui.visuals().error_fg_color,
                    _ => accent(ui),
                };
                painter.text(
                    rect.min + vec2(9.0, 5.0),
                    Align2::LEFT_TOP,
                    code as char,
                    TextStyle::Monospace.resolve(ui.style()),
                    tint,
                );
                painter.text(
                    rect.min + vec2(30.0, 5.0),
                    Align2::LEFT_TOP,
                    short(file_name(&file.path), 65),
                    TextStyle::Body.resolve(ui.style()),
                    ink(ui),
                );
                let state = match (file.staged(), file.working()) {
                    _ if file.conflict() => tr("冲突", "Conflict"),
                    (true, true) => tr("部分暂存", "Partly staged"),
                    (true, _) => tr("已暂存", "Staged"),
                    _ if file.x == b'?' => tr("未跟踪", "Untracked"),
                    _ => tr("工作区", "Working tree"),
                };
                let detail = match file.path.rsplit_once('/') {
                    Some((folder, _)) => format!("{state}  ·  {}", short(folder, 60)),
                    None => state.to_string(),
                };
                painter.text(
                    rect.min + vec2(30.0, row_h - 5.0),
                    Align2::LEFT_BOTTOM,
                    detail,
                    TextStyle::Small.resolve(ui.style()),
                    muted(ui),
                );
                if response
                    .on_hover_text(file.title())
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                {
                    next = Some(i);
                }
            }
        });
    next
}

fn diff_view(ui: &mut Ui, patch: &Patch, height: f32, selected: usize, staged: bool) {
    if patch.lines.is_empty() {
        ui.weak(tr("没有文本差异。", "No text differences."));
        return;
    }
    let font = TextStyle::Monospace.resolve(ui.style());
    let row_h = ui.text_style_height(&TextStyle::Monospace).max(16.0) + 4.0;
    let width = ui.available_width() - 12.0;
    ui.spacing_mut().item_spacing.y = 0.0;
    ScrollArea::both()
        .id_salt(("review-diff", selected, staged, patch.digest))
        .auto_shrink([false, false])
        .max_height(height)
        .show_rows(ui, row_h, patch.lines.len(), |ui, range| {
            for i in range {
                let row = &patch.lines[i];
                let tint = if row.starts_with("@@") {
                    Some(accent(ui))
                } else if row.starts_with('+') && !row.starts_with("+++ ") {
                    Some(green(ui))
                } else if row.starts_with('-') && !row.starts_with("--- ") {
                    Some(ui.visuals().error_fg_color)
                } else {
                    None
                };
                let color = tint.unwrap_or_else(|| {
                    if row.starts_with(' ') {
                        ink(ui)
                    } else {
                        muted(ui)
                    }
                });
                let galley =
                    ui.painter()
                        .layout_no_wrap(row.replace('\t', "    "), font.clone(), color);
                let (rect, _) = ui.allocate_exact_size(
                    vec2(width.max(galley.size().x + 16.0), row_h),
                    Sense::hover(),
                );
                if let Some(color) = tint {
                    ui.painter()
                        .rect_filled(rect, 0, color.gamma_multiply(0.105));
                }
                ui.painter()
                    .galley(rect.min + vec2(7.0, 2.0), galley, color);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn digest(data: Output) -> [u8; 32] {
        Patch::from(data).digest
    }

    #[test]
    fn porcelain_is_scoped_nul_delimited_and_discards_incomplete_pairs() {
        let raw = "R  work/新 名字.txt\0work/旧 名字.txt\0MM work/a [b].rs\0?? outside.txt\0?? work/../escape\0R  work/copied\0outside/source\0?? work/unfinished";
        let (rows, limited) = parse_status(
            &Output {
                bytes: raw.as_bytes().to_vec(),
                limited: false,
            },
            "work/",
        );
        assert!(limited);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].paths(true), ["新 名字.txt", "旧 名字.txt"]);
        assert!(rows[1].working() && rows[1].staged());
        assert_eq!(rows[1].path, "a [b].rs");
        for path in [
            "..",
            "a/../b",
            "bad/",
            "C:/a",
            "dir\\.git",
            ".git/index",
            "/absolute",
        ] {
            assert!(!relative(path));
        }
    }

    #[test]
    fn undisplayed_changes_cannot_be_staged() {
        for bytes in [
            b"Binary files a/file and b/file differ".as_slice(),
            b"+\xff",
        ] {
            assert!(
                Patch::from(Output {
                    bytes: bytes.to_vec(),
                    limited: false
                })
                .binary
            );
        }
    }

    #[test]
    fn hunk_counts_exclude_headers_and_truncated_lines_are_marked() {
        let bytes = format!(
            "--- a/file\n+++ b/file\n@@ -1 +1 @@\n-previous\n+{}\n",
            "x".repeat(3000)
        )
        .into_bytes();
        let patch = Patch::from(Output {
            bytes,
            limited: false,
        });
        assert_eq!((patch.added, patch.removed), (1, 1));
        assert!(patch.limited && patch.lines[4].len() < 2100);
    }

    #[tokio::test]
    async fn stage_untracked_and_unstage_unborn_as_literal_paths_only() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let cwd = root.to_str().unwrap();
        git(cwd, &["init", "--quiet"], 4096).await.unwrap();
        let name = "-中文 [a] file.txt";
        std::fs::write(root.join(name), b"first\nsecond\n").unwrap();
        std::fs::write(root.join("-中文 a file.txt"), b"other\n").unwrap();
        let report = list(cwd).await.unwrap();
        let file = report.files.into_iter().find(|f| f.path == name).unwrap();
        let selected = Selection {
            scope: report.scope,
            file,
            staged: false,
        };
        let preview = Patch::from(difference(cwd, &selected).await.unwrap());
        assert_eq!(preview.added, 2);
        assert!(list(cwd).await.unwrap().files.iter().all(|f| !f.staged()));
        update_index(cwd, &selected, preview.digest).await.unwrap();
        let report = list(cwd).await.unwrap();
        assert_eq!(report.files.iter().filter(|f| f.staged()).count(), 1);
        let file = report
            .files
            .into_iter()
            .find(|f| f.path == name && f.staged())
            .unwrap();
        let selected = Selection {
            scope: report.scope,
            file,
            staged: true,
        };
        let hash = digest(difference(cwd, &selected).await.unwrap());
        update_index(cwd, &selected, hash).await.unwrap();
        assert!(list(cwd).await.unwrap().files.iter().all(|f| !f.staged()));
        assert_eq!(std::fs::read(root.join(name)).unwrap(), b"first\nsecond\n");
    }

    #[tokio::test]
    async fn rename_inside_subfolder_and_stale_or_wrong_workspace_cannot_change_index() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let inside = root.join("nested dir");
        std::fs::create_dir(&inside).unwrap();
        let (base, cwd) = (root.to_str().unwrap(), inside.to_str().unwrap());
        git(base, &["init", "--quiet"], 4096).await.unwrap();
        std::fs::write(root.join("sibling.txt"), b"not selected").unwrap();
        std::fs::write(inside.join("old.txt"), b"same\n").unwrap();
        git(cwd, &["add", "--", "old.txt"], 4096).await.unwrap();
        git(
            cwd,
            &[
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.invalid",
                "commit",
                "--quiet",
                "--no-gpg-sign",
                "-m",
                "fixture",
            ],
            4096,
        )
        .await
        .unwrap();
        git(cwd, &["mv", "--", "old.txt", "new.txt"], 4096)
            .await
            .unwrap();
        let report = list(cwd).await.unwrap();
        assert_eq!(report.files.len(), 1);
        let file = report.files.into_iter().next().unwrap();
        assert_eq!(file.paths(true), ["new.txt", "old.txt"]);
        let selected = Selection {
            scope: report.scope,
            file,
            staged: true,
        };
        let hash = digest(difference(cwd, &selected).await.unwrap());
        assert!(update_index(base, &selected, hash).await.is_err());
        update_index(cwd, &selected, hash).await.unwrap();
        assert_eq!(std::fs::read(inside.join("new.txt")).unwrap(), b"same\n");
        assert!(!inside.join("old.txt").exists());
        let report = list(cwd).await.unwrap();
        assert!(report.files.iter().all(|f| !f.staged()));
        let file = report
            .files
            .into_iter()
            .find(|f| f.path == "new.txt")
            .unwrap();
        let selected = Selection {
            scope: report.scope,
            file,
            staged: false,
        };
        let hash = digest(difference(cwd, &selected).await.unwrap());
        std::fs::write(inside.join("new.txt"), b"changed after preview\n").unwrap();
        assert!(update_index(cwd, &selected, hash).await.is_err());
        assert!(list(base).await.unwrap().files.iter().all(|f| !f.staged()));
    }
}
