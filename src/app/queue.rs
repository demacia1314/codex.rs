use super::*;
use serde_json::{Value, json};

pub(super) struct Editor {
    thread: String,
    item: Value,
    text: String,
    submitting: bool,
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
    editable(item)?;
    if draft.trim().is_empty() {
        return None;
    }
    let mut input = item["input"].clone();
    let part = input
        .as_array_mut()?
        .iter_mut()
        .find(|part| part["type"] == "text")?;
    part["text"] = json!(draft);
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
        let item = self.chat.queued[0].clone();
        self.queue = Some(Editor {
            thread: self.chat.active.id.clone(),
            text: editable(&item).unwrap().into(),
            item,
            submitting: false,
        });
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
                                ui.horizontal(|ui| {
                                    ui.strong(format!("{:02}", index + 1));
                                    ui.add(
                                        Label::new(excerpt.lines().next().unwrap_or_default())
                                            .truncate(),
                                    )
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
            "edit" => {
                self.queue = Some(Editor {
                    thread: self.chat.active.id.clone(),
                    item: item.clone(),
                    text: editable(item).unwrap_or_default().into(),
                    submitting: false,
                })
            }
            "run" if !self.chat.busy => {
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
                "队列仍在运行。图片、技能和工具引用会保留。",
                "The queue keeps running. Images, skills and tool references are preserved.",
            ));
            ui.add_space(6.0);
            ScrollArea::vertical()
                .id_salt("queue-body")
                .max_height(ctx.content_rect().height() * 0.38)
                .show(ui, |ui| {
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
                    && !editor.text.trim().is_empty()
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
