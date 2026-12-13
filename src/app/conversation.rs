use super::*;
use crate::chat::Entry;
use egui_commonmark::CommonMarkViewer;

mod find;
mod heights;
pub(super) use find::Find;
pub(super) use heights::Heights;

fn draft_limits(
    available: f32,
    line: f32,
    rows: u8,
    expanded: bool,
    in_thread: bool,
) -> (usize, f32) {
    let budget = (available - if in_thread { 205.0 } else { 257.0 }).max(line * 2.0 + 12.0);
    let fraction = if expanded { 0.65 } else { 0.40 };
    let height = (available * fraction).min(budget).max(line * 2.0 + 12.0);
    let limit = ((height - 12.0) / line).floor().max(2.0) as usize;
    let minimum = if expanded {
        limit
    } else {
        usize::from(rows).min(limit)
    };
    (minimum, limit as f32 * line)
}

fn centered(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    let margin =
        ((ui.available_width() - 860.0) / 2.0).max((ui.available_width() * 0.064).min(58.0));
    ui.horizontal_top(|ui| {
        ui.add_space(margin - 6.0);
        ui.allocate_ui_with_layout(
            vec2(ui.available_width() - margin, 0.0),
            Layout::top_down(Align::Min),
            content,
        );
    });
}

impl App {
    pub(super) fn permission_dialog(&mut self, ctx: &Context) {
        if !self.chat.confirm_full_access {
            return;
        }
        Modal::new(Id::new("full-access-confirmation")).show(ctx, |ui| {
            ui.set_width(440.0);
            ui.heading(crate::i18n::text("启用完全访问？"));
            ui.add_space(10.0);
            ui.label(crate::i18n::text("代理将能够访问工作区之外的文件、执行命令和联网，并跳过操作审批。仅对可信项目启用。"));
            ui.add_space(8.0);
            if self.chat.active.cwd.is_empty() {
                ui.small(tr("请先选择工作区，才能记住权限。", "Choose a workspace to remember this permission."));
            } else {
                ui.label(&self.chat.active.cwd);
                ui.checkbox(&mut self.remember_full, tr("为此工作区记住完全访问，重启后仍生效", "Remember full access for this workspace after restart"));
            }
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                if ui.pixel_button(crate::i18n::text("取消")).clicked() { self.chat.confirm_full_access = false; }
                if primary(ui, crate::i18n::text("启用完全访问")).clicked() {
                    self.set_access(crate::engine::Access::Full, self.remember_full);
                }
            });
        });
        if ctx.input(|input| input.key_pressed(Key::Escape)) {
            self.chat.confirm_full_access = false;
        }
    }

    pub fn conversation(&mut self, ctx: &Context) {
        if self.details && ctx.available_rect().width() < 710.0 {
            self.sidebar = false;
        }
        self.details(ctx);
        self.find_bar(ctx);
        let available = ctx.available_rect().height();
        let empty =
            self.chat.active.id.is_empty() && self.chat.entries.is_empty() && !self.chat.busy;
        if !empty {
            TopBottomPanel::bottom("compose")
                .show_separator_line(false)
                .frame(Frame::NONE.inner_margin(Margin::symmetric(0, 10)))
                .show(ctx, |ui| centered(ui, |ui| self.composer(ui, available)));
        }
        CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
            let progress = reveal(ctx, self.entered);
            ui.multiply_opacity(progress);
            ui.add_space((1.0 - progress) * 12.0);
            if empty {
                let offset =
                    ((available - 400.0) * if self.expanded_draft { 0.04 } else { 0.36 }).max(6.0);
                ScrollArea::vertical().id_salt("start").show(ui, |ui| {
                    ui.add_space(offset);
                    centered(ui, |ui| {
                        ui.vertical_centered(|ui| {
                            if available < 340.0 {
                                return;
                            }
                            let _welcome = ui.label(
                                RichText::new(crate::i18n::text("今天想做点什么？"))
                                    .size(f32::from(self.settings.typography.interface) + 12.0)
                                    .strong(),
                            );
                            #[cfg(test)]
                            ui.ctx().data_mut(|data| {
                                data.insert_temp(
                                    Id::new("welcome-geometry"),
                                    _welcome.rect.height(),
                                )
                            });
                            let project = if self.chat.active.cwd.is_empty() {
                                crate::i18n::text("选择项目")
                            } else {
                                file_name(&self.chat.active.cwd)
                            };
                            let label = format!(
                                "{}  {}  {}",
                                char::from(Icon::FolderOpen),
                                short(project, 28),
                                char::from(Icon::ChevronDown)
                            );
                            if ui
                                .add(
                                    crate::widgets::Button::new(
                                        RichText::new(label)
                                            .size(
                                                f32::from(self.settings.typography.interface) + 1.0,
                                            )
                                            .color(muted(ui)),
                                    )
                                    .frame_when_inactive(false),
                                )
                                .clicked()
                            {
                                self.project();
                            }
                        });
                        if available >= 340.0 {
                            ui.add_space(20.0);
                        }
                        self.composer(ui, available);
                        if self.expanded_draft
                            || available < 420.0
                            || !self.chat.draft.is_empty()
                            || !self.chat.images.is_empty()
                        {
                            return;
                        }
                        ui.add_space(10.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.add_space(((ui.available_width() - 550.0) / 2.0).max(0.0));
                            for (symbol, label, text) in [
                                (
                                    Icon::FileCode,
                                    crate::i18n::text("理解代码"),
                                    crate::i18n::text("请梳理这个项目的结构、关键入口和运行方式。"),
                                ),
                                (
                                    Icon::Hammer,
                                    crate::i18n::text("修复问题"),
                                    crate::i18n::text("请定位并修复这个问题："),
                                ),
                                (
                                    Icon::TestTube,
                                    crate::i18n::text("补测试"),
                                    crate::i18n::text("请为当前修改补充回归测试。"),
                                ),
                                (
                                    Icon::GitCompare,
                                    crate::i18n::text("查看改动"),
                                    crate::i18n::text(
                                        "请审查工作区尚未提交的改动，重点指出可能的回归。",
                                    ),
                                ),
                            ] {
                                if ui
                                    .add(
                                        crate::widgets::Button::new(
                                            RichText::new(format!(
                                                "{}  {label}",
                                                char::from(symbol)
                                            ))
                                            .color(muted(ui)),
                                        )
                                        .frame_when_inactive(false),
                                    )
                                    .clicked()
                                {
                                    self.chat.draft.push_str(text);
                                    self.focus_draft = true;
                                }
                            }
                        });
                    });
                });
                return;
            }
            let typography = &self.settings.typography;
            self.heights.set_key(Id::new((
                &self.chat.active.id,
                self.slash.raw,
                typography.interface,
                typography.chat,
                typography.code,
            )));
            ScrollArea::vertical()
                .id_salt(("conversation", &self.chat.active.id))
                .stick_to_bottom(self.find.following())
                .animated(false)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let start = ui.next_widget_position();
                    centered(ui, |ui| {
                        ui.style_mut().text_styles.insert(
                            TextStyle::Body,
                            FontId::proportional(self.settings.typography.chat.into()),
                        );
                        if let Some(index) = transcript(
                            ui,
                            &mut self.chat.entries,
                            &mut self.cache,
                            self.slash.raw,
                            &self.find,
                            &mut self.heights,
                        ) {
                            append_to_draft(&mut self.chat.draft, &self.chat.entries[index].body);
                            self.focus_draft = true;
                            ui.ctx().request_repaint();
                        }
                        if !self.chat.retry_status.is_empty() {
                            ui.horizontal_wrapped(|ui| {
                                ui.spinner();
                                ui.colored_label(
                                    ui.visuals().warn_fg_color,
                                    tr("连接中断，正在重试", "Connection interrupted, retrying"),
                                );
                                ui.weak(short(&self.chat.retry_status, 130));
                            });
                        }
                        if !self.chat.diff.is_empty() {
                            let (files, added, removed) = self.chat.diff_stats;
                            ui.horizontal(|ui| {
                                let (rect, _) =
                                    ui.allocate_exact_size(Vec2::splat(26.0), Sense::hover());
                                pixel::paint(ui, Art::Files, rect.center(), 25.0, 0.0);
                                if ui
                                    .add(
                                        crate::widgets::Button::new(if crate::i18n::english() {
                                            format!("Changed {} files", files.max(1))
                                        } else {
                                            format!("已更改 {} 个文件", files.max(1))
                                        })
                                        .frame_when_inactive(false),
                                    )
                                    .clicked()
                                {
                                    self.details = true;
                                    self.nav.git = false;
                                }
                                ui.colored_label(accent(ui), format!("+{added}"));
                                ui.colored_label(
                                    ui.visuals().error_fg_color,
                                    format!("−{removed}"),
                                );
                                if tool(ui, Icon::ChevronRight, crate::i18n::text("查看更改"))
                                    .clicked()
                                {
                                    self.details = true;
                                    self.nav.git = false;
                                }
                            });
                        }
                        ui.add_space(16.0);
                    });
                    self.find.finish_scroll(ui, start);
                });
        });
    }

    fn details(&mut self, ctx: &Context) {
        let amount = ease(ctx.animate_bool(Id::new("detail_motion"), self.details));
        if amount <= 0.0 {
            return;
        }
        let width = (ctx.available_rect().width() - 410.0).clamp(258.0, 348.0);
        SidePanel::right("details")
            .exact_width(width * amount)
            .resizable(false)
            .frame(Frame::NONE.fill(ctx.style().visuals.faint_bg_color))
            .show(ctx, |outer| {
                let bounds = outer.max_rect();
                let mut child = outer.new_child(UiBuilder::new().max_rect(Rect::from_min_size(
                    bounds.min + vec2(14.0, 12.0),
                    vec2(width - 28.0, bounds.height() - 24.0),
                )));
                child.set_clip_rect(bounds);
                child.multiply_opacity(amount);
                let ui = &mut child;
                if self.nav.git {
                    self.git_panel(ui);
                    return;
                }
                ui.horizontal(|ui| {
                    ui.heading(crate::i18n::text("工作详情"));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if tool(ui, Icon::X, crate::i18n::text("关闭")).clicked() {
                            self.details = false;
                        }
                    });
                });
                ui.separator();
                if self.chat.plan.is_empty() && self.chat.diff.is_empty() {
                    ui.centered_and_justified(|ui| {
                        ui.label(
                            RichText::new(crate::i18n::text("暂无计划或变更")).color(muted(ui)),
                        )
                    });
                } else {
                    if !self.chat.plan.is_empty() {
                        ui.collapsing(crate::i18n::text("计划"), |ui| {
                            for (step, status) in &self.chat.plan {
                                ui.horizontal(|ui| {
                                    let symbol = if status == "completed" {
                                        Icon::CircleCheck
                                    } else {
                                        Icon::CircleDot
                                    };
                                    ui.label(icon(symbol, 13.0));
                                    ui.small(step);
                                });
                            }
                        });
                    }
                    if !self.chat.diff.is_empty() {
                        ui.label(RichText::new(crate::i18n::text("变更预览")).strong());
                        ScrollArea::both().show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            for line in self.chat.diff.lines() {
                                let color = if line.starts_with('+') {
                                    accent(ui)
                                } else if line.starts_with('-') {
                                    ui.visuals().error_fg_color
                                } else if line.starts_with("@@") {
                                    ui.visuals().hyperlink_color
                                } else {
                                    ink(ui)
                                };
                                ui.add(
                                    Label::new(RichText::new(line).monospace().color(color))
                                        .selectable(true)
                                        .extend(),
                                );
                            }
                        });
                    }
                }
            });
    }

    pub fn approval(&mut self, ctx: &Context) {
        let request = self.chat.approvals.front().cloned().unwrap_or_default();
        if request["method"] == "mcpServer/elicitation/request" {
            let params = &request["params"];
            Modal::new(Id::new(("mcp-form", request["id"].to_string()))).show(ctx, |ui| {
                ui.set_width(440.0_f32.min(ctx.content_rect().width() * 0.8));
                ui.heading(format!(
                    "MCP · {}",
                    params["serverName"].as_str().unwrap_or_default()
                ));
                let valid = ScrollArea::vertical()
                    .max_height(ctx.content_rect().height() * 0.55)
                    .show(ui, |ui| {
                        ui.label(
                            params["message"]
                                .as_str()
                                .or(params["description"].as_str())
                                .unwrap_or_default(),
                        );
                        if params["mode"] != "url" {
                            return interactions::mcp_form(ui, &mut self.chat.mcp_reply, params);
                        }
                        extensions::web_link(
                            ui,
                            params["url"].as_str().unwrap_or_default(),
                            tr("打开链接", "Open link"),
                        );
                        reqwest::Url::parse(params["url"].as_str().unwrap_or_default())
                            .is_ok_and(|url| url.scheme() == "https" && url.host_str().is_some())
                    })
                    .inner;
                ui.horizontal(|ui| {
                    if ui.pixel_button(tr("拒绝", "Decline")).clicked() {
                        self.chat.answer_mcp(false);
                    }
                    if ui
                        .add_enabled(
                            valid,
                            crate::widgets::Button::new(tr("确认发送", "Send response")),
                        )
                        .clicked()
                    {
                        self.chat.answer_mcp(true);
                    }
                });
            });
            return;
        }
        if request["method"] == "item/tool/requestUserInput" {
            self.questions(ctx, &request);
            return;
        }
        Window::new(crate::i18n::text("需要确认"))
            .collapsible(false)
            .resizable(false)
            .default_width(470.0)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(
                        if request["method"] == "item/commandExecution/requestApproval" {
                            crate::i18n::text("Codex 请求执行命令")
                        } else if request["method"] == "item/fileChange/requestApproval" {
                            crate::i18n::text("Codex 请求修改文件")
                        } else {
                            crate::i18n::text("Codex 请求额外权限")
                        },
                    )
                    .strong()
                    .size(17.0),
                );
                ui.add_space(8.0);
                let params = &request["params"];
                let mut detail = serde_json::to_string_pretty(params).unwrap_or_default();
                if let Some(entry) = self.chat.entries.iter().rev().find(|entry| {
                    params["itemId"] == entry.id
                        && params["turnId"]
                            .as_str()
                            .is_none_or(|turn| turn == entry.turn_id)
                        && (entry.label.starts_with("文件变更")
                            || entry.label.starts_with("File changes"))
                }) {
                    detail.push_str(&format!("\n{}", entry.body));
                }
                ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                    ui.set_max_width(500.0);
                    ui.add(
                        Label::new(RichText::new(detail).monospace())
                            .selectable(true)
                            .wrap(),
                    );
                });
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if primary(ui, crate::i18n::text("允许")).clicked() {
                            self.chat.approve(true);
                        }
                        if ui.pixel_button(crate::i18n::text("拒绝")).clicked() {
                            self.chat.approve(false);
                        }
                    });
                });
            });
    }
}

