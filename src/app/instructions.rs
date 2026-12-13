//! AGENTS.md belongs to the selected workspace or this app's isolated Codex home.
//! The editor never injects a second copy of those instructions into a prompt.
use super::*;
use anyhow::{Result, ensure};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};
const MAX: u64 = 512 * 1024;
const NORMAL: &str = "AGENTS.md";
const OVERRIDE: &str = "AGENTS.override.md";

pub(super) struct Document {
    path: PathBuf,
    original: Option<String>,
    draft: String,
    global: bool,
}
pub(super) fn read(path: &Path) -> Result<Option<String>> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    ensure!(meta.file_type().is_file(), "Select a regular file");
    ensure!(meta.len() <= MAX, "File exceeds 512 KiB");
    let mut text = String::new();
    fs::File::open(path)?
        .take(MAX + 1)
        .read_to_string(&mut text)?;
    ensure!(text.len() <= MAX as usize, "File exceeds 512 KiB");
    Ok(Some(text))
}
impl Document {
    fn dirty(&self) -> bool {
        self.original.as_deref().unwrap_or_default() != self.draft
    }
    pub(super) fn store(path: &Path, original: Option<&str>, draft: &str) -> Result<()> {
        ensure!(draft.len() <= MAX as usize, "File exceeds 512 KiB");
        let dir = path.parent().unwrap();
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        temp.write_all(draft.as_bytes())?;
        temp.as_file().sync_all()?;
        ensure!(
            read(path)?.as_deref() == original,
            "{}",
            tr(
                "磁盘内容已变化。请先复制草稿，再重新载入。",
                "File changed on disk. Copy your draft before reloading."
            )
        );
        if original.is_none() {
            temp.persist_noclobber(path)?;
        } else {
            temp.persist(path)?;
        }
        Ok(())
    }
}

fn discover(home: &Path, cwd: &Path) -> Result<Vec<Document>> {
    let mut dirs = Vec::new();
    if cwd.is_absolute()
        && !cwd.to_string_lossy().starts_with(r"\\")
        && !cwd.to_string_lossy().starts_with("//")
        && cwd.is_dir()
    {
        let root = cwd
            .ancestors()
            .find(|p| p.join(".git").exists())
            .unwrap_or(cwd);
        for dir in cwd.ancestors() {
            if dir != home {
                dirs.push((dir, false));
            }
            if dir == root {
                break;
            }
        }
    }
    dirs.push((home, true));
    let mut files = Vec::new();
    for (i, (dir, global)) in dirs.iter().enumerate() {
        for name in [NORMAL, OVERRIDE] {
            let path = dir.join(name);
            let original = read(&path)?;
            if original.is_none()
                && (name == OVERRIDE || (i != 0 && !global && i + 2 != dirs.len()))
            {
                continue;
            }
            files.push(Document {
                path,
                draft: original.clone().unwrap_or_default(),
                original,
                global: *global,
            });
        }
    }
    Ok(files)
}

