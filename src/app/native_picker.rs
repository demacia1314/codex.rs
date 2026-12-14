//! The common item dialog owns its STA thread. The window remains free to
//! render, pump engine events and receive the completion notification.
use super::*;
use std::path::PathBuf;

type Completion = Box<dyn FnOnce(&mut App, PathBuf)>;

pub(super) enum FileAction {
    Open,
    Save,
    Folder,
    Attach,
}

pub(super) enum Pick {
    Attachments,
    Workspace,
    Console,
    Git,
    Submit { thread_command: bool },
    Single(Completion),
}

#[derive(Default)]
pub(super) struct Dialogs {
    parent: rfd::AsyncFileDialog,
    pending: Option<Pending>,
}

struct Pending {
    intent: Pick,
    thread: String,
    cwd: String,
    page: Page,
    submission: Option<(String, Vec<String>)>,
    rx: mpsc::Receiver<Vec<PathBuf>>,
}

impl App {
    pub(super) fn pick(&mut self, intent: Pick) {
        if self.native_picker.pending.is_some()
            || self.chat.loading.is_some()
            || (!matches!(intent, Pick::Attachments) && self.chat.busy && self.chat.turn.is_empty())
        {
            return;
        }
        // Localize before crossing to the worker. The language is thread-local.
        let attachments = matches!(intent, Pick::Attachments);
        let dialog = self.native_picker.parent.clone();
        let dialog = if attachments {
            dialog
                .add_filter(tr("所有文件", "All files"), &["*"])
                .add_filter(
                    tr("图片、视频与音频", "Images, video & audio"),
                    crate::media::TYPES,
                )
        } else {
            dialog.set_title(crate::i18n::text("选择工作目录"))
        };
        let mode = if attachments {
            FileAction::Attach
        } else {
            FileAction::Folder
        };
        self.schedule_picker(intent, mode, dialog);
    }

    pub(super) fn file_dialog(
        &mut self,
        mode: FileAction,
        setup: impl FnOnce(rfd::AsyncFileDialog) -> rfd::AsyncFileDialog,
        apply: impl FnOnce(&mut Self, PathBuf) + 'static,
    ) {
        let dialog = setup(self.native_picker.parent.clone());
        self.schedule_picker(Pick::Single(Box::new(apply)), mode, dialog);
    }

    fn schedule_picker(&mut self, intent: Pick, mode: FileAction, dialog: rfd::AsyncFileDialog) {
        if self.native_picker.pending.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.native_picker.pending = Some(Pending {
            thread: self.chat.active.id.clone(),
            cwd: self.chat.active.cwd.clone(),
            page: self.page,
            submission: matches!(intent, Pick::Submit { .. })
                .then(|| (self.chat.draft.clone(), self.chat.images.clone())),
            intent,
            rx,
        });
        let ctx = self.ctx.clone();
        tokio::spawn(async move {
            let paths = match mode {
                FileAction::Attach => dialog.pick_files().await.unwrap_or_default(),
                FileAction::Open => dialog.pick_file().await.into_iter().collect(),
                FileAction::Save => dialog.save_file().await.into_iter().collect(),
                FileAction::Folder => dialog.pick_folder().await.into_iter().collect(),
            };
            let _ = tx.send(paths.into_iter().map(|h| h.path().to_owned()).collect());
            ctx.request_repaint();
        });
    }

