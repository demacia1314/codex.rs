use super::*;
use crate::config::drafts::{Draft, Operation};

#[derive(Default)]
pub(super) struct Shelf {
    pub open: bool,
    rows: Vec<Draft>,
    query: String,
    confirm: Option<String>,
    job: Option<mpsc::Receiver<anyhow::Result<Vec<Draft>>>>,
    saving: bool,
    status: String,
    cwd: String,
}

impl Shelf {
    pub fn pending(&self) -> bool {
        self.job.is_some()
    }
    fn run(&mut self, ctx: &Context, cwd: &str, op: Operation) {
        if self.pending() {
            return;
        }
        if self.cwd != cwd {
            self.rows.clear();
        }
        cwd.clone_into(&mut self.cwd);
        let cwd = cwd.to_owned();
        self.saving = matches!(op, Operation::Save(_));
        self.status.clear();
        let (tx, rx) = mpsc::channel();
        self.job = Some(rx);
        let ctx = ctx.clone();
        tokio::task::spawn_blocking(move || {
            let _ = tx.send(crate::config::drafts::run(&cwd, op));
            ctx.request_repaint();
        });
    }
    pub fn show(&mut self, ctx: &Context, cwd: &str) {
        self.open = true;
        self.confirm = None;
        self.query.clear();
        self.run(ctx, cwd, Operation::List);
    }
}

fn append_draft(chat: &mut Chat, draft: &Draft) {
    if !draft.text.is_empty() && chat.draft != draft.text {
        if !chat.draft.is_empty() {
            chat.draft.push_str("\n\n");
        }
        chat.draft.push_str(&draft.text);
    }
    for image in &draft.images {
        if !chat.images.contains(image) {
            chat.images.push(image.clone());
        }
    }
}

impl App {
    pub(super) fn save_draft(&mut self) {
        if self.chat.temporary {
            self.notice = tr(
                "临时对话仅在本次使用期间保留草稿。",
                "Temporary drafts stay in memory only.",
            )
            .into();
            return;
        }
        if self.chat.draft.trim().is_empty() && self.chat.images.is_empty() {
            self.notice = tr("先输入要保存的内容。", "Enter a draft first.").into();
            return;
        }
        if self.shelf.pending() {
            self.notice = tr(
                "正在处理草稿，请稍候。",
                "Please wait for the draft operation.",
            )
            .into();
            return;
        }
        let d = Draft::new(
            &self.chat.active.id,
            &self.chat.active.cwd,
            &self.chat.draft,
            &self.chat.images,
        );
        self.shelf
            .run(&self.ctx, &self.chat.active.cwd, Operation::Save(d));
    }