enum Done {
    Read(Result<Vec<Document>>),
    Saved(Result<()>),
}
#[derive(Default)]
pub(super) struct Editor {
    cwd: Option<String>,
    docs: Vec<Document>,
    selected: usize,
    job: Option<mpsc::Receiver<Done>>,
    error: String,
    saved: bool,
}
impl Editor {
    pub(super) fn saving(&self) -> bool {
        self.job.is_some() && self.unsaved()
    }
    pub fn unsaved(&self) -> bool {
        self.docs.iter().any(Document::dirty)
    }
    pub fn refresh(&mut self) {
        if self.job.is_none() && !self.unsaved() {
            self.cwd = None;
        }
    }
    fn start(&mut self, ctx: &Context, work: impl FnOnce() -> Done + Send + 'static) {
        let (tx, rx) = mpsc::channel();
        self.job = Some(rx);
        self.error.clear();
        self.saved = false;
        let ctx = ctx.clone();
        tokio::task::spawn_blocking(move || {
            let _ = tx.send(work());
            ctx.request_repaint();
        });
    }
    pub fn show(&mut self, ui: &mut Ui, chat: &Chat) {
        let cwd = &chat.active.cwd;
        if let Some(rx) = &self.job {
            let result = match rx.try_recv() {
                Ok(out) => out,
                Err(mpsc::TryRecvError::Empty) => {
                    ui.spinner();
                    return;
                }
                Err(_) => {
                    self.job = None;
                    self.error = tr("读取失败", "Worker stopped").into();
                    return;
                }
            };
            self.job = None;
            match result {
                Done::Read(Ok(files)) => {
                    self.docs = files;
                    self.selected = 0;
                }
                Done::Saved(Ok(())) => {
                    let file = &mut self.docs[self.selected];
                    file.original = Some(file.draft.clone());
                    self.saved = true;
                }
                Done::Saved(Err(e)) | Done::Read(Err(e)) => self.error = e.to_string(),
            }
        }
        ui.separator();
        let dirty = self.unsaved();
        if self.cwd.as_ref() != Some(cwd) {
            if dirty {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    tr(
                        "仍在编辑上个项目。请保存或撤销后切换。",
                        "Editing the previous project. Save or revert to switch.",
                    ),
                );
            } else {
                self.docs.clear();
                self.cwd = Some(cwd.clone());
                let cwd = PathBuf::from(cwd);
                self.start(ui.ctx(), move || {
                    Done::Read(crate::runtime::home().and_then(|home| discover(&home, &cwd)))
                });
                ui.spinner();
                return;
            }
        }
        ui.add_space(7.);
        if !self.error.is_empty() {
            ui.colored_label(ui.visuals().error_fg_color, &self.error);
        }
        if let Some(paths) = &chat.instructions {
            CollapsingHeader::new(format!(
                "{} · {}",
                tr(
                    "引擎上次报告的指令来源",
                    "Last reported instruction sources"
                ),
                paths.len()
            ))
            .id_salt(("sources", &chat.active.id))
            .show(ui, |ui| {
                for path in paths {
                    ui.monospace(path);
                }
            });
        } else {
            ui.weak(tr(
                "尚无引擎加载记录。下列文件来自磁盘。",
                "No loading report yet. Showing files on disk.",
            ));
        }
        if self.docs.is_empty() {
            return;
        }
        ui.add_space(8.);
        ui.horizontal_wrapped(|ui| {
            for (i, file) in self.docs.iter().enumerate() {
                let parent = file.path.parent().unwrap();
                let prefix = if file.global {
                    tr("全局", "Global")
                } else if parent == Path::new(cwd) {
                    tr("项目", "Project")
                } else {
                    parent.file_name().and_then(|s| s.to_str()).unwrap_or("…")
                };
                let name = file.path.file_name().unwrap().to_string_lossy();
                if ui
                    .add_enabled_ui(!dirty || self.selected == i, |ui| {
                        ui.pixel_selectable_label(i == self.selected, format!("{prefix} · {name}"))
                            .on_hover_text(file.path.display().to_string())
                    })
                    .inner
                    .clicked()
                {
                    self.selected = i;
                    self.saved = false;
                }
            }
        });
        ui.add_space(8.);
        let file = &self.docs[self.selected];
        let shadowed = file.path.ends_with(NORMAL)
            && self.docs.iter().any(|f| {
                f.path == file.path.with_file_name(OVERRIDE) && !f.draft.trim().is_empty()
            });
        if shadowed {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                tr(
                    "同目录的 AGENTS.override.md 优先。",
                    "AGENTS.override.md takes precedence here.",
                ),
            );
        }
        let file = &mut self.docs[self.selected];
        ui.horizontal_wrapped(|ui| {
            ui.label(icon(Icon::FileCode, 16.).color(accent(ui)));
            ui.add(
                Label::new(file.path.display().to_string())
                    .wrap()
                    .selectable(true),
            );
            if tool(ui, Icon::Copy, tr("复制路径", "Copy path")).clicked() {
                ui.ctx().copy_text(file.path.display().to_string());
            }
        });
        if file.global {
            ui.weak(tr(
                "影响本应用所有项目。",
                "Applies to every project in this app.",
            ));
        }
        ui.add_space(6.);
        let edit = ui
            .push_id(&file.path, |ui| {
                ScrollArea::vertical()
                    .max_height(355.)
                    .id_salt("instructions")
                    .show(ui, |ui| {
                        ui.add(
                            crate::widgets::TextEdit::multiline(&mut file.draft)
                                .desired_width(f32::INFINITY)
                                .desired_rows(11)
                                .hint_text(tr(
                                    "填写构建、测试和编码约定…",
                                    "Add build, test and coding instructions…",
                                )),
                        )
                    })
                    .inner
            })
            .inner;
        if edit.changed() {
            self.saved = false;
        }
        let dirty = file.dirty();
        let mut save = false;
        let mut reload = false;
        ui.horizontal_wrapped(|ui| {
            let caption = if file.original.is_none() {
                tr("创建文件", "Create file")
            } else {
                tr("保存", "Save")
            };
            save = ui
                .add_enabled(dirty, crate::widgets::Button::new(caption))
                .on_hover_text("Ctrl+S")
                .clicked()
                || dirty
                    && edit.has_focus()
                    && ui.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::S));
            if dirty {
                if ui.pixel_button(tr("复制草稿", "Copy draft")).clicked() {
                    ui.ctx().copy_text(file.draft.clone());
                }
                reload = ui
                    .pixel_button(tr("撤销并重载", "Revert and reload"))
                    .clicked();
            }
            ui.weak(format!("{} B", file.draft.len()));
            if self.saved {
                ui.colored_label(accent(ui), tr("已保存", "Saved"));
            }
            ui.weak(tr(
                "新建会话时读取，当前任务保持原规则。",
                "Start a new chat to load changes. Running tasks keep their rules.",
            ));
        });
        if save {
            let (path, original, text) =
                (file.path.clone(), file.original.clone(), file.draft.clone());
            self.start(ui.ctx(), move || {
                Done::Saved(Document::store(&path, original.as_deref(), &text))
            });
        } else if reload {
            file.draft = file.original.clone().unwrap_or_default();
            self.refresh();
            ui.ctx().request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn layers_and_conflicting_updates() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        let global = base.join("home");
        let root = base.join("repo");
        let sub = root.join("client");
        fs::create_dir_all(&sub).unwrap();
        fs::create_dir(&global).unwrap();
        fs::create_dir(root.join(".git")).unwrap();
        fs::write(root.join(OVERRIDE), "custom").unwrap();
        let files = discover(&global, &sub).unwrap();
        assert_eq!(files.len(), 4);
        assert!(files.last().unwrap().global);
        assert_eq!(files[0].path, sub.join(NORMAL));
        assert_eq!(files[2].draft, "custom");
        Document::store(&files[0].path, None, "first").unwrap();
        assert!(Document::store(&files[0].path, None, "stale").is_err());
        Document::store(&files[0].path, Some("first"), "second").unwrap();
        assert!(Document::store(&files[0].path, Some("first"), "late").is_err());
        assert_eq!(read(&files[0].path).unwrap().unwrap(), "second");
        assert!(!global.join(NORMAL).exists());
    }
}