    pub(super) fn poll_native_picker(&mut self, frame: &eframe::Frame) {
        self.native_picker.parent = rfd::AsyncFileDialog::new().set_parent(frame);
        let Some(pending) = &self.native_picker.pending else {
            return;
        };
        let paths = match pending.rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => vec![],
            Ok(paths) => paths,
        };
        let pending = self.native_picker.pending.take().unwrap();
        self.finish_pick(pending, paths);
    }

    fn finish_pick(&mut self, p: Pending, paths: Vec<PathBuf>) {
        // The active chat can change via the worker or Link during a dialog.
        let tied_to_chat = p.page == Page::Chat || !matches!(p.intent, Pick::Single(_));
        let moved = p.thread != self.chat.active.id
            || p.cwd != self.chat.active.cwd
            || self.chat.loading.is_some();
        if p.page != self.page
            || (tied_to_chat && moved)
            || p.submission.is_some_and(|(draft, images)| {
                self.chat.busy || draft != self.chat.draft || images != self.chat.images
            })
        {
            if !paths.is_empty() {
                self.notice = tr(
                    "会话或草稿已更改，请重新选择。",
                    "Chat or draft changed. Please select again.",
                )
                .into();
            }
            return;
        }
        if matches!(p.intent, Pick::Attachments | Pick::Submit { .. }) {
            self.focus_draft = true;
        }
        if matches!(p.intent, Pick::Attachments) {
            if !paths.is_empty() {
                self.add_files(paths);
            }
            return;
        }
        let Some(path) = paths.into_iter().next() else {
            return;
        };
        if let Pick::Single(apply) = p.intent {
            apply(self, path);
            return;
        }
        let cwd = path.display().to_string();
        self.select_workspace(cwd.clone());
        if self.chat.active.cwd != cwd {
            return;
        }
        match p.intent {
            Pick::Submit { thread_command } => {
                self.chat.submit(thread_command);
                if self.chat.sending_input() {
                    self.find.after_send();
                    self.expanded_draft = false;
                    self.ctx.data_mut(|d| {
                        d.remove::<eframe::egui::text_edit::TextEditState>(Id::new("draft"))
                    });
                }
            }
            Pick::Workspace if p.page == Page::Routines => self.page = Page::Routines,
            Pick::Console => self.toggle_console(),
            Pick::Git => self.open_git(),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn file_completion_obeys_cancellation_and_originating_page() {
        let ctx = Context::default();
        let cfg = Settings::default();
        let mut app = App::new(&ctx, cfg.clone(), Gateway::new(cfg).unwrap());
        let pending = || Pending {
            thread: String::new(),
            cwd: String::new(),
            page: Page::Settings,
            submission: None,
            intent: Pick::Single(Box::new(|app, path| {
                app.edit.projects.push(path.display().to_string());
            })),
            rx: mpsc::channel().1,
        };
        let out = std::env::temp_dir().join("project");
        app.finish_pick(pending(), vec![out.clone()]);
        app.page = Page::Settings;
        app.finish_pick(pending(), vec![]);
        assert!(app.edit.projects.is_empty());
        app.finish_pick(pending(), vec![out.clone()]);
        assert_eq!(app.edit.projects, [out.display().to_string()]);
    }

    #[tokio::test]
    async fn delayed_selection_cannot_cross_chat_or_submit_a_different_draft() {
        let ctx = Context::default();
        let cfg = Settings::default();
        let mut app = App::new(&ctx, cfg.clone(), Gateway::new(cfg).unwrap());
        let pick = |intent| Pending {
            thread: String::new(),
            cwd: String::new(),
            page: Page::Chat,
            submission: matches!(intent, Pick::Submit { .. }).then(|| ("old".into(), vec![])),
            intent,
            rx: mpsc::channel().1,
        };
        let dir = std::env::temp_dir();
        let file = dir.join("sample.png");
        app.chat.active.id = "other".into();
        app.finish_pick(pick(Pick::Attachments), vec![file.clone()]);
        assert!(app.chat.images.is_empty());
        app.chat.active.id.clear();
        app.chat.draft = "changed".into();
        app.finish_pick(
            pick(Pick::Submit {
                thread_command: false,
            }),
            vec![dir],
        );
        assert!(app.chat.active.cwd.is_empty());
        assert_eq!(app.chat.draft, "changed");
        app.finish_pick(pick(Pick::Attachments), vec![file.clone()]);
        assert_eq!(app.chat.images, [file.display().to_string()]);
        let dir = std::env::temp_dir();
        let pdf = dir.join("文档 project.pdf");
        app.finish_pick(pick(Pick::Attachments), vec![pdf.clone(), pdf.clone()]);
        assert_eq!(app.chat.images.len(), 2);
        assert_eq!(app.chat.images[1], pdf.display().to_string());
        app.notice.clear();
        app.add_files((0..32).map(|n| dir.join(format!("x-{n}.txt"))).collect());
        assert_eq!(app.chat.images.len(), 16);
        assert_eq!(
            app.chat.images[15],
            dir.join("x-13.txt").display().to_string()
        );
        assert!(!app.notice.is_empty());
        assert_eq!(app.chat.draft, "changed");
    }
}
