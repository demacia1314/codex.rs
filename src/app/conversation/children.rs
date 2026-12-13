use super::*;
use crate::chat::Outcome;

fn agent_status(ui: &Ui, agent: &Thread) -> (&'static str, Color32) {
    let state = match agent.status.as_str() {
        "active" | "running" => Outcome::Running,
        "failed" | "systemError" => Outcome::Error,
        "completed" => Outcome::Finished,
        "interrupted" => Outcome::Stopped,
        "idle" => return (tr("空闲", "Idle"), muted(ui)),
        _ => return (tr("未加载", "Unloaded"), muted(ui)),
    };
    super::super::shell::status_badge(ui, state)
}

fn agent_name(agent: &Thread) -> &str {
    if !agent.agent.is_empty() {
        &agent.agent
    } else if !agent.title.is_empty() {
        &agent.title
    } else {
        &agent.id
    }
}

impl App {
    pub(super) fn agent_strip(&mut self, ctx: &Context) {
        if self.chat.children.is_empty() {
            return;
        }
        let mut selected = None;
        let mut all = false;
        TopBottomPanel::top("subagent-strip")
            .frame(Frame::NONE.inner_margin(Margin::symmetric(12, 5)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let n = self.chat.children.len();
                    if ui
                        .pixel_button(format!("{}  {n}", tr("子代理", "Subagents")))
                        .clicked()
                    {
                        all = true;
                    }
                    ui.separator();
                    ScrollArea::horizontal()
                        .id_salt(("child-strip", &self.chat.active.id))
                        .max_height(35.)
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                for child in &self.chat.children {
                                    let (status, tint) = agent_status(ui, child);
                                    let title = short(agent_name(child), 14);
                                    let text = ui.painter().layout_no_wrap(
                                        title,
                                        FontId::proportional(13.),
                                        ink(ui),
                                    );
                                    let (rect, r) = ui.allocate_exact_size(
                                        vec2(text.size().x + 52., 29.),
                                        Sense::click(),
                                    );
                                    if !ui.is_rect_visible(rect) {
                                        continue;
                                    }
                                    let k = ease(ui.ctx().animate_bool(r.id, r.hovered()));
                                    crate::widgets::panel(
                                        ui.painter(),
                                        rect,
                                        ui.visuals()
                                            .panel_fill
                                            .lerp_to_gamma(tint, 0.055 + 0.075 * k),
                                        Stroke::new(1.0_f32, tint.gamma_multiply(0.35 + 0.45 * k)),
                                    );
                                    pixel::paint(
                                        ui,
                                        Art::agent(&child.id),
                                        rect.left_center() + vec2(15., 0.),
                                        21.,
                                        k,
                                    );
                                    ui.painter().galley(
                                        rect.left_center() + vec2(30., -text.size().y * 0.5),
                                        text,
                                        ink(ui),
                                    );
                                    ui.painter().circle_filled(
                                        rect.right_center() - vec2(10., 0.),
                                        3.5,
                                        tint,
                                    );
                                    if r.on_hover_cursor(CursorIcon::PointingHand)
                                        .on_hover_ui(|ui| {
                                            ui.colored_label(tint, status);
                                            ui.strong(agent_name(child));
                                            if !child.title.is_empty() {
                                                ui.label(&child.title);
                                            }
                                        })
                                        .clicked()
                                    {
                                        selected = Some(child.id.clone());
                                    }
                                }
                            });
                        });
                });
            });
        if all || selected.is_some() {
            self.chat.clear_agent_preview();
            self.chat.agents.clone_from(&self.chat.children);
            self.show_command("subagents");
            if let Some(id) = selected {
                self.chat.read_agent(&id);
            }
        }
    }

    pub(in crate::app) fn agent_cards(&mut self, ui: &mut Ui) -> bool {
        let mut open = None;
        let mut preview = None;
        let waiting = self.chat.waiting("thread/list");
        let mut rows: Vec<_> = self.chat.children.iter().rev().collect();
        for agent in &self.chat.agents {
            if !rows.iter().any(|a| a.id == agent.id) {
                rows.push(agent);
            }
        }
        let mut refresh = false;
        ui.horizontal(|ui| {
            ui.colored_label(
                accent(ui),
                format!("{}  {}", tr("任务", "Tasks"), rows.len()),
            );
            if waiting {
                ui.spinner();
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                refresh =
                    tool(ui, Icon::RefreshCw, tr("刷新子代理", "Refresh subagents")).clicked();
            });
        });
        if rows.is_empty() && !waiting {
            ui.weak(tr(
                "暂无子任务。输入 /subagents 和任务描述可请求分派。",
                "No subagents yet. Use /subagents followed by a task.",
            ));
        }
        for child in rows {
            let (status, tint) = agent_status(ui, child);
            let source = self
                .chat
                .agents
                .iter()
                .find(|a| a.id == child.id)
                .unwrap_or(child);
            Frame::NONE
                .inner_margin(10)
                .fill(ui.visuals().panel_fill.lerp_to_gamma(tint, 0.045))
                .corner_radius(5)
                .stroke(Stroke::new(1.0_f32, tint.gamma_multiply(0.32)))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(Vec2::splat(24.), Sense::hover());
                        pixel::paint(ui, Art::agent(&child.id), r.center(), 23., 0.);
                        ui.colored_label(tint, status);
                        ui.add(Label::new(RichText::new(agent_name(child)).strong()).truncate())
                            .on_hover_text(&child.id);
                    });
                    if !source.title.is_empty() && source.title != agent_name(child) {
                        ui.add(
                            Label::new(RichText::new(&source.title).color(muted(ui))).truncate(),
                        )
                        .on_hover_text(&source.title);
                    }
                    ui.horizontal(|ui| {
                        if primary(ui, tr("预览进度", "Preview progress")).clicked() {
                            preview = Some(child.id.clone());
                        }
                        if !self.chat.busy
                            && source.accepts_input != Some(false)
                            && !source.cwd.is_empty()
                            && ui.pixel_button(tr("打开会话", "Open chat")).clicked()
                        {
                            open = Some(source.clone());
                        }
                    });
                });
            ui.add_space(3.);
        }
        if refresh {
            self.chat.list_agents(true);
        }
        if let Some(id) = preview {
            self.chat.read_agent(&id);
        }
        if let Some(thread) = open {
            self.chat.open(thread);
            return true;
        }
        false
    }
}
