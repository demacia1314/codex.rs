use super::*;
use crate::chat::Outcome;

fn agent_status(ui: &Ui, agent: &Thread) -> (&'static str, Color32) {
    let state = match agent.status.as_str() {
        "active" | "running" => Outcome::Running,
        "failed" | "systemError" => Outcome::Error,
        "completed" => Outcome::Finished,
        "interrupted" => return (tr("已结束", "Ended"), muted(ui)),
        "idle" => return (tr("空闲", "Idle"), muted(ui)),
        _ => return (tr("未加载", "Unloaded"), muted(ui)),
    };
    super::super::shell::status_badge(ui, state)
}

fn agent_role(child: &Thread) -> &str {
    if child.agent.is_empty() {
        &child.title
    } else {
        &child.agent
    }
}

const DOCK_STEP: f32 = 34.;

fn dock_bounds(available: Rect, count: usize) -> Option<(Rect, usize)> {
    if count == 0 || available.width() < 510. || available.height() < 104. {
        return None;
    }
    // Always leave room to reach the complete list. No nested scroll area
    // competing with the main transcript for wheel input.
    let slots = count
        .min(5)
        .min(((available.height() - 36.) / DOCK_STEP) as usize);
    let limit = slots - usize::from(count > slots);
    let size = vec2(DOCK_STEP + 6., slots as f32 * DOCK_STEP + 8.);
    let origin = pos2(
        available.right() - size.x - 13.,
        (available.center().y - size.y * 0.5).round(),
    );
    Some((Rect::from_min_size(origin, size), limit))
}

// The dock, transcript and list share one avatar for each name.
pub(super) fn agent_art(index: usize) -> Art {
    Art::Agent((index % 6) as u8)
}

