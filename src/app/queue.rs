use super::*;
use serde_json::{Value, json};

pub(super) struct Editor {
    thread: String,
    item: Value,
    text: String,
    files: Vec<String>,
    submitting: bool,
}

impl Editor {
    fn new(thread: &str, item: &Value) -> Option<Self> {
        let mut files = Vec::new();
        let text = crate::media::split_user_text(editable(item)?, &mut files);
        Some(Self {
            thread: thread.to_owned(),
            text: text.to_owned(),
            item: item.clone(),
            files,
            submitting: false,
        })
    }
}

fn editable(item: &Value) -> Option<&str> {
    let mut parts = item["input"]
        .as_array()?
        .iter()
        .filter(|part| part["type"] == "text");
    let text = parts.next()?;
    if parts.next().is_some()
        || ["text_elements", "textElements"]
            .iter()
            .any(|key| text[key].as_array().is_some_and(|v| !v.is_empty()))
    {
        return None;
    }
    text["text"].as_str()
}

fn replace_text(item: &Value, draft: &str) -> Option<Value> {
    let mut files = Vec::new();
    crate::media::split_user_text(editable(item)?, &mut files);
    if draft.trim().is_empty() && files.is_empty() {
        return None;
    }
    let mut input = item["input"].clone();
    let part = input
        .as_array_mut()?
        .iter_mut()
        .find(|part| part["type"] == "text")?;
    part["text"] = Value::String(crate::media::with_files(draft, &files));
    Some(input)
}

fn reordered(items: &[Value], index: usize, next: usize) -> Option<Vec<&str>> {
    if index >= items.len() || next >= items.len() || index.abs_diff(next) != 1 {
        return None;
    }
    let mut ids: Vec<_> = items
        .iter()
        .map(|v| v["id"].as_str().filter(|id| !id.is_empty()))
        .collect::<Option<_>>()?;
    ids.swap(index, next);
    Some(ids)
}

impl App {
    #[cfg(feature = "ui-smoke")]
    pub(super) fn preview_queue(&mut self) {
        self.queue = Editor::new(&self.chat.active.id, &self.chat.queued[0]);
    }
    pub(super) fn queue_strip(&mut self, ui: &mut Ui) {
        if self.chat.queued.is_empty() {
            return;
        }
        let mut action = None;
        let locked = [
            "thread/queue/delete",
            "thread/queue/update",
            "thread/queue/reorder",
            "thread/queue/start",
            "thread/queue/add",
            "thread/queue/list",
        ]
        .iter()
        .any(|m| self.chat.waiting(m));
        ui.pixel_menu_button(
            format!("{} · {}", tr("排队中", "Queued"), self.chat.queued.len()),
            |ui| {
                ui.set_width(430.0_f32.min(ui.ctx().content_rect().width() - 60.0));
                ui.weak(tr(
                    "按顺序发送 · 可修改未开始的消息",
                    "Sent in order · Edit messages before they run",
                ));
                ui.add_enabled_ui(!locked, |ui| {
                    ScrollArea::vertical().max_height(250.0).show(ui, |ui| {
                        for (index, item) in self.chat.queued.iter().enumerate() {
                            ui.push_id(index, |ui| {
                                let text = editable(item);
                                let excerpt = item["input"]
                                    .as_array()
                                    .into_iter()
                                    .flatten()
                                    .find_map(|v| v["text"].as_str())
                                    .unwrap_or_default();
                                let mut files = Vec::new();
                                let prompt = crate::media::split_user_text(excerpt, &mut files);
                                let title = prompt
                                    .lines()
                                    .next()
                                    .filter(|s| !s.trim().is_empty())
                                    .or_else(|| files.first().map(|f| file_name(f)))
                                    .unwrap_or_else(|| tr("附件", "Attachment"));
                                ui.horizontal(|ui| {
                                    ui.strong(format!("{:02}", index + 1));
                                    if !files.is_empty() {
                                        ui.weak(format!("{} {}", tr("文件", "Files"), files.len()));
                                    }
                                    ui.add(Label::new(title).truncate())
                                        .on_hover_text(short(excerpt, 1200));
                                });
                                ui.horizontal_wrapped(|ui| {
                                    let mut button =
                                        |ui: &mut Ui, enabled: bool, label: &str, kind| {
                                            if ui
                                                .add_enabled(
                                                    enabled,
                                                    crate::widgets::Button::new(label),
                                                )
                                                .clicked()
                                            {
                                                action = Some((index, kind));
                                                ui.close();
                                            }
                                        };
                                    button(ui, index > 0, tr("上移", "Up"), "up");
                                    button(
                                        ui,
                                        index + 1 < self.chat.queued.len(),
                                        tr("下移", "Down"),
                                        "down",
                                    );
                                    button(ui, text.is_some(), tr("编辑", "Edit"), "edit");
                                    if !self.chat.busy {
                                        button(ui, true, tr("运行", "Run"), "run");
                                    }
                                    button(ui, true, tr("取消排队", "Remove"), "remove");
                                });
                                ui.separator();
                            });
                        }
                    });
                });
            },
        );
        let Some((index, kind)) = action else { return };
        let item = &self.chat.queued[index];
        let params = json!({"threadId":self.chat.active.id,"queuedSubmissionId":item["id"]});
        match kind {
            "up" | "down" => {
                let next = if kind == "up" {
                    index.saturating_sub(1)
                } else {
                    index + 1
                };
                if let Some(ids) = reordered(&self.chat.queued, index, next) {
                    self.chat.rpc(
                        "thread/queue/reorder",
                        json!({"threadId":self.chat.active.id,"queuedSubmissionIds":ids}),
                    );
                }
            }
            "edit" => self.queue = Editor::new(&self.chat.active.id, item),
            "run" if !self.chat.busy && self.chat.check_send_route() => {
                self.chat.busy = true;
                self.chat.since = Instant::now();
                self.chat.rpc("thread/queue/start", params);
            }
            "remove" => self.chat.rpc("thread/queue/delete", params),
            _ => {}
        }
    }

