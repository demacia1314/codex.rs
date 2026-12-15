use super::*;

impl OnDevice {
    pub(super) fn history_tools(&mut self, link: &mut Link, ui: &mut Ui, en: bool) {
        let l = |a, b| tr(en, a, b);
        let data = &self.directory;
        let project = txt(&link.view["project"]);
        if data["project"] != project {
            let r = space(ui, 60.);
            dots(ui, r.center(), palette(ui).mint);
            return;
        }
        let valid = self.available(link) && data["loading"] != true;
        let revision = &data["revision"];
        let query = txt(&data["query"]);
        let archived = data["archived"] == true;
        let bar = space(ui, 53.).shrink2(vec2(0., 4.));
        let tab = bar.with_min_x(bar.right() - 94.);
        let clear_width = if query.is_empty() { 0. } else { 46. };
        let search = bar.with_max_x(tab.left() - 7. - clear_width);
        let c = palette(ui);
        let (tap, press) = hit(
            ui,
            search,
            ("search", revision),
            l("搜索标题", "Search titles"),
            valid,
        );
        panel(
            ui.painter(),
            search.shrink(press),
            c.face,
            Stroke::new(1_f32, c.edge),
        );
        paint(
            ui,
            Art::Search,
            search.left_center() + vec2(21., 0.),
            21.,
            press,
        );
        line(
            ui,
            search.left_center() + vec2(41., 0.),
            search.width() - 47.,
            if query.is_empty() {
                l("搜索标题", "Search titles")
            } else {
                query
            },
            14.,
            if query.is_empty() { c.sub } else { c.text },
        );
        if tap {
            self.queue(link,json!({"op":"input","kind":"search","value":query,"revision":revision,"archived":archived}));
            return;
        }
        if action(
            ui,
            tab,
            ("archive-tab", revision),
            if archived {
                l("最近", "Recent")
            } else {
                l("已归档", "Archived")
            },
            Tone::Subtle,
            valid,
        ) {
            self.queue(
                link,
                json!({"op":"search","name":query,"revision":revision,"archived":!archived}),
            );
            return;
        }
        if !query.is_empty() {
            let reset = bar
                .with_min_x(search.right() + 2.)
                .with_max_x(tab.left() - 7.);
            let (clear, pressed) = hit(
                ui,
                reset,
                ("clear", revision),
                l("清除筛选", "Clear filter"),
                valid,
            );
            panel(ui.painter(), reset.shrink(pressed), c.face, Stroke::NONE);
            let center = reset.center();
            for step in -2..=2 {
                let px = step as f32 * 2.;
                for at in [vec2(px, px), vec2(px, -px)] {
                    ui.painter().rect_filled(
                        Rect::from_center_size(center + at, Vec2::splat(2.)),
                        0,
                        c.mint,
                    );
                }
            }
            if clear {
                self.queue(
                    link,
                    json!({"op":"search","name":"","revision":revision,"archived":archived}),
                );
            }
        }
    }
    pub(super) fn history(&mut self, link: &mut Link, ui: &mut Ui, en: bool) {
        let l = |a, b| tr(en, a, b);
        let data = &self.directory;
        let project = txt(&link.view["project"]);
        if data["project"] != project {
            return;
        }
        let c = palette(ui);
        let valid = self.available(link) && data["loading"] != true;
        let revision = &data["revision"];
        let page = data["page"].as_u64().unwrap_or(1);
        let query = txt(&data["query"]);
        let archived = data["archived"] == true;
        if data["failed"] == true {
            let retry = space(ui, 50.).shrink2(vec2(0., 3.));
            if action(
                ui,
                retry,
                ("retry", revision),
                l("操作失败 · 刷新", "Couldn't update · Refresh"),
                Tone::Subtle,
                valid,
            ) {
                self.queue(
                    link,
                    json!({"op":"history","revision":revision,"direction":0}),
                );
                return;
            }
        }
        let locked = self.account_locked(link);
        if query.is_empty() && !archived {
            let row = space(ui, 64.);
            let temp = row.with_min_x(row.right() - 53.);
            if temporary_button(ui, temp, en, valid) {
                self.dispatch(link, json!({"op":"temporary"}));
                return;
            }
            let mut child = area(ui, row.with_max_x(temp.left() - 4.), "create-chat");
            if item(
                &mut child,
                Art::Write,
                if locked {
                    l("新建 API 对话", "New API chat")
                } else {
                    l("新对话", "New chat")
                },
                project,
                "+",
                valid,
            ) {
                self.dispatch(link, json!({"op":if locked {"newApi"}else{"new"}}));
                return;
            }
        }
        let next = data["next"] == true;
        if let Some(direction) = pager(ui, en, false, data, valid) {
            self.queue(
                link,
                json!({"op":"history","direction":direction,"revision":revision}),
            );
            return;
        }
        let start = ui.next_widget_position().y;
        let mut drafts = false;
        if !archived && page == 1 && query.is_empty() {
            for (p, id, owner) in &self.blanks {
                if p != project || (!owner.is_empty() && self.profile["account"] != *owner) {
                    continue;
                }
                if !drafts {
                    section(ui, l("未发送", "Unsent"));
                    drafts = true;
                }
                let label = link
                    .drafts
                    .iter()
                    .find(|(k, _)| k.device == link.target && k.thread == *id)
                    .and_then(|(_, text)| text.trim().lines().next())
                    .map(|s| s.chars().take(80).collect::<String>())
                    .unwrap_or_else(|| l("附件", "Attachment").into());
                if ui
                    .push_id(("blank", id), |ui| {
                        item(
                            ui,
                            Art::Write,
                            &label,
                            if owner.is_empty() {
                                l("在新对话中继续", "Continue in new chat")
                            } else {
                                "ChatGPT"
                            },
                            l("草稿", "Draft"),
                            valid,
                        )
                    })
                    .inner
                {
                    self.dispatch(link, json!({"op":"recover","id":id}));
                    return;
                }
            }
        }
        let entries = array(&data["threads"]);
        if entries.is_empty() && !drafts {
            let r = space(ui, 64.);
            if data["loading"] == true {
                dots(ui, r.center(), c.mint);
            } else {
                center(
                    ui,
                    r,
                    if next && !query.is_empty() {
                        l("本页无匹配 · 可继续翻页", "No matches here · Try next")
                    } else if !query.is_empty() {
                        l("没有匹配的对话", "No matching chats")
                    } else if archived {
                        l("还没有归档对话", "No archived chats")
                    } else {
                        l("还没有历史对话", "No previous chats")
                    },
                    14.,
                    c.sub,
                );
            }
            return;
        }
        for pinned in [true, false] {
            let mut first = true;
            let rows: Vec<_> = entries
                .iter()
                .filter(|t| (t["pinned"] == true && !archived) == pinned)
                .collect();
            for (i, depth) in
                crate::thread_order(rows.iter().map(|t| (txt(&t["id"]), txt(&t["parent"]))))
            {
                let thread = rows[i];
                if first {
                    section(
                        ui,
                        if archived {
                            l("已归档", "Archived")
                        } else if pinned {
                            l("置顶", "Pinned")
                        } else {
                            l("最近", "Recent")
                        },
                    );
                    first = false;
                }
                let id = txt(&thread["id"]);
                let current = id == link.pin;
                let draft = if current {
                    !link.inputs[5].is_empty() || link.capture.ready()
                } else {
                    link.drafts
                        .iter()
                        .any(|(k, s)| k.thread == id && !s.is_empty())
                        || link.capture.parked(&link.target, id)
                };
                let short = id.get(id.len().saturating_sub(7)..).unwrap_or(id);
                let badge = if archived {
                    l("恢复", "Restore")
                } else if draft {
                    l("草稿", "Draft")
                } else if current {
                    l("当前", "Open")
                } else {
                    ""
                };
                let title = txt(&thread["title"]);
                let mut row = space(ui, 64.);
                row.min.x += depth.min(5) as f32 * 13.;
                if delete_row(ui, row, id, en, valid) {
                    self.queue(link, json!({"op":"delete","id":id,"revision":revision}));
                    return;
                }
                let mut child = area(ui, row.with_max_x(row.right() - 54.), ("chat-row", id));
                if child
                    .push_id((id, revision), |ui| {
                        item(
                            ui,
                            if archived {
                                Art::Folder
                            } else if pinned {
                                Art::Star
                            } else {
                                Art::Chat
                            },
                            title,
                            if thread["chatgpt"] == true {
                                "ChatGPT"
                            } else {
                                short
                            },
                            badge,
                            valid,
                        )
                    })
                    .inner
                {
                    if archived {
                        let name = title.to_owned();
                        self.confirm(
                            l("恢复这条对话？", "Restore this chat?"),
                            &name,
                            json!({"op":"unarchive","id":id,"revision":revision}),
                        );
                    } else if current {
                        self.open(link, Page::Chat);
                    } else {
                        self.dispatch(link, json!({"op":"resume","id":id,"revision":revision}));
                    }
                    return;
                }
            }
        }
        if ui.next_widget_position().y - start > ui.clip_rect().height() - 100.
            && let Some(direction) = pager(ui, en, true, data, valid)
        {
            self.queue(
                link,
                json!({"op":"history","direction":direction,"revision":revision}),
            );
        }
    }
}

fn pager(ui: &mut Ui, en: bool, bottom: bool, data: &V, enabled: bool) -> Option<i32> {
    let l = |a, b| tr(en, a, b);
    let page = data["page"].as_u64().unwrap_or(1);
    let next = data["next"] == true;
    if !next && page == 1 {
        return None;
    }
    let row = space(ui, 50.).shrink2(vec2(0., 3.));
    let width = (row.width() * 0.36).min(112.);
    if data["loading"] == true {
        dots(ui, row.center(), palette(ui).mint);
    } else {
        center(ui, row, &page.to_string(), 14., palette(ui).text);
    }
    for (direction, r, label, allowed) in [
        (
            -1,
            row.with_max_x(row.left() + width),
            l("上一页", "Previous"),
            page > 1,
        ),
        (
            1,
            row.with_min_x(row.right() - width),
            l("下一页", "Next"),
            next,
        ),
    ] {
        if action(
            ui,
            r,
            ("page", bottom, &data["revision"], direction),
            label,
            Tone::Subtle,
            allowed && enabled,
        ) {
            return Some(direction);
        }
    }
    None
}