fn append_to_draft(draft: &mut String, message: &str) {
    if !draft.is_empty() && !draft.ends_with('\n') {
        draft.push('\n');
    }
    draft.push_str(message);
}

fn transcript(
    ui: &mut Ui,
    entries: &mut [Entry],
    cache: &mut CommonMarkCache,
    raw: bool,
    find: &Find,
    heights: &mut Heights,
) -> Option<usize> {
    let selected = find.selected();
    let mut reuse = None;
    let width = ui.available_width();
    let clip = ui.clip_rect().expand(120.0);
    let spacing = ui.spacing().item_spacing.y;
    heights.sync(entries, width, spacing);
    let origin = ui.next_widget_position().y;
    let start = heights.first_visible(clip.top() - origin);
    let gap = heights.before(start);
    if gap > 0.0 {
        ui.allocate_space(vec2(width, (gap - spacing).max(0.0)));
    }
    let mut end = start;
    for (index, entry) in entries.iter_mut().enumerate().skip(start) {
        if ui.next_widget_position().y > clip.bottom() {
            break;
        }
        let hit = selected.filter(|hit| hit.row == index);
        let (append, anchor) = message(ui, entry, cache, raw, hit);
        if let Some((_, height)) = entry.size {
            heights.measure(index, height);
        }
        if append {
            reuse = Some(index);
        }
        if let Some(rect) = anchor {
            find.target(ui, rect);
        }
        end = index + 1;
    }
    if let Some(hit) = selected
        && hit.row < entries.len()
        && !(start..end).contains(&hit.row)
    {
        let y = origin + heights.before(hit.row);
        find.target(
            ui,
            Rect::from_min_size(
                pos2(ui.min_rect().left(), y),
                vec2(width, heights.height(hit.row).min(84.0)),
            ),
        );
    }
    if end < entries.len() {
        let remaining = heights.before(entries.len()) - heights.before(end);
        ui.allocate_space(vec2(width, (remaining - spacing).max(0.0)));
    }
    reuse
}