    pub(super) fn drafts_dialog(&mut self, ctx: &Context) {
        let shelf = &mut self.shelf;
        if let Some(rx) = &shelf.job {
            let result = match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => Some(Err(anyhow::anyhow!("Disconnected"))),
                Ok(res) => Some(res),
            };
            if let Some(result) = result {
                shelf.job = None;
                match result {
                    Ok(rows) => {
                        shelf.rows = rows;
                        if shelf.saving {
                            self.notice = tr(
                                "已加密保存到项目草稿。",
                                "Encrypted draft saved in the workspace.",
                            )
                            .into();
                        }
                    }
                    Err(_) => {
                        shelf.status=tr("无法读写草稿，请检查存储。最多 32 条，合计 4 MiB。","Draft storage unavailable. Check storage and the limit of 32 drafts or 4 MiB.").into();
                        self.notice = shelf.status.clone();
                    }
                }
            }
        }
        if shelf.open && shelf.cwd != self.chat.active.cwd {
            shelf.rows.clear();
            shelf.confirm = None;
            if !shelf.pending() {
                shelf.show(ctx, &self.chat.active.cwd);
            }
        }
        if !shelf.open || !self.chat.approvals.is_empty() {
            return;
        }
        let mut restore = None;
        let mut remove = None;
        let mut close = false;
        let window = crate::app::overlay(ctx, Id::new("drafts")).show(ctx, |ui| {
            ui.set_width(550.0_f32.min(ctx.content_rect().width() - 72.0));
            crate::app::dialog_title(ui, Art::Write, tr("草稿", "Drafts"));
            ui.weak(tr(
                "Ctrl+S 将草稿加密保存到项目。附件只保留路径。",
                "Ctrl+S saves an encrypted project draft with attachment paths.",
            ));
            ui.add(
                crate::widgets::TextEdit::singleline(&mut shelf.query)
                    .hint_text(tr(
                        "搜索文字、附件或项目",
                        "Filter by text, attachment or project",
                    ))
                    .desired_width(ui.available_width() - 20.0),
            );
            if !shelf.status.is_empty() {
                ui.colored_label(ui.visuals().error_fg_color, &shelf.status);
            }
            if shelf.pending() {
                ui.spinner();
            }
            let filter = shelf.query.trim().to_lowercase();
            ScrollArea::vertical()
                .max_height(ctx.content_rect().height() * 0.51)
                .show(ui, |ui| {
                    for saved in [false, true] {
                        let items = if saved {
                            &shelf.rows
                        } else {
                            &self.chat.recent_drafts
                        };
                        ui.separator();
                        ui.strong(if saved {
                            tr("已保存到本机", "Saved locally")
                        } else {
                            tr("本次运行", "This session")
                        });
                        let mut count = 0;
                        for draft in items {
                            if !filter.is_empty()
                                && !draft.text.to_lowercase().contains(&filter)
                                && !draft.cwd.to_lowercase().contains(&filter)
                                && !draft
                                    .images
                                    .iter()
                                    .any(|p| file_name(p).to_lowercase().contains(&filter))
                            {
                                continue;
                            }
                            count += 1;
                            ui.push_id(&draft.key, |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(short(file_name(&draft.cwd), 25))
                                        .on_hover_text(&draft.cwd);
                                    ui.weak(age(draft.updated));
                                    if !draft.images.is_empty() {
                                        ui.weak(format!(
                                            "{} × {}",
                                            tr("附件", "Attachments"),
                                            draft.images.len()
                                        ))
                                        .on_hover_text(draft.images.join("\n"));
                                    }
                                    if ui
                                        .pixel_small_button(tr("追加到输入框", "Append to draft"))
                                        .clicked()
                                    {
                                        restore = Some(draft.clone());
                                    }
                                    if shelf.confirm.as_deref() == Some(&draft.key) {
                                        if ui
                                            .pixel_small_button(tr("确认移除", "Confirm removal"))
                                            .clicked()
                                        {
                                            remove = Some((saved, draft.key.clone()));
                                        }
                                        if ui.pixel_small_button(tr("取消", "Cancel")).clicked() {
                                            shelf.confirm = None;
                                        }
                                    } else if shelf.job.is_none()
                                        && tool(ui, Icon::Trash2, tr("移除", "Remove")).clicked()
                                    {
                                        shelf.confirm = Some(draft.key.clone());
                                    }
                                });
                                if draft.text.trim().is_empty() {
                                    let names = draft
                                        .images
                                        .iter()
                                        .map(|p| file_name(p))
                                        .collect::<Vec<_>>()
                                        .join(" · ");
                                    ui.label(short(&names, 120))
                                        .on_hover_text(draft.images.join("\n"));
                                } else {
                                    ui.label(short(&draft.text.replace(['\n', '\r'], " "), 120))
                                        .on_hover_text(short(&draft.text, 1600));
                                }
                            });
                        }
                        if count == 0 {
                            ui.weak(tr("暂无草稿", "No drafts"));
                        }
                    }
                });
            close = ui.pixel_button(tr("关闭", "Close")).clicked();
        });
        if let Some((saved, key)) = remove {
            shelf.confirm = None;
            if saved {
                shelf.run(ctx, &self.chat.active.cwd, Operation::Remove(key));
            } else {
                self.chat.recent_drafts.retain(|d| d.key != key);
            }
        }
        if let Some(draft) = restore {
            append_draft(&mut self.chat, &draft);
            close = true;
        }
        if close || window.should_close() {
            shelf.open = false;
            self.focus_draft = true;
        }
    }
}