fn status_mark(ui: &Ui, at: Pos2, status: &str, base: Color32, tint: Color32) {
    use eframe::egui::emath::GuiRounding;
    let p = ui.painter();
    let ppp = p.pixels_per_point();
    let mark = Rect::from_center_size(at, Vec2::splat(12.)).round_to_pixels(ppp);
    p.rect_filled(mark, 3, base);
    let rows = match status {
        "completed" => [0, 1, 2, 20, 8],
        "failed" | "systemError" => [17, 10, 4, 10, 17],
        "active" | "running" => [4, 4, 21, 21, 21],
        "interrupted" => [0, 14, 14, 14, 0],
        _ => [0, 14, 10, 14, 0],
    };
    for (y, row) in rows.iter().enumerate() {
        for x in 0..5 {
            if row & (16 >> x) != 0 {
                let r = Rect::from_min_size(
                    mark.min + vec2(1. + x as f32 * 2., 1. + y as f32 * 2.),
                    Vec2::splat(2.),
                );
                p.rect_filled(r.round_to_pixels(ppp), 0, tint);
            }
        }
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
        self.reader = Default::default();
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

    // The dock lives in the transcript gutter, above the composer and inside
    // the scrollbar. A real Area keeps hit testing out of the scrolling text.
    pub(super) fn agent_dock(&mut self, ctx: &Context) -> f32 {
        if self.details || self.agent_pane.open || self.chat.children.is_empty() {
            return 0.;
        }
        let available = ctx.available_rect();
        let Some((bounds, limit)) = dock_bounds(available, self.chat.children.len()) else {
            return 0.;
        };
        let mut select = None;
        let mut show_all = false;
        let dock_id = Id::new(("agent-dock", &self.chat.active.id));
        Area::new(dock_id)
            .order(Order::Middle)
            .fixed_pos(bounds.min)
            .movable(false)
            .sense(Sense::hover())
            .constrain_to(available)
            .default_size(bounds.size())
            .fade_in(ctx.style().animation_time > 0.)
            .show(ctx, |ui| {
                ui.set_min_size(bounds.size());
                let rect = Rect::from_min_size(ui.min_rect().min, bounds.size());
                let p = ui.painter().clone();
                let base = surface(ui);
                let edge = base.lerp_to_gamma(ink(ui), 0.17);
                for (spread, alpha) in [(4., 8), (2., 18)] {
                    pixel::panel(
                        &p,
                        rect.expand(spread).translate(vec2(-1., 2.)),
                        Color32::from_black_alpha(alpha),
                        Stroke::NONE,
                    );
                }
                pixel::panel(&p, rect, base, Stroke::new(1_f32, edge));
                let tile = |i: usize| {
                    Rect::from_min_size(
                        rect.left_top() + vec2(3., 4. + i as f32 * DOCK_STEP),
                        Vec2::splat(DOCK_STEP),
                    )
                };
                for (i, child) in self.chat.children.iter().take(limit).enumerate() {
                    let r = tile(i);
                    let response = ui.interact(r, dock_id.with(&child.id), Sense::click());
                    let k = ease(ui.ctx().animate_bool(
                        response.id.with("lit"),
                        response.hovered() || response.has_focus(),
                    ));
                    let (state, tint) = agent_status(ui, child);
                    if k > 0. {
                        pixel::panel(
                            &p,
                            r.shrink(1.),
                            tint.gamma_multiply(0.14 * k),
                            Stroke::NONE,
                        );
                    }
                    let at = r.center();
                    pixel::paint(ui, agent_art(i), at, 23., k);
                    status_mark(ui, at + vec2(9., 9.), &child.status, base, tint);
                    let name = Chat::agent_alias(i);
                    response.widget_info(|| {
                        WidgetInfo::labeled(WidgetType::Button, true, format!("{name} · {state}"))
                    });
                    if response.clicked() {
                        select = Some(child.id.clone());
                    }
                    let response = response.on_hover_cursor(CursorIcon::PointingHand);
                    if response.hovered() || response.has_focus() {
                        let mut hint = Tooltip::for_widget(&response);
                        hint.popup = hint.popup.align(eframe::egui::emath::RectAlign::LEFT);
                        hint.gap(10.).show(|ui| {
                            ui.set_max_width(240.);
                            ui.horizontal(|ui| {
                                ui.strong(name.as_ref());
                                ui.colored_label(tint, state);
                            });
                            let role = agent_role(child);
                            if !role.is_empty() {
                                ui.add(Label::new(role).truncate());
                            }
                        });
                    }
                }
                let more = self.chat.children.len() - limit;
                if more > 0 {
                    let r = tile(limit);
                    let response = ui.interact(r, dock_id.with("all-agents"), Sense::click());
                    let label = format!(
                        "{} · {}",
                        tr("全部子代理", "All subagents"),
                        self.chat.children.len()
                    );
                    let text = if more > 99 {
                        "…".into()
                    } else {
                        format!("+{more}")
                    };
                    p.text(
                        r.center(),
                        Align2::CENTER_CENTER,
                        text,
                        FontId::monospace(13.),
                        if response.hovered() {
                            accent(ui)
                        } else {
                            ink(ui)
                        },
                    );
                    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, &label));
                    show_all = response
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(label)
                        .clicked();
                }
            });
        if let Some(id) = select {
            self.select_child(&id);
        } else if show_all {
            self.show_agents();
        }
        available.right() - bounds.left() + 5.
    }

    pub(super) fn agent_sidebar(&mut self, ui: &mut Ui) {
        let current = self.chat.preview_agent.clone();
        let listing = current.is_empty();
        let index = self.chat.agent_index(&current);
        let row = index.map(|i| &self.chat.children[i]);
        let title = if listing {
            format!(
                "{}  ·  {}",
                tr("子代理", "Subagents"),
                self.chat.children.len()
            )
        } else {
            index.map_or_else(|| current.clone(), |i| Chat::agent_alias(i).into_owned())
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
                    index.map_or_else(|| Art::agent(&current), agent_art)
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
                if !row.agent.is_empty() {
                    ui.add(
                        Label::new(RichText::new(&row.agent).color(muted(ui)).size(12.)).truncate(),
                    )
                    .on_hover_text(&row.agent);
                }
            });
            if !row.title.is_empty() && row.title != title && row.title != row.agent {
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
                    for (i, child) in self.chat.children.iter().enumerate() {
                        if agent_button(ui, child, i) {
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
                        (&mut self.chat.media, None),
                    );
                });
            });
    }
}