fn message(
    ui: &mut Ui,
    entry: &mut Entry,
    cache: &mut CommonMarkCache,
    raw: bool,
    hit: Option<find::Hit>,
) -> (bool, Option<Rect>) {
    let mut reuse = false;
    let mut anchor = None;
    let width = ui.available_width();
    let response = ui.push_id(Id::new((&entry.turn_id, &entry.id)), |ui| {
        ui.set_width(width);
        let amount = entry.born.map_or(1.0, |instant| reveal(ui.ctx(), instant));
        ui.multiply_opacity(amount);
        if amount >= 1.0 {
            entry.born = None;
        }
        if let Some(hit) = hit
            && !entry.label.is_empty()
        {
            anchor = Some(hit.highlight(ui, entry, !entry.summary));
        }
        if entry.user {
            ui.add_space(24.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                Frame::NONE
                    .fill(current(ui.ctx()).bubble.color())
                    .corner_radius(0)
                    .inner_margin(Margin::symmetric(13, 9))
                    .show(ui, |ui| {
                        ui.set_max_width((width * 0.82).min((width - 102.0).max(30.0)));
                        if let Some(hit) = hit {
                            anchor = Some(hit.highlight(ui, entry, false));
                        } else {
                            ui.add(Label::new(&entry.body).wrap().selectable(true));
                        }
                    });
                if tool(ui, Icon::Copy, tr("复制消息", "Copy message")).clicked() {
                    ui.ctx().copy_text(entry.body.clone());
                }
                reuse = tool(ui, Icon::Plus, tr("追加到草稿", "Append to draft")).clicked();
            });
        } else if entry.summary {
            let preview = entry
                .body
                .lines()
                .find(|line| !line.trim().is_empty())
                .unwrap_or("");
            let title = if preview.is_empty() {
                entry.label.clone()
            } else {
                format!(
                    "{}  ·  {}",
                    entry.label,
                    short(preview.trim_matches('*'), (width / 17.0).max(10.0) as usize)
                )
            };
            CollapsingHeader::new(RichText::new(title).color(muted(ui)))
                .id_salt("summary")
                .show(ui, |ui| {
                    if entry.body.is_empty() {
                        ui.weak(tr(
                            "模型尚未提供可显示的摘要。",
                            "No summary provided by the model.",
                        ));
                    } else {
                        ui.add(Label::new(&entry.body).wrap().selectable(true));
                    }
                });
        } else if !entry.label.is_empty() {
            let title = RichText::new(short(&entry.label, (width / 13.0).max(10.0) as usize))
                .monospace()
                .color(if entry.failed {
                    ui.visuals().error_fg_color
                } else {
                    muted(ui)
                });
            ui.horizontal_top(|ui| {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::hover());
                pixel::paint(
                    ui,
                    if entry.label.starts_with("文件变更")
                        || entry.label.starts_with("File changes")
                    {
                        Art::Files
                    } else {
                        Art::Flask
                    },
                    rect.center(),
                    24.0,
                    1.0 - amount,
                );
                CollapsingHeader::new(title)
                    .icon(|ui, openness, response| {
                        ui.painter().text(
                            response.rect.center(),
                            Align2::CENTER_CENTER,
                            char::from(if openness > 0.5 {
                                Icon::ChevronDown
                            } else {
                                Icon::ChevronRight
                            }),
                            FontId::new(16.0, FontFamily::Name("icons".into())),
                            muted(ui),
                        );
                    })
                    .id_salt("output")
                    .show(ui, |ui| {
                        ui.add(
                            Label::new(RichText::new(&entry.label).monospace())
                                .wrap()
                                .selectable(true),
                        );
                        ScrollArea::both().max_height(280.0).show(ui, |ui| {
                            ui.monospace(&entry.body);
                        });
                    });
            });
        } else if !entry.body.is_empty() {
            ui.add_space(9.0);
            if let Some(seconds) = entry.elapsed {
                ui.horizontal(|ui| {
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(23.0), Sense::hover());
                    pixel::paint(ui, Art::Clock, rect.center(), 23.0, 0.0);
                    let duration = if seconds >= 60 {
                        if crate::i18n::english() {
                            format!("{} min {} s", seconds / 60, seconds % 60)
                        } else {
                            format!("{} 分 {} 秒", seconds / 60, seconds % 60)
                        }
                    } else {
                        if crate::i18n::english() {
                            format!("{seconds} s")
                        } else {
                            format!("{seconds} 秒")
                        }
                    };
                    ui.label(
                        RichText::new(if crate::i18n::english() {
                            format!("Worked for {duration}")
                        } else {
                            format!("已工作 {duration}")
                        })
                        .size(14.5)
                        .color(muted(ui)),
                    );
                    ui.painter().hline(
                        ui.available_rect_before_wrap().x_range(),
                        rect.center().y,
                        line(ui),
                    );
                });
            }
            ui.add_space(6.0);
            if let Some(hit) = hit {
                // Only the active result shows source text so markers, link
                // destinations and code are all searchable at exact offsets.
                anchor = Some(hit.highlight(ui, entry, raw));
            } else if raw {
                ui.add(
                    Label::new(RichText::new(&entry.body).monospace())
                        .wrap()
                        .selectable(true),
                );
            } else {
                CommonMarkViewer::new().show(ui, cache, &entry.body);
            }
            ui.horizontal(|ui| {
                if tool(ui, Icon::Copy, crate::i18n::text("复制回复")).clicked() {
                    ui.ctx().copy_text(entry.body.clone());
                }
            });
        }
    });
    entry.size = Some((width, response.response.rect.height()));
    (reuse, anchor)
}

