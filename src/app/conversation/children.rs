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

#[derive(Default)]
pub(in crate::app) struct AgentPane {
    pub(in crate::app) open: bool,
    heights: Heights,
    refresh: Option<Instant>,
    running: bool,
}

impl App {
    pub(in crate::app) fn show_agents(&mut self) {
        self.details = true;
        self.agent_pane.open = true;
        self.nav.git = false;
        self.page = Page::Chat;
    }
    pub(in crate::app) fn hide_agents(&mut self) {
        self.details = false;
        // Keep painting the same contents during the slide out. The panel
        // releases its transcript once its width reaches zero.
    }

    fn select_child(&mut self, id: &str) {
        self.show_agents();
        self.agent_pane.refresh = Some(Instant::now());
        self.agent_pane.running = self
            .chat
            .children
            .iter()
            .any(|c| c.id == id && matches!(c.status.as_str(), "active" | "running"));
        self.agent_pane.heights = Default::default();
        self.chat.read_agent(id);
    }

    // A short right rail keeps the parent transcript clear. Below the
    // minimum composer width the same entry remains in the title bar.
    pub(super) fn agent_rail(&mut self, ctx: &Context) {
        if self.chat.children.is_empty()
            || self.details
            || self.agent_pane.open
            || ctx.available_rect().width() < 510.
        {
            return;
        }
        let mut select = None;
        SidePanel::right("agent-rail")
            .exact_width(46.)
            .resizable(false)
            .show_separator_line(false)
            .frame(
                Frame::NONE
                    .fill(ctx.style().visuals.faint_bg_color)
                    .inner_margin(Margin::symmetric(5, 8)),
            )
            .show(ctx, |ui| {
                ui.painter()
                    .vline(ui.max_rect().left() - 5., ui.max_rect().y_range(), line(ui));
                let label = format!(
                    "{}  ·  {}",
                    tr("展开子代理", "Show subagents"),
                    self.chat.children.len()
                );
                let (r, head) = ui.allocate_exact_size(Vec2::splat(36.), Sense::click());
                pixel::paint(ui, Art::Network, r.center(), 23., f32::from(head.hovered()));
                if head
                    .on_hover_text(label)
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                {
                    self.show_agents();
                }
                ui.separator();
                ScrollArea::vertical()
                    .id_salt(("agent-icons", &self.chat.active.id))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for child in &self.chat.children {
                            if agent_button(ui, child, true) {
                                select = Some(child.id.clone());
                            }
                        }
                    });
            });
        if let Some(id) = select {
            self.select_child(&id);
        }
    }

    pub(super) fn agent_sidebar(&mut self, ui: &mut Ui) {
        let current = self.chat.preview_agent.clone();
        let listing = current.is_empty();
        let row = self.chat.children.iter().find(|t| t.id == current);
        let title = if listing {
            format!(
                "{}  ·  {}",
                tr("子代理", "Subagents"),
                self.chat.children.len()
            )
        } else {
            row.map(agent_name).unwrap_or(&current).to_owned()
        };
        let running = row.is_some_and(|t| matches!(t.status.as_str(), "active" | "running"));
        let mut back = false;
        let mut close = false;
        let mut refresh = false;
        ui.horizontal(|ui| {
            if !listing {
                back = tool(ui, Icon::ArrowLeft, tr("返回子代理列表", "All subagents")).clicked();
            }
            let (r, _) = ui.allocate_exact_size(Vec2::splat(25.), Sense::hover());
            pixel::paint(
                ui,
                if listing {
                    Art::Network
                } else {
                    Art::agent(&current)
                },
                r.center(),
                24.,
                0.,
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                close = tool(ui, Icon::X, tr("收起子代理", "Collapse subagents")).clicked();
                refresh = tool(ui, Icon::RefreshCw, tr("刷新", "Refresh")).clicked();
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(Label::new(RichText::new(&title).size(15.).strong()).truncate())
                        .on_hover_text(&title);
                });
            });
        });
        if close {
            self.details = false;
        }
        if back {
            self.chat.clear_agent_preview();
            self.agent_pane.running = false;
            self.agent_pane.refresh = None;
            return;
        }
        if let Some(row) = row {
            let (state, color) = agent_status(ui, row);
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::splat(8.), Sense::hover());
                ui.painter().rect_filled(r, 0, color);
                ui.colored_label(color, state);
                ui.weak(tr("只读", "Read only"));
            });
            if !row.title.is_empty() && row.title != title {
                ui.add(Label::new(RichText::new(&row.title).color(muted(ui)).size(12.)).truncate())
                    .on_hover_text(&row.title);
            }
        }
        ui.add_space(3.);
        ui.separator();
        ui.add_space(3.);
        if listing {
            self.agent_pane.running = false;
            if refresh && !self.chat.agent_pending() {
                self.chat.list_agents(true);
            }
            if self.chat.children.is_empty() {
                if self.chat.agent_pending() {
                    ui.spinner();
                } else {
                    ui.weak(tr("当前对话还没有子代理。", "No subagents in this chat."));
                }
                return;
            }
            let mut selected = None;
            ScrollArea::vertical()
                .id_salt(("agent-list", &self.chat.active.id))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for child in &self.chat.children {
                        if agent_button(ui, child, false) {
                            selected = Some(child.id.clone());
                        }
                    }
                });
            if let Some(id) = selected {
                self.select_child(&id);
            }
            return;
        }

        // Read one visible, active child at a time. Keep existing content and
        // its own scroll position until the matching reply has arrived.
        let period = Duration::from_millis(2200);
        let elapsed = self
            .agent_pane
            .refresh
            .map(|t| t.elapsed())
            .unwrap_or(period);
        // Completion can arrive before a previous read. Keep the final
        // refresh latched until the earlier snapshot has actually drained.
        self.agent_pane.running |= running;
        if self.details
            && !self.chat.agent_pending()
            && self.chat.ready
            && (refresh || running && elapsed >= period || !running && self.agent_pane.running)
        {
            self.chat.read_agent(&current);
            self.agent_pane.refresh = Some(Instant::now());
            self.agent_pane.running = running;
        }
        if self.details && running {
            let wait = self
                .agent_pane
                .refresh
                .map_or(period, |t| period.saturating_sub(t.elapsed()));
            ui.ctx()
                .request_repaint_after(wait.max(Duration::from_millis(350)));
        }
        if !self.chat.agent_error.is_empty() {
            ui.colored_label(
                ui.visuals().error_fg_color,
                short(&self.chat.agent_error, 110),
            )
            .on_hover_text(&self.chat.agent_error);
        }
        if self.chat.agent_messages.is_empty() {
            if self.chat.agent_pending() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.weak(tr("正在读取对话", "Loading conversation"));
                });
            } else if self.chat.agent_error.is_empty() {
                ui.weak(tr("等待子代理回复", "Waiting for a reply"));
            }
            return;
        }
        let key = Id::new(("agent-transcript", &self.chat.active.id, &current));
        self.agent_pane.heights.set_key(key);
        self.agent_pane.heights.read_only = true;
        ScrollArea::vertical()
            .id_salt(key)
            .stick_to_bottom(true)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_max_width(ui.available_width());
                ui.push_id(key, |ui| {
                    let _ = transcript(
                        ui,
                        &mut self.chat.agent_messages,
                        &mut self.cache,
                        false,
                        &Find::default(),
                        &mut self.agent_pane.heights,
                        &mut self.chat.media,
                    );
                });
            });
    }
}