    pub(super) fn queue_editor(&mut self, ctx: &Context) {
        if !self.chat.approvals.is_empty() {
            return;
        }
        let Some(editor) = &mut self.queue else {
            return;
        };
        if editor.submitting && !self.chat.waiting("thread/queue/update") {
            editor.submitting = false;
            if self.chat.error.is_empty() {
                self.queue = None;
                return;
            }
        }
        let present =
            editor.thread == self.chat.active.id && self.chat.queued.contains(&editor.item);
        let mut close = false;
        let mut submit = false;
        let dialog = crate::app::overlay(ctx, Id::new("edit-queued")).show(ctx, |ui| {
            ui.set_width(480.0_f32.min(ctx.content_rect().width() - 64.0));
            crate::app::dialog_title(ui, Art::Write, tr("编辑排队消息", "Edit queued message"));
            ui.weak(tr(
                "队列仍在运行。附件、技能和工具引用会保留。",
                "The queue keeps running. Attachments, skills and tool references are preserved.",
            ));
            ui.add_space(6.0);
            ScrollArea::vertical()
                .id_salt("queue-body")
                .max_height(ctx.content_rect().height() * 0.38)
                .show(ui, |ui| {
                    if !editor.files.is_empty() {
                        ScrollArea::horizontal()
                            .id_salt("queue-files")
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    for path in &editor.files {
                                        super::attachments::thumbnail(
                                            ui,
                                            &mut self.chat.media,
                                            path,
                                            false,
                                        );
                                    }
                                });
                            });
                        ui.add_space(4.);
                    }
                    ui.add_enabled(
                        !editor.submitting,
                        crate::widgets::TextEdit::multiline(&mut editor.text)
                            .desired_width(ui.available_width() - 20.0)
                            .desired_rows(6),
                    );
                });
            ui.add_space(6.0);
            if !present {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    tr(
                        "该消息已开始、被修改或已移除。可复制此处的修改。",
                        "This item has changed or left the queue. You can copy your edits.",
                    ),
                );
            }
            if !self.chat.error.is_empty() {
                ui.colored_label(ui.visuals().error_fg_color, short(&self.chat.error, 160));
            }
            ui.horizontal_wrapped(|ui| {
                if ui.pixel_button(tr("复制", "Copy")).clicked() {
                    ctx.copy_text(editor.text.clone());
                }
                if ui.pixel_button(tr("关闭", "Close")).clicked() {
                    close = true;
                }
                if present
                    && !editor.submitting
                    && (!editor.text.trim().is_empty() || !editor.files.is_empty())
                    && primary(ui, tr("更新队列", "Update queue")).clicked()
                {
                    submit = true;
                }
            });
        });
        if submit && let Some(input) = replace_text(&editor.item, &editor.text) {
            self.chat.error.clear();
            self.chat.rpc("thread/queue/update",json!({"threadId":editor.thread,"queuedSubmissionId":editor.item["id"],"input":input}));
            editor.submitting = true;
        } else if close || dialog.should_close() {
            self.queue = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn queued_document_references_survive_edits_and_empty_prompts() {
        let files = [r"C:\my doc.pdf", r"D:\資料\表.csv"].map(String::from);
        for before in ["", "hello"] {
            let item = json!({"input":[{"type":"text","text":crate::media::with_files(before, &files)},{"type":"localAudio","path":"voice.wav"}]});
            let editor = Editor::new("a", &item).unwrap();
            assert_eq!(editor.files, files);
            assert_eq!(editor.text, before);
            for after in ["", "下一版"] {
                let updated = replace_text(&item, after).unwrap();
                assert_eq!(updated[0]["text"], crate::media::with_files(after, &files));
                assert_eq!(updated[1], item["input"][1]);
            }
        }
    }
    #[test]
    fn editing_replaces_only_plain_text() {
        let item = json!({"id":"a","input":[{"type":"localImage","path":"a.png"},{"type":"text","text":"before","text_elements":[]},{"type":"skill","name":"review"}]});
        let result = replace_text(&item, "修改\nHello").unwrap();
        assert_eq!(result[0], item["input"][0]);
        assert_eq!(result[1]["text"], "修改\nHello");
        assert_eq!(result[2], item["input"][2]);
        assert!(replace_text(&item, "   ").is_none());
        assert!(
            replace_text(
                &json!({"input":[{"type":"text","text":"a"},{"type":"text","text":"b"}]}),
                "x"
            )
            .is_none()
        );
        let batch = [item, json!({"id":"b"}), json!({"id":"c"})];
        assert_eq!(reordered(&batch, 0, 1).unwrap(), ["b", "a", "c"]);
        assert!(reordered(&batch, 2, 3).is_none());
    }
}