#[cfg(test)]
#[tokio::test]
async fn pasted_draft_grows_and_keeps_the_caret_in_view() {
    let ctx = Context::default();
    let settings = Settings::default();
    let mut app = App::new(&ctx, settings.clone(), Gateway::new(settings).unwrap());
    let render = |app: &mut App, paste: Option<String>, size: Vec2| {
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            ..Default::default()
        };
        if let Some(text) = paste {
            input.events.push(Event::Paste(text));
        }
        let _ = ctx.run(input, |ctx| app.conversation(ctx));
        ctx.data(|data| {
            data.get_temp::<(Rect, Rect)>(Id::new("draft-geometry"))
                .unwrap()
        })
    };
    let full = vec2(920.0, 740.0);
    render(&mut app, None, full);
    let (small, _) = render(&mut app, None, full);
    let welcome = ctx.data(|data| data.get_temp::<f32>(Id::new("welcome-geometry")).unwrap());
    app.settings.typography.interface = 19;
    app.transition.update(&ctx, &app.settings);
    render(&mut app, None, full);
    let larger_welcome =
        ctx.data(|data| data.get_temp::<f32>(Id::new("welcome-geometry")).unwrap());
    assert!(larger_welcome > welcome, "{welcome} -> {larger_welcome}");
    app.settings.typography.chat = 24;
    app.transition.update(&ctx, &app.settings);
    render(&mut app, None, full);
    let (larger_composer, _) = render(&mut app, None, full);
    assert!(
        larger_composer.height() > small.height(),
        "{small:?} -> {larger_composer:?}"
    );
    app.settings.typography = Default::default();
    app.transition.update(&ctx, &app.settings);
    render(&mut app, None, full);
    let (small, _) = render(&mut app, None, full);
    render(&mut app, Some("中英文 gjpqy_\n".repeat(7)), full);
    let (grown, cursor) = render(&mut app, None, full);
    assert!(
        grown.height() >= small.height() * 1.9,
        "{small:?} {grown:?}"
    );
    assert!(cursor.bottom() <= grown.bottom() + 0.5);
    render(&mut app, Some("Text 自动换行 gjpqy_ ".repeat(180)), full);
    let (long, cursor) = render(&mut app, None, full);
    assert!(long.height() > grown.height() && long.height() <= full.y * 0.4);
    assert!(
        cursor.bottom() <= long.bottom() + 0.5 && cursor.top() >= long.top() - 0.5,
        "{cursor:?} {long:?}"
    );
    app.expanded_draft = true;
    render(&mut app, None, full);
    let (expanded, _) = render(&mut app, None, full);
    assert!(expanded.height() > long.height());
    app.expanded_draft = false;
    app.settings.typography.chat = 24;
    for _ in 0..3 {
        render(&mut app, None, vec2(550.0, 510.0));
    }
    let (narrow, cursor) = render(&mut app, None, vec2(550.0, 510.0));
    assert!(
        cursor.bottom() <= narrow.bottom() + 0.5 && cursor.top() >= narrow.top() - 0.5,
        "{cursor:?} {narrow:?}"
    );
    assert!(narrow.bottom() < 455.0);
}