fn agent_button(ui: &mut Ui, child: &Thread, compact: bool) -> bool {
    let (state, tint) = agent_status(ui, child);
    let name = agent_name(child);
    let has_task = !child.title.is_empty() && child.title != name;
    let size = if compact {
        Vec2::splat(36.)
    } else {
        vec2(ui.available_width(), if has_task { 66. } else { 49. })
    };
    let (r, response) = ui.allocate_exact_size(size, Sense::click());
    if !ui.is_rect_visible(r) {
        return false;
    }
    let k = ease(ui.ctx().animate_bool(
        response.id.with(&child.id),
        response.hovered() || response.has_focus(),
    ));
    let p = ui.painter();
    let fg = ink(ui);
    crate::widgets::panel(
        p,
        r.shrink(1.),
        ui.visuals()
            .faint_bg_color
            .lerp_to_gamma(tint, 0.025 + 0.10 * k),
        Stroke::new(
            1_f32,
            tint.gamma_multiply(if compact {
                0.08 + 0.48 * k
            } else {
                0.21 + 0.4 * k
            }),
        ),
    );
    let at = if compact {
        r.center()
    } else {
        r.left_center() + vec2(22., 0.)
    };
    pixel::paint(
        ui,
        Art::agent(&child.id),
        at,
        if compact { 24. } else { 27. },
        k,
    );
    p.rect_filled(
        Rect::from_center_size(at + vec2(10., 9.), Vec2::splat(8.)),
        0,
        ui.visuals().faint_bg_color,
    );
    p.rect_filled(
        Rect::from_center_size(at + vec2(10., 9.), Vec2::splat(6.)),
        0,
        tint,
    );
    if !compact {
        let y = r.center().y - if has_task { 10. } else { 0. };
        let right = p.text(
            pos2(r.right() - 12., y),
            Align2::RIGHT_CENTER,
            state,
            FontId::proportional(12.),
            tint,
        );
        let draw = |text: &str, y: f32, max: f32, font: f32, color| {
            let g = WidgetText::from(RichText::new(text).size(font)).into_galley(
                ui,
                Some(TextWrapMode::Truncate),
                max.max(8.),
                TextStyle::Body,
            );
            p.galley(pos2(r.left() + 44., y - g.size().y * 0.5), g, color);
        };
        draw(name, y, right.left() - r.left() - 53., 14., fg);
        if has_task {
            draw(&child.title, y + 21., r.width() - 56., 12., muted(ui));
        }
    }
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, name));
    response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_ui(|ui| {
            ui.set_max_width(300.);
            ui.colored_label(tint, state);
            ui.strong(name);
            if has_task {
                ui.label(&child.title);
            }
        })
        .clicked()
}
