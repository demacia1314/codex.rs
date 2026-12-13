use super::*;
use serde_json::Value;

fn block(ui: &mut Ui, text: &str) {
    Frame::NONE
        .fill(ui.visuals().panel_fill)
        .stroke(line(ui))
        .corner_radius(4)
        .inner_margin(10)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(
                Label::new(RichText::new(text).monospace().size(14.))
                    .selectable(true)
                    .wrap(),
            );
        });
}

impl App {
    pub(super) fn approval_card(&mut self, ctx: &Context, request: &Value) {
        let p = &request["params"];
        let method = request["method"].as_str().unwrap_or_default();
        let child = p["threadId"]
            .as_str()
            .filter(|v| !v.is_empty() && *v != self.chat.active.id);
        let (title, art) = match method {
            "item/commandExecution/requestApproval" => {
                (tr("执行命令", "Run command"), Art::Terminal)
            }
            "item/fileChange/requestApproval" => (tr("修改文件", "Change files"), Art::Files),
            _ => (tr("额外权限", "Extra permissions"), Art::Shield),
        };
        let decisions = p["availableDecisions"].as_array();
        let offered = |s: &str| decisions.is_none_or(|items| items.iter().any(|item| item == s));
        let deny = if !offered("decline") && offered("cancel") {
            tr("停止任务", "Cancel turn")
        } else {
            tr("拒绝", "Deny")
        };
        let mut choice = None;
        overlay(ctx, Id::new(("approval", request["id"].to_string()))).show(ctx, |ui| {
            ui.set_width(510.0_f32.min(ctx.content_rect().width() - 70.));
            let warn = if ui.visuals().dark_mode {
                Color32::from_rgb(255, 203, 88)
            } else {
                Color32::from_rgb(137, 81, 0)
            };
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::splat(30.), Sense::hover());
                pixel::paint(ui, art, r.center(), 27., 0.);
                ui.heading(title);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    Frame::NONE
                        .fill(warn.gamma_multiply(0.12))
                        .corner_radius(3)
                        .inner_margin(Margin::symmetric(8, 4))
                        .show(ui, |ui| {
                            ui.colored_label(warn, tr("等待确认", "Review required"));
                        });
                });
            });
            ui.add_space(5.);
            ui.separator();
            ScrollArea::vertical()
                .max_height((ctx.content_rect().height() * 0.57).min(440.))
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        if let Some(id) = child {
                            let name = self
                                .chat
                                .agents
                                .iter()
                                .find(|a| a.id == id)
                                .map(|a| a.agent.as_str())
                                .filter(|s| !s.is_empty())
                                .unwrap_or(id);
                            ui.colored_label(
                                warn,
                                format!("{} · {}", tr("子任务", "Subagent"), short(name, 26)),
                            )
                            .on_hover_text(id);
                        } else {
                            ui.colored_label(accent(ui), tr("当前会话", "Current chat"));
                            if let Some(mode) = self.chat.engine_access {
                                ui.weak(mode.label());
                            }
                        }
                        if let Some(cwd) = p["cwd"].as_str() {
                            ui.weak(cwd);
                        }
                    });
                    if child.is_some() {
                        ui.small(tr(
                            "子任务沿用启动时的权限。",
                            "Subagents keep the access they started with.",
                        ));
                    }
                    if let Some(reason) = p["reason"].as_str().filter(|s| !s.is_empty()) {
                        ui.add_space(4.);
                        ui.label(reason);
                    }
                    ui.add_space(4.);
                    let mut shown = false;
                    if let Some(cmd) = p["command"].as_str() {
                        block(ui, cmd);
                        shown = true;
                        ui.horizontal(|ui| {
                            if tool(ui, Icon::Copy, tr("复制命令", "Copy command")).clicked() {
                                ui.ctx().copy_text(cmd.into());
                            }
                            ui.weak(tr("仅允许本次执行", "One execution only"));
                        });
                    }
                    if method == "item/fileChange/requestApproval"
                        && let Some(entry) = self.chat.entries.iter().rev().find(|e| {
                            p["itemId"] == e.id && p["turnId"] == e.turn_id && !e.body.is_empty()
                        })
                    {
                        block(ui, &entry.body);
                        shown = true;
                    }
                    for (key, title) in [
                        ("grantRoot", tr("目录", "Folder")),
                        ("networkApprovalContext", tr("网络", "Network")),
                        ("permissions", tr("权限", "Permissions")),
                        ("additionalPermissions", tr("额外权限", "Extra permissions")),
                    ] {
                        if !p[key].is_null() {
                            ui.strong(title);
                            block(
                                ui,
                                &serde_json::to_string_pretty(&p[key]).unwrap_or_default(),
                            );
                            shown = true;
                        }
                    }
                    CollapsingHeader::new(tr("请求详情", "Request details"))
                        .default_open(!shown)
                        .show(ui, |ui| {
                            block(ui, &serde_json::to_string_pretty(p).unwrap_or_default());
                        });
                });
            ui.separator();
            ui.horizontal(|ui| {
                if self.chat.approvals.len() > 1 {
                    ui.weak(format!("1 / {}", self.chat.approvals.len()));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if offered("accept")
                        && primary(
                            ui,
                            if method == "item/permissions/requestApproval" {
                                tr("本轮允许", "Allow for turn")
                            } else {
                                tr("允许一次", "Allow once")
                            },
                        )
                        .clicked()
                    {
                        choice = Some(true);
                    }
                    if ui.pixel_button(deny).clicked() {
                        choice = Some(false);
                    }
                });
            });
        });
        if let Some(allow) = choice {
            self.chat.approve(allow);
        }
    }
}