#[cfg(test)]
#[test]
fn long_transcript_layout() {
    bench_scroll(1000);
}

#[cfg(test)]
#[test]
fn large_transcript_layout() {
    bench_scroll(100_000);
}

#[cfg(test)]
fn bench_scroll(count: usize) {
    let ctx = Context::default();
    fonts(&ctx);
    apply(
        &ctx,
        false,
        codex_theme::ThemePack::default().light,
        Default::default(),
    );
    let mut cache = CommonMarkCache::default();
    let mut heights = Heights::default();
    let mut entries: Vec<_> = (0..count)
        .map(|index| Entry {
            id: index.to_string(),
            user: index % 2 == 0,
            body: if index % 2 == 0 {
                "看看这个项目的依赖关系".into()
            } else {
                "**测试结果**：编译通过。\n\n```rust\nfn main() {}\n```".into()
            },
            ..Default::default()
        })
        .collect();
    let mut samples = Vec::new();
    for frame in 0..121 {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 720.0))),
            ..Default::default()
        };
        let start = std::time::Instant::now();
        let output = ctx.run(input, |ctx| {
            CentralPanel::default().show(ctx, |ui| {
                ScrollArea::vertical()
                    .vertical_scroll_offset(frame as f32 * 52.0)
                    .show(ui, |ui| {
                        centered(ui, |ui| {
                            let _ = transcript(
                                ui,
                                &mut entries,
                                &mut cache,
                                false,
                                &Find::default(),
                                &mut heights,
                            );
                        });
                    });
            });
        });
        assert!(!output.shapes.is_empty());
        samples.push(start.elapsed().as_micros());
    }
    let laid_out = entries.iter().filter(|entry| entry.size.is_some()).count();
    assert!(
        (10..200).contains(&laid_out),
        "unexpected number of layouts: {laid_out}"
    );
    let initial = samples.remove(0);
    samples.sort_unstable();
    println!(
        "{count} entries, 120 scroll frames: initial {initial} us, median {} us, p95 {} us, measured {laid_out} entries",
        samples[59], samples[113]
    );
}
impl App {
    pub(super) fn model_picker(&mut self, ui: &mut Ui, include_effort: bool) {
        let display;
        let current = if self.chat.model.is_empty() {
            crate::i18n::text("默认模型")
        } else if self.chat.pool
            && let Some((provider, alias)) = self.settings.scoped_model(&self.chat.model)
        {
            display = format!("{alias} · {}", provider.name);
            &display
        } else {
            &self.chat.model
        };
        let mut selection = None;
        let new = self.chat.active.id.is_empty();
        let compact = ui.available_width() < 420.0;
        let speed = match self.chat.tier.as_deref() {
            Some(tier) if self.chat.offered_tier(true) == Some(tier) => " · Ultrafast",
            Some(tier) if self.chat.offered_tier(false) == Some(tier) => " · Fast",
            _ => "",
        };
        let picker = ui
            .pixel_menu_button(
                format!(
                    "{}{}  {}",
                    short(
                        current,
                        if compact {
                            if ui.available_width() > 193.0 { 16 } else { 11 }
                        } else if speed.is_empty() {
                            21
                        } else {
                            13
                        }
                    ),
                    if compact { "" } else { speed },
                    char::from(Icon::ChevronDown)
                ),
                |ui| {
                    ui.set_min_width(270.0);
                    ui.set_max_width(370.0);
                    ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                        for pool in [false, true] {
                            if !new && self.chat.pool != pool {
                                continue;
                            }
                            ui.weak(if pool {
                                crate::i18n::text("聚合供应商")
                            } else {
                                crate::i18n::text("Codex 配置")
                            });
                            if !pool
                                && ui
                                    .pixel_selectable_label(
                                        !self.chat.pool && self.chat.model.is_empty(),
                                        crate::i18n::text("默认模型"),
                                    )
                                    .clicked()
                            {
                                selection = Some((false, String::new()));
                                ui.close();
                            }
                            let models = if pool {
                                &self.cache_models
                            } else {
                                &self.chat.models
                            };
                            if pool && self.providers_changed() {
                                ui.colored_label(
                                    ui.visuals().warn_fg_color,
                                    tr("供应商有未保存的更改", "Unsaved provider changes"),
                                );
                            }
                            if pool && models.is_empty() {
                                ui.weak(tr(
                                    "尚无可用模型，请添加并保存供应商。",
                                    "Add and save a provider to list models.",
                                ));
                            }
                            let mut origins = std::collections::HashMap::<&str, Vec<&str>>::new();
                            if pool {
                                for provider in self.settings.active() {
                                    for (alias, _) in provider.mappings() {
                                        origins.entry(alias).or_default().push(&provider.name);
                                    }
                                }
                            }
                            for model in models {
                                let sources = origins
                                    .get(model.as_str())
                                    .map(Vec::as_slice)
                                    .unwrap_or_default();
                                let label = match sources {
                                    [] => model.clone(),
                                    [name] => {
                                        format!("{}  ·  {}", short(model, 25), short(name, 14))
                                    }
                                    names => format!(
                                        "{}  ·  {} {}",
                                        short(model, 25),
                                        names.len(),
                                        tr("家供应商", "providers")
                                    ),
                                };
                                if ui
                                    .pixel_selectable_label(
                                        self.chat.pool == pool && self.chat.model == *model,
                                        label,
                                    )
                                    .on_hover_text(format!("{model}\n{}", sources.join(" · ")))
                                    .clicked()
                                {
                                    selection = Some((pool, model.clone()));
                                    ui.close();
                                }
                                if sources.len() > 1 {
                                    ui.push_id(model, |ui| {
                                        ui.collapsing(
                                            tr("仅使用指定供应商", "Route to one provider"),
                                            |ui| {
                                                for provider in self
                                                    .settings
                                                    .active()
                                                    .filter(|p| p.mappings().any(|m| m.0 == model))
                                                {
                                                    if uuid::Uuid::try_parse(&provider.id).is_err()
                                                    {
                                                        continue;
                                                    }
                                                    let name =
                                                        format!("cpx-{}/{model}", provider.id);
                                                    if ui
                                                        .pixel_selectable_label(
                                                            self.chat.model == name,
                                                            format!(
                                                                "{} · {}",
                                                                short(&provider.name, 16),
                                                                short(model, 20)
                                                            ),
                                                        )
                                                        .on_hover_text(&name)
                                                        .clicked()
                                                    {
                                                        selection = Some((true, name));
                                                        ui.close();
                                                    }
                                                }
                                            },
                                        );
                                    });
                                }
                            }
                            ui.separator();
                        }
                    });
                    if include_effort {
                        ui.weak(crate::i18n::text("推理强度"));
                        self.effort_picker(ui);
                    } else {
                        self.speed_picker(ui);
                    }
                    if ui.pixel_button(crate::i18n::text("管理供应商")).clicked() {
                        self.page = Page::Providers;
                        ui.close();
                    }
                },
            )
            .response;
        #[cfg(feature = "ui-smoke")]
        if ui.ctx().cumulative_frame_nr() == 34
            && std::env::var("VIEW").as_deref() == Ok("model-picker")
        {
            Popup::open_id(ui.ctx(), Popup::default_response_id(&picker));
        }
        picker.on_hover_text(if self.chat.pool {
            crate::i18n::text("聚合供应商")
        } else {
            crate::i18n::text("Codex 配置")
        });
        if let Some((pool, model)) = selection {
            self.select_model(pool, model);
        }
    }

    pub(super) fn select_model(&mut self, pool: bool, model: String) {
        self.chat.effort.clear();
        self.chat.tier = None;
        self.chat.pool = pool;
        self.chat.model.clone_from(&model);
        if self.chat.active.id.is_empty() {
            if self.edit.pool == self.settings.pool {
                self.edit.pool = pool;
            }
            self.settings.pool = pool;
            self.settings.model = model;
            self.persist();
        }
    }

    fn composer(&mut self, ui: &mut Ui, available: f32) {
        let start = ui.next_widget_position().y;
        self.queue_strip(ui);
        self.goal_strip(ui);
        let mut send = self.suggestions(ui);
        let focus = ui.ctx().animate_bool(
            Id::new("focus_frame"),
            ui.memory(|memory| memory.has_focus(Id::new("draft"))),
        );
        let short_window = self.console.open || ui.ctx().content_rect().height() < 660.0;
        let frame = Frame::NONE
            .fill(surface(ui))
            .inner_margin(Margin::symmetric(14, if short_window { 8 } else { 11 }))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if !self.chat.images.is_empty() {
                    let mut remove = None;
                    ui.horizontal_wrapped(|ui| {
                        for (index, path) in self.chat.images.iter().enumerate() {
                            ui.small(short(file_name(path), 25));
                            if tool(ui, Icon::X, crate::i18n::text("移除图片")).clicked() {
                                remove = Some(index);
                            }
                        }
                    });
                    if let Some(index) = remove {
                        self.chat.images.remove(index);
                    }
                }
                let id = Id::new("draft");
                if !self.chat.turn.is_empty()
                    && !self.chat.draft.trim().is_empty()
                    && !self.chat.draft.trim_start().starts_with('/')
                    && ui.memory(|memory| memory.has_focus(id))
                    && ui.input_mut(|input| {
                        !input
                            .events
                            .iter()
                            .any(|event| matches!(event, Event::Ime(_)))
                            && input.consume_key(Modifiers::NONE, Key::Tab)
                    })
                {
                    self.chat.follow_up(true);
                }
                if ui.memory(|memory| memory.has_focus(id))
                    && !send
                    && (!self.chat.busy || !self.chat.turn.is_empty())
                    && self.chat.approvals.is_empty()
                {
                    send = ui.input_mut(|input| {
                        !input
                            .events
                            .iter()
                            .any(|event| matches!(event, Event::Ime(_)))
                            && input.consume_key(Modifiers::NONE, Key::Enter)
                    });
                }
                let font = FontId::proportional(self.settings.typography.chat.into());
                let line = ui.fonts_mut(|fonts| fonts.row_height(&font)).ceil();
                let remaining = available - (ui.next_widget_position().y - start);
                let (rows, height) = draft_limits(
                    remaining,
                    line,
                    self.settings.typography.draft_rows,
                    self.expanded_draft,
                    !self.chat.active.id.is_empty() || available < 340.0,
                );
                let mut layout = |ui: &Ui, text: &dyn TextBuffer, width: f32| {
                    let mut job = text::LayoutJob::simple(
                        text.as_str().to_owned(),
                        font.clone(),
                        ink(ui),
                        width,
                    );
                    job.sections[0].format.line_height = Some(line);
                    ui.fonts_mut(|fonts| fonts.layout_job(job))
                };
                ui.add_space(4.0);
                let previous_margin = ui.visuals().clip_rect_margin;
                ui.visuals_mut().clip_rect_margin = 0.0;
                ScrollArea::vertical()
                    .id_salt("input")
                    .animated(false)
                    .auto_shrink([false, true])
                    .min_scrolled_height(height)
                    .max_height(height)
                    .show(ui, |ui| {
                        let mut edit = TextEdit::multiline(&mut self.chat.draft)
                            .id(id)
                            .frame(false)
                            .font(font.clone())
                            .layouter(&mut layout)
                            .margin(Margin {
                                left: 3,
                                right: 10,
                                top: 0,
                                bottom: 0,
                            })
                            .desired_rows(rows)
                            .min_size(vec2(0.0, line * rows as f32))
                            .desired_width(f32::INFINITY)
                            .hint_text(
                                RichText::new(if self.chat.active.id.is_empty() {
                                    crate::i18n::text("描述任务")
                                } else {
                                    crate::i18n::text("询问后续问题")
                                })
                                .color(muted(ui)),
                            )
                            .return_key(KeyboardShortcut::new(Modifiers::SHIFT, Key::Enter))
                            .show(ui);
                        #[cfg(test)]
                        {
                            let bounds = edit.text_clip_rect.intersect(ui.clip_rect());
                            let cursor = edit
                                .galley
                                .pos_from_cursor(
                                    edit.cursor_range
                                        .map_or_else(|| edit.galley.end(), |range| range.primary),
                                )
                                .translate(edit.galley_pos.to_vec2());
                            ui.data_mut(|data| {
                                data.insert_temp(Id::new("draft-geometry"), (bounds, cursor))
                            });
                        }
                        if edit.response.changed()
                            && edit.galley.size().y > edit.text_clip_rect.height() + 0.5
                        {
                            ui.ctx().request_discard("composer grew");
                        }
                        let size = vec2(edit.text_clip_rect.width(), height);
                        let resized = ui.data_mut(|data| {
                            let old = data.get_temp::<Vec2>(id.with("viewport"));
                            data.insert_temp(id.with("viewport"), size);
                            old != Some(size)
                        });
                        if self.focus_draft {
                            edit.response.request_focus();
                            let end = edit.galley.end();
                            edit.state
                                .cursor
                                .set_char_range(Some(text::CCursorRange::one(end)));
                            edit.state.store(ui.ctx(), id);
                            ui.scroll_to_rect(
                                edit.galley
                                    .pos_from_cursor(end)
                                    .translate(edit.galley_pos.to_vec2()),
                                Some(Align::Max),
                            );
                            self.focus_draft = false;
                        } else if (resized || edit.response.changed())
                            && let Some(range) = edit.cursor_range
                        {
                            let cursor = edit
                                .galley
                                .pos_from_cursor(range.primary)
                                .translate(edit.galley_pos.to_vec2());
                            ui.scroll_to_rect(
                                cursor,
                                (range.primary == edit.galley.end()).then_some(Align::Max),
                            );
                        }
                    });
                ui.visuals_mut().clip_rect_margin = previous_margin;
                ui.add_space(if short_window { 8.0 } else { 13.0 });
                let compact = ui.available_width() < 600.0
                    || self.settings.typography.interface >= 18 && ui.available_width() < 710.0;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if tool(ui, Icon::Plus, crate::i18n::text("添加图片")).clicked()
                        && let Some(files) = rfd::FileDialog::new()
                            .add_filter(
                                crate::i18n::text("图片"),
                                &["png", "jpg", "jpeg", "webp", "gif"],
                            )
                            .pick_files()
                    {
                        self.chat
                            .images
                            .extend(files.iter().map(|path| path.display().to_string()));
                    }
                    if tool(
                        ui,
                        if self.expanded_draft {
                            Icon::ChevronsDown
                        } else {
                            Icon::ChevronsUp
                        },
                        if self.expanded_draft {
                            tr("收起输入框", "Collapse composer")
                        } else {
                            tr("展开输入框", "Expand composer")
                        },
                    )
                    .clicked()
                    {
                        self.expanded_draft = !self.expanded_draft;
                        ui.memory_mut(|memory| memory.request_focus(id));
                    }
                    ui.separator();
                    ui.visuals_mut().widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
                    ui.visuals_mut().widgets.inactive.bg_fill = Color32::TRANSPARENT;
                    if !compact {
                        let (rect, _) = ui.allocate_exact_size(Vec2::splat(21.0), Sense::hover());
                        pixel::paint(ui, Art::Shield, rect.center(), 23.0, 0.0);
                    }
                    ui.add_enabled_ui(!self.chat.busy, |ui| {
                        let name = crate::i18n::text(self.chat.access.label());
                        ui.pixel_menu_button(
                            format!("{name}  {}", char::from(Icon::ChevronDown)),
                            |ui| {
                                for value in [
                                    crate::engine::Access::ReadOnly,
                                    crate::engine::Access::Workspace,
                                    crate::engine::Access::Full,
                                ] {
                                    if ui
                                        .pixel_selectable_label(
                                            self.chat.access == value,
                                            crate::i18n::text(value.label()),
                                        )
                                        .clicked()
                                    {
                                        self.choose_access(value);
                                        ui.close();
                                    }
                                }
                            },
                        )
                        .response
                        .on_hover_text(crate::i18n::text("沙箱权限"));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let live = self.chat.busy;
                        if live
                            && !self.chat.turn.is_empty()
                            && !self.chat.draft.trim().is_empty()
                            && tool(ui, Icon::ArrowUp, tr("追加指令", "Steer turn")).clicked()
                        {
                            send = true;
                        }
                        let enabled = if live {
                            !self.chat.turn.is_empty()
                        } else {
                            self.chat.ready && !self.chat.draft.trim().is_empty()
                        };
                        let (rect, reply) =
                            ui.allocate_exact_size(Vec2::splat(33.0), Sense::click());
                        let amount =
                            ease(ui.ctx().animate_bool(reply.id, reply.hovered() && enabled));
                        let pressed = ui.ctx().animate_bool_with_time(
                            reply.id.with("press"),
                            reply.is_pointer_button_down_on(),
                            ui.style().animation_time * 0.35,
                        );
                        let center = rect.center();
                        let tone = if live {
                            ui.visuals().error_fg_color
                        } else {
                            ink(ui)
                        };
                        crate::widgets::panel(
                            ui.painter(),
                            rect.shrink(pressed.round()),
                            tone.gamma_multiply(if enabled { 1.0 } else { 0.45 }),
                            Stroke::new(1.0_f32, accent(ui).gamma_multiply(amount)),
                        );
                        ui.painter().text(
                            center,
                            Align2::CENTER_CENTER,
                            char::from(if live { Icon::Square } else { Icon::ArrowUp }),
                            FontId::new(19.0, FontFamily::Name("icons".into())),
                            ui.visuals().panel_fill,
                        );
                        if reply
                            .on_hover_text(if live {
                                crate::i18n::text("停止")
                            } else {
                                crate::i18n::text("发送")
                            })
                            .clicked()
                            && enabled
                        {
                            if live {
                                self.chat.stop();
                            } else {
                                send = true;
                            }
                        }
                        ui.add_enabled_ui(!live, |ui| {
                            if !compact {
                                ui.separator();
                                let level = slash::effort_name(&self.chat.effort);
                                ui.pixel_menu_button(
                                    format!("{level}  {}", char::from(Icon::ChevronDown)),
                                    |ui| {
                                        self.effort_picker(ui);
                                    },
                                )
                                .response
                                .on_hover_text(crate::i18n::text("推理强度"));
                                ui.separator();
                            }
                            self.model_picker(ui, compact);
                            if !compact {
                                let (chip, _) =
                                    ui.allocate_exact_size(Vec2::splat(22.0), Sense::hover());
                                pixel::paint(ui, Art::Chip, chip.center(), 22.0, 0.0);
                            }
                        });
                    });
                });
            });
        crate::widgets::panel(
            ui.painter(),
            frame.response.rect,
            Color32::TRANSPARENT,
            Stroke::new(
                1.0_f32,
                line(ui)
                    .color
                    .lerp_to_gamma(accent(ui), 0.05 + focus * 0.62),
            ),
        );
        if self.chat.busy && !self.settings.reduced_motion {
            let rect = frame.response.rect;
            let time = ui.input(|input| input.time) as f32;
            let position = (time * 0.55).fract();
            let tint = accent(ui);
            for index in 0..28 {
                let offset = index as f32 / 28.0;
                let left = rect.left() + rect.width() * (position - offset * 0.17).rem_euclid(1.0);
                ui.painter().hline(
                    left..=(left + rect.width() * 0.007).min(rect.right()),
                    rect.top(),
                    Stroke::new(1.5_f32, tint.gamma_multiply(1.0 - offset)),
                );
            }
            ui.ctx().request_repaint_after(Duration::from_millis(16));
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            if pixel::button(
                ui,
                if self.chat.pool {
                    Art::Network
                } else {
                    Art::Monitor
                },
                crate::i18n::text("供应商"),
            )
            .clicked()
            {
                self.page = Page::Providers;
            }
            if ui
                .add(
                    crate::widgets::Button::new(if self.chat.pool {
                        crate::i18n::text("聚合")
                    } else {
                        crate::i18n::text("本地")
                    })
                    .frame_when_inactive(false),
                )
                .clicked()
            {
                self.page = Page::Providers;
            }
            self.workspace_picker(ui);
            if !self.chat.entries.is_empty()
                && ui.available_width() > 175.0
                && pixel::button(
                    ui,
                    Art::Search,
                    tr("查找对话内容 · Ctrl+F", "Find in conversation · Ctrl+F"),
                )
                .clicked()
            {
                self.find.open("");
                ui.ctx().request_repaint();
            }
            if !self.settings.hide_branch
                && !self.tools.branch.is_empty()
                && ui.available_width() > 442.0
            {
                ui.separator();
                ui.label(icon(Icon::GitBranch, 17.0).color(accent(ui)));
                if ui
                    .add(
                        crate::widgets::Button::new(
                            RichText::new(short(&self.tools.branch, 18)).monospace(),
                        )
                        .frame_when_inactive(false),
                    )
                    .clicked()
                {
                    self.open_git();
                }
            }
            if ui.available_width() > 200.0 {
                ui.add_enabled_ui(!self.chat.busy, |ui| {
                    if ui
                        .pixel_selectable_label(self.chat.plan_mode, crate::i18n::text("计划模式"))
                        .clicked()
                    {
                        self.chat.plan_mode = !self.chat.plan_mode;
                    }
                });
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if self.chat.busy {
                    ui.label(
                        RichText::new(if crate::i18n::english() {
                            format!("Working for {} s", self.chat.since.elapsed().as_secs())
                        } else {
                            format!("已工作 {} 秒", self.chat.since.elapsed().as_secs())
                        })
                        .color(muted(ui))
                        .size(14.0),
                    );
                    let (rect, _) = ui.allocate_exact_size(vec2(36.0, 22.0), Sense::hover());
                    for step in 0..3 {
                        let phase = if self.settings.reduced_motion {
                            0.0
                        } else {
                            (ui.input(|input| input.time) as f32 * 7.0 - step as f32 * 0.9).sin()
                        };
                        ui.painter().rect_filled(
                            Rect::from_center_size(
                                rect.center() + vec2((step as f32 - 1.0) * 9.0, -phase * 2.3),
                                Vec2::splat(4.0),
                            ),
                            0,
                            accent(ui).gamma_multiply(0.7 + 0.3 * phase),
                        );
                    }
                } else if !self.settings.hide_usage
                    && self.chat.window > 0
                    && ui.available_width() < 200.0
                {
                    ui.small(format!(
                        "{}%",
                        self.chat.usage.saturating_mul(100) / self.chat.window
                    ))
                    .on_hover_text(format!("{} / {} tokens", self.chat.usage, self.chat.window));
                } else if !self.settings.hide_usage && self.chat.window > 0 {
                    ui.label(
                        RichText::new(format!(
                            "{} {:.1}K / {}K  ({}%)",
                            crate::i18n::text("上下文"),
                            self.chat.usage as f64 / 1000.0,
                            self.chat.window / 1000,
                            self.chat.usage.saturating_mul(100) / self.chat.window
                        ))
                        .size(14.0)
                        .color(muted(ui)),
                    );
                } else if !self.settings.hide_usage && self.chat.usage > 0 {
                    ui.small(format!("{} tokens", self.chat.usage));
                }
            });
        });
        if send && !self.chat.draft.trim().is_empty() {
            if self.chat.active.cwd.is_empty() {
                self.focus_draft = true;
            }
            self.submit_draft();
            if self.chat.busy || self.chat.draft.is_empty() {
                self.expanded_draft = false;
            }
        }
    }
}