fn agent_button(ui: &mut Ui, child: &Thread, index: usize) -> bool {
    let (state, tint) = agent_status(ui, child);
    let role = agent_role(child);
    let has_task = !role.is_empty();
    let size = vec2(ui.available_width(), if has_task { 66. } else { 49. });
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
        Stroke::new(1_f32, tint.gamma_multiply(0.21 + 0.4 * k)),
    );
    let at = r.left_center() + vec2(22., 0.);
    pixel::paint(ui, agent_art(index), at, 27., k);
    let alias = Chat::agent_alias(index);
    let name = alias.as_ref();
    status_mark(
        ui,
        at + vec2(10., 9.),
        &child.status,
        ui.visuals().faint_bg_color,
        tint,
    );
    {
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
            draw(role, y + 21., r.width() - 56., 12., muted(ui));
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
                ui.label(role);
            }
            if !child.title.is_empty() && child.title != role {
                ui.label(&child.title);
            }
        })
        .clicked()
}

#[cfg(test)]
mod dock_tests {
    use super::*;
    use crate::engine::Engine;

    #[test]
    fn dock_reserves_overflow_and_skips_the_narrowest_transcripts() {
        for (w, h) in [(490., 300.), (900., 72.)] {
            assert!(dock_bounds(Rect::from_min_size(Pos2::ZERO, vec2(w, h)), 5).is_none());
        }
        for h in [104., 150., 720.] {
            let area = Rect::from_min_size(pos2(300., 40.), vec2(700., h));
            assert!(dock_bounds(area, 0).is_none());
            for count in [1, 2, 3, 4, 5, 6, 101] {
                let (r, visible) = dock_bounds(area, count).unwrap();
                assert!(area.contains_rect(r) && area.right() - r.right() >= 12.);
                let slots = visible + usize::from(visible < count);
                assert!((1..=5).contains(&slots));
                assert_eq!(r.height(), DOCK_STEP * slots as f32 + 8.);
            }
        }
    }

    #[tokio::test]
    async fn dock_opens_a_child_without_switching_the_parent_or_resizing_the_panel() {
        let ctx = Context::default();
        let settings = Settings::default();
        let mut app = App::new(
            &ctx,
            settings.clone(),
            Gateway::new(settings.clone()).unwrap(),
        );
        let (engine, _wire) = Engine::test_channel();
        app.chat = Chat::with_engine(engine, &settings);
        app.chat.ready = true;
        app.chat.active.id = "parent".into();
        app.chat.draft = "parent text".into();
        app.chat.observe_agent("child", "test", "", "started", true);
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(900., 480.));
        let at = dock_bounds(screen, 1).unwrap().0.center();
        for click in [None, None, Some(true), Some(false)] {
            let mut input = RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            };
            if let Some(pressed) = click {
                input.events = vec![
                    Event::PointerMoved(at),
                    Event::PointerButton {
                        pos: at,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ];
            }
            let _ = ctx.run(input, |ctx| {
                let before = ctx.available_rect();
                app.agent_dock(ctx);
                assert_eq!(ctx.available_rect(), before);
                CentralPanel::default().show(ctx, |_| {});
            });
        }
        assert!(app.details && app.agent_pane.open);
        assert_eq!(app.chat.preview_agent, "child");
        assert_eq!(app.chat.active.id, "parent");
        assert_eq!(app.chat.draft, "parent text");
    }
}
