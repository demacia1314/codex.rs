use super::*;
use crate::chat::Outcome;
use serde_json::json;

pub(super) struct Task {
    since: Instant,
    index: Option<usize>,
    pub state: Outcome,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Action {
    Open,
    Pin,
    Fork,
    ToggleFork,
    Rename,
    Archive,
    Delete,
    Select,
}
pub(in crate::app) struct Manage {
    thread: Thread,
    action: Action,
    name: String,
    focus: bool,
    batch: Vec<Thread>,
}

impl Navigation {
    pub(in crate::app) fn forget(&mut self, id: &str) {
        if let Some(items) = &mut self.selection {
            items.remove(id);
        }
        self.collapsed_forks.remove(id);
        self.history.retain(|s| s.id != id);
        self.forward.retain(|s| s.id != id);
    }
}

const DELETE_DURATION: f32 = 0.44;

fn smootherstep(t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    x * x * x * (x * (x * 6.0 - 15.0) + 10.0)
}

impl VanishingRow {
    fn progress(&self) -> f32 {
        let elapsed = self.started.elapsed();
        if elapsed < self.delay {
            return 0.0;
        }
        ((elapsed - self.delay).as_secs_f32() / DELETE_DURATION).clamp(0.0, 1.0)
    }

    fn finished(&self) -> bool {
        self.started.elapsed() >= self.delay + Duration::from_secs_f32(DELETE_DURATION)
    }

    pub(super) fn slot_height(&self) -> f32 {
        let t = self.progress();
        let collapse = ((t - 0.36) / 0.64).clamp(0.0, 1.0);
        33.0 * (1.0 - smootherstep(collapse))
    }
}

fn cyber_box(p: &Painter, rect: Rect, fill: Color32, stroke: Stroke) {
    use eframe::egui::emath::GuiRounding;
    let rect = rect.round_to_pixels(p.pixels_per_point());
    if !rect.is_positive() {
        return;
    }
    p.add(epaint::RectShape::new(
        rect,
        CornerRadius::ZERO,
        fill,
        stroke,
        StrokeKind::Inside,
    ));
}

pub(super) fn paint_vanishing_row(ui: &Ui, r: Rect, g: &VanishingRow) {
    if !r.is_positive() || !ui.is_rect_visible(r) {
        return;
    }
    let t = g.progress();
    let p = ui.painter();
    let neon = accent(ui);
    let coral = ui.visuals().error_fg_color;
    let fg = ink(ui);
    let bg = ui.visuals().selection.bg_fill;

    // Stage 1 (0..0.58): luminous cyber scanline sweeps cleanly from left to right.
    let v = (t / 0.58).clamp(0.0, 1.0);
    let sweep = 1.0 - (1.0 - v).powi(3);
    let laser_x = r.left() + r.width() * sweep;

    // Remaining ghost card right of the scanline, fading smoothly as it is swept away.
    if r.right() - laser_x > 1.5 && v < 0.99 {
        let rem = Rect::from_min_max(pos2(laser_x, r.top()), r.max);
        let alpha = (1.0 - v).powf(0.85);
        cyber_box(
            p,
            rem,
            bg.lerp_to_gamma(coral, 0.14).gamma_multiply(0.55 * alpha),
            Stroke::new(1.0_f32, coral.gamma_multiply(0.32 * alpha)),
        );
        if rem.height() > 14.0 && !g.title.is_empty() {
            let clip = p.with_clip_rect(ui.clip_rect().intersect(rem.shrink2(vec2(2.0, 0.0))));
            let galley = p.layout_no_wrap(
                g.title.clone(),
                FontId::proportional(13.0),
                fg.gamma_multiply(0.65 * alpha),
            );
            clip.galley(
                pos2(r.left() + 34.0, r.center().y - galley.size().y * 0.5),
                galley,
                fg.gamma_multiply(0.65 * alpha),
            );
        }
    }

    // Crisp luminous scanline beam + trailing glow during sweep.
    if v > 0.0 && v < 0.97 && r.height() > 2.0 {
        let beam_alpha = (1.0 - (v - 0.65).max(0.0) / 0.32).clamp(0.0, 1.0);
        let beam_color = neon.lerp_to_gamma(coral, v * 0.72);
        let glow_w = 14.0_f32.min((laser_x - r.left()).max(2.0));
        p.rect_filled(
            Rect::from_min_max(pos2(laser_x - glow_w, r.top()), pos2(laser_x, r.bottom())),
            0,
            beam_color.gamma_multiply(0.16 * beam_alpha),
        );
        p.rect_filled(
            Rect::from_min_max(
                pos2(laser_x - 1.5, r.top()),
                pos2(laser_x + 0.5, r.bottom()),
            ),
            0,
            beam_color.gamma_multiply(0.9 * beam_alpha),
        );
    }

    // Floating cyber-pixel motes released precisely as the scanline passes each mote's X.
    let mut state = g.seed ^ 0x9E37_79B9_7F4A_7C15;
    let mut next_unit = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state & 0xFFFF) as f32 / 65535.0
    };
    for i in 0..22 {
        let trigger = (i as f32 + 0.35 + next_unit() * 0.5) / 22.5;
        let ry = next_unit();
        let drift_scale = 0.6 + next_unit() * 0.9;
        let rise_scale = 0.4 + next_unit() * 1.1;
        let phase = next_unit() * std::f32::consts::TAU;
        let base_sz = if i % 3 == 0 { 3.0 } else { 2.0 };
        if sweep < trigger {
            continue;
        }
        // Invert cubic ease-out to find the exact time t when sweep crossed `trigger`.
        let spawn_t = 0.58 * (1.0 - (1.0 - trigger.min(0.999)).cbrt());
        let life = (1.0 - spawn_t).max(0.26);
        let u = ((t - spawn_t) / life).clamp(0.0, 1.0);
        if u >= 1.0 {
            continue;
        }
        let ease_x = 1.0 - (1.0 - u).powi(3);
        let ease_y = 1.0 - (1.0 - u).powi(2);
        let fade = (1.0 - u).powi(2);
        let x0 = r.left() + r.width() * trigger;
        let y0 = r.top() + 3.0 + ry * (r.height() - 6.0).max(2.0);
        let dx = ease_x * (10.0 + 14.0 * drift_scale);
        let dy = -ease_y * (6.0 + 10.0 * rise_scale) + (u * 5.2 + phase).sin() * 2.2;
        let sz = (base_sz * (1.0 - 0.55 * u)).max(1.25);
        let tone = match i % 4 {
            0 => neon,
            1 | 2 => coral,
            _ => fg.gamma_multiply(0.75),
        };
        p.rect_filled(
            Rect::from_center_size(pos2(x0 + dx, y0 + dy), Vec2::splat(sz)),
            0,
            tone.gamma_multiply(0.88 * fade),
        );
    }

    // Stage 2 (0.36..1.0): silky center-converging hairline shimmer as slot glides shut.
    if t > 0.36 && t < 0.96 {
        let c = ((t - 0.36) / 0.60).clamp(0.0, 1.0);
        let span = r.width() * (1.0 - smootherstep(c)) * 0.5;
        let line_color = neon
            .lerp_to_gamma(coral, 0.45)
            .gamma_multiply((1.0 - c) * 0.48);
        p.hline(
            r.center().x - span..=r.center().x + span,
            r.center().y,
            Stroke::new(1.0_f32, line_color),
        );
    }
}

fn symbol(ui: &Ui, at: Pos2, icon: Icon, color: Color32) {
    ui.painter().text(
        at,
        Align2::CENTER_CENTER,
        char::from(icon),
        FontId::new(16., FontFamily::Name("icons".into())),
        color,
    );
}
pub(in crate::app) fn item(ui: &mut Ui, icon: Icon, title: &str, key: &str, danger: bool) -> bool {
    let (r, res) =
        ui.allocate_exact_size(vec2(ui.available_width().max(210.), 31.), Sense::click());
    let color = if danger {
        ui.visuals().error_fg_color
    } else {
        ink(ui)
    };
    let hot = ui.ctx().animate_bool(
        res.id.with("action-hover"),
        res.hovered() || res.has_focus(),
    );
    let accent = if danger { color } else { accent(ui) };
    if hot > 0. {
        crate::widgets::panel(
            ui.painter(),
            r,
            accent.gamma_multiply(0.12 * hot),
            Stroke::new(1.0_f32, accent.gamma_multiply(hot * 0.44)),
        );
    }
    let pos = r.left_center() + vec2(16., 0.);
    let art = match icon {
        Icon::Pin => Some(Art::Star),
        Icon::Pencil => Some(Art::Write),
        Icon::GitBranch => Some(Art::Network),
        Icon::Copy => Some(Art::Files),
        Icon::FolderOpen => Some(Art::Folder),
        Icon::Monitor => Some(Art::Monitor),
        _ => None,
    };
    if let Some(art) = art {
        pixel::paint(ui, art, pos, 18., hot);
    } else {
        symbol(ui, pos, icon, if danger { color } else { muted(ui) });
    }
    ui.painter().text(
        r.left_center() + vec2(34., 0.),
        Align2::LEFT_CENTER,
        title,
        FontId::proportional(14.),
        color,
    );
    ui.painter().text(
        r.right_center() - vec2(10., 0.),
        Align2::RIGHT_CENTER,
        key,
        FontId::proportional(12.),
        muted(ui),
    );
    if res.on_hover_cursor(CursorIcon::PointingHand).clicked() {
        ui.close();
        true
    } else {
        false
    }
}
pub(super) fn menu(ui: &mut Ui, thread: &Thread, pinned: bool, locked: bool) -> Option<Action> {
    ui.set_width(248.);
    ui.spacing_mut().item_spacing.y = 1.;
    let mut selected = None;
    ui.horizontal(|ui| {
        ui.add_space(7.);
        let time = age(thread.updated);
        let time_width = ui
            .painter()
            .layout_no_wrap(
                time.clone(),
                TextStyle::Small.resolve(ui.style()),
                muted(ui),
            )
            .size()
            .x;
        let w = (ui.available_width() - time_width - 18.).max(36.);
        ui.add_sized(
            vec2(w, 22.),
            Label::new(RichText::new(&thread.title).strong().size(14.)).truncate(),
        )
        .on_hover_text(&thread.title);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_space(6.);
            ui.small(time);
        });
    });
    ui.separator();
    if item(
        ui,
        Icon::Pin,
        if pinned {
            tr("取消置顶", "Unpin")
        } else {
            tr("置顶会话", "Pin conversation")
        },
        "",
        false,
    ) {
        selected = Some(Action::Pin)
    }
    if item(ui, Icon::Pencil, tr("重命名", "Rename"), "", false) {
        selected = Some(Action::Rename)
    }
    if item(
        ui,
        Icon::GitBranch,
        tr("创建分支", "Fork conversation"),
        if crate::i18n::english() { "" } else { "Fork" },
        false,
    ) {
        selected = Some(Action::Fork)
    }
    ui.separator();
    if item(
        ui,
        Icon::Copy,
        tr("复制会话 ID", "Copy conversation ID"),
        "",
        false,
    ) {
        ui.ctx().copy_text(thread.id.clone())
    }
    if item(
        ui,
        Icon::Folder,
        tr("复制目录", "Copy directory"),
        "",
        false,
    ) {
        ui.ctx().copy_text(thread.cwd.clone())
    }
    ui.separator();
    if item(
        ui,
        Icon::Trash2,
        tr("批量删除…", "Delete multiple…"),
        "",
        false,
    ) {
        selected = Some(Action::Select);
    }
    ui.add_enabled_ui(!locked, |ui| {
        if item(ui, Icon::Archive, tr("归档", "Archive"), "", false) {
            selected = Some(Action::Archive)
        }
        if item(
            ui,
            Icon::Trash2,
            tr("永久删除…", "Delete permanently…"),
            "Del",
            true,
        ) {
            selected = Some(Action::Delete)
        }
    })
    .response
    .on_disabled_hover_text(tr(
        "请等待这个会话结束",
        "Wait for this conversation to finish",
    ));
    selected
}
pub(super) fn history_row(
    ui: &mut Ui,
    chat: &Chat,
    thread: &Thread,
    pinned: bool,
    branch_meta: (bool, Option<(usize, bool)>),
    slot_meta: (&str, usize, usize),
    selection: Option<&HashMap<String, Thread>>,
) -> Option<Action> {
    let (is_fork, fork_group) = branch_meta;
    let (cwd_key, depth, row_idx) = slot_meta;
    ui.push_id((&thread.id, &thread.draft_key), |ui| {
        if thread.ephemeral || thread.id.is_empty() {
            let label = if thread.ephemeral {
                tr("临时", "Temporary")
            } else {
                tr("草稿", "Draft")
            };
            let selected =
                !thread.draft_key.is_empty() && chat.active.draft_key == thread.draft_key;
            let res = row(
                ui,
                Art::Write,
                &thread.title,
                selected,
                Some((thread.updated, Some((label, accent(ui))), true, 0.0)),
            );
            if !chat.running(&thread.id) {
                let mut close = false;
                res.context_menu(|ui| {
                    close = item(
                        ui,
                        Icon::Trash2,
                        if thread.ephemeral {
                            tr("清除临时对话", "Clear temporary chat")
                        } else {
                            tr("删除草稿", "Delete draft")
                        },
                        "",
                        true,
                    );
                });
                if close {
                    return Some(Action::Delete);
                }
            }
            return res.navigated().then_some(Action::Open);
        }
        let locked = chat.running(&thread.id) || chat.managing(&thread.id);
        if let Some(items) = selection {
            let checked = items.contains_key(&thread.id);
            let (r, res) = ui.allocate_exact_size(
                vec2(ui.available_width(), 31.),
                if locked {
                    Sense::hover()
                } else {
                    Sense::click()
                },
            );
            if ui.is_rect_visible(r) {
                ui.data_mut(|d| {
                    d.insert_temp(
                        Id::new(("delete-rect", &thread.id)),
                        RowMeta {
                            rect: r,
                            cwd_key: cwd_key.to_owned(),
                            title: thread.title.clone(),
                            depth,
                            index: row_idx,
                            seen: Instant::now(),
                        },
                    );
                });
                let hover = ui.ctx().animate_bool_with_time(
                    res.id.with("sel-hover"),
                    !locked && res.hovered(),
                    ui.style().animation_time * 0.55,
                );
                let sel = ui.ctx().animate_bool_with_time(
                    res.id.with("sel-on"),
                    checked,
                    ui.style().animation_time * 0.65,
                );
                let danger = ui.visuals().error_fg_color;
                let p = ui.painter();
                let bg = if sel > 0.01 {
                    danger.gamma_multiply(0.11 * sel + 0.04 * hover)
                } else if hover > 0.01 {
                    ink(ui).gamma_multiply(0.055 * hover)
                } else {
                    Color32::TRANSPARENT
                };
                let stroke = if sel > 0.01 {
                    Stroke::new(1.0_f32, danger.gamma_multiply(0.45 * sel))
                } else if hover > 0.01 {
                    Stroke::new(1.0_f32, muted(ui).gamma_multiply(0.28 * hover))
                } else {
                    Stroke::NONE
                };
                if bg != Color32::TRANSPARENT || stroke != Stroke::NONE {
                    cyber_box(p, r.shrink2(vec2(0., 1.)), bg, stroke);
                }
                if sel > 0.01 {
                    p.rect_filled(
                        Rect::from_min_size(
                            r.left_top() + vec2(1., 2.),
                            vec2(2., (r.height() - 4.).max(0.) * sel),
                        ),
                        0,
                        danger.gamma_multiply(sel),
                    );
                }
                let box_center = r.left_center() + vec2(15., 0.);
                let check_rect = Rect::from_center_size(box_center, Vec2::splat(15.));
                if locked {
                    p.circle_stroke(
                        box_center,
                        4.5,
                        Stroke::new(1.25_f32, muted(ui).gamma_multiply(0.55)),
                    );
                } else {
                    let box_fill = ui.visuals().extreme_bg_color.lerp_to_gamma(danger, sel);
                    let box_edge = muted(ui)
                        .gamma_multiply(0.55)
                        .lerp_to_gamma(accent(ui), hover * (1. - sel))
                        .lerp_to_gamma(danger, sel);
                    cyber_box(p, check_rect, box_fill, Stroke::new(1.0_f32, box_edge));
                    if sel > 0.05 {
                        let mark = Color32::WHITE.gamma_multiply(sel);
                        let stroke = Stroke::new(1.7_f32, mark);
                        let p1 = box_center + vec2(-3.5, 0.2);
                        let p2 = box_center + vec2(-0.8, 2.8);
                        let p3 = box_center + vec2(3.8, -2.6);
                        p.line_segment([p1, p2], stroke);
                        p.line_segment([p2, p3], stroke);
                    }
                }
                let clock = chrono::DateTime::from_timestamp(thread.updated, 0)
                    .map(|date| {
                        date.with_timezone(&chrono::Local)
                            .format("%H:%M")
                            .to_string()
                    })
                    .unwrap_or_default();
                let time_bounds = p.text(
                    r.right_center() - vec2(7.0, 0.0),
                    Align2::RIGHT_CENTER,
                    clock,
                    FontId::proportional(11.5),
                    muted(ui).gamma_multiply(if locked { 0.45 } else { 0.78 }),
                );
                let title_start = r.left() + 30.0;
                let title_w = (time_bounds.left() - title_start - 8.0).max(1.0);
                let title_color = if locked {
                    muted(ui).gamma_multiply(0.55)
                } else if checked {
                    ink(ui)
                } else {
                    ink(ui).gamma_multiply(0.88 + 0.12 * hover)
                };
                let galley = WidgetText::from(RichText::new(&thread.title).size(13.0)).into_galley(
                    ui,
                    Some(TextWrapMode::Truncate),
                    title_w,
                    TextStyle::Body,
                );
                p.galley(
                    pos2(title_start, r.center().y - galley.size().y * 0.5),
                    galley,
                    title_color,
                );
            }
            let res = if locked {
                res.on_hover_text(tr(
                    "运行中的会话暂不可删除",
                    "Running conversations cannot be deleted",
                ))
            } else {
                res.on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(&thread.title)
            };
            return (!locked && res.clicked()).then_some(Action::Select);
        }
        let art = if pinned {
            Art::Star
        } else if is_fork {
            Art::Fork
        } else {
            thread_art(&thread.title)
        };
        let badge = chat
            .outcome(&thread.id)
            .map(|state| thread_badge(ui, state, chat.thread_phase(&thread.id)));
        let fork_pill_text = fork_group
            .map(|(count, collapsed)| format!("{} {count}", if collapsed { "▸" } else { "▾" }));
        let fork_pill_w = fork_pill_text.as_ref().map_or(0.0, |text| {
            ui.painter()
                .layout_no_wrap(text.clone(), FontId::proportional(11.0), muted(ui))
                .size()
                .x
                + 14.0
        });
        let res = row(
            ui,
            art,
            &thread.title,
            chat.active.id == thread.id,
            Some((thread.updated, badge, locked, fork_pill_w)),
        );
        if !ui.is_rect_visible(res.rect) {
            return None;
        }
        ui.data_mut(|d| {
            d.insert_temp(
                Id::new(("delete-rect", &thread.id)),
                RowMeta {
                    rect: res.rect,
                    cwd_key: cwd_key.to_owned(),
                    title: thread.title.clone(),
                    depth,
                    index: row_idx,
                    seen: Instant::now(),
                },
            );
        });
        if chat
            .loading
            .as_ref()
            .is_some_and(|(_, t)| t.id == thread.id)
        {
            ui.painter().rect_filled(
                Rect::from_min_size(res.rect.left_top(), vec2(2., res.rect.height())),
                1,
                accent(ui),
            );
        }
        let mut choice = None;
        let hover = ui.rect_contains_pointer(res.rect);
        let mut trailing_left = res.rect.right() - if locked { 0. } else { 30. };
        if let (Some((count, collapsed)), Some(pill_text)) = (fork_group, fork_pill_text) {
            let right_anchor = if hover && !locked {
                res.rect.right() - 34.
            } else if badge.is_some() {
                res.rect.right() - 78.
            } else {
                res.rect.right() - 45.
            };
            let pill_rect = Rect::from_min_max(
                pos2(
                    (right_anchor - fork_pill_w + 4.).max(res.rect.left() + 40.),
                    res.rect.center().y - 9.,
                ),
                pos2(right_anchor, res.rect.center().y + 9.),
            );
            if pill_rect.width() >= 22.0 && pill_rect.left() > res.rect.left() + 56.0 {
                let toggle = ui.interact(pill_rect, res.id.with("fork-fold"), Sense::click());
                let lit = collapsed || toggle.hovered();
                let tone = if lit { accent(ui) } else { muted(ui) };
                cyber_box(
                    ui.painter(),
                    pill_rect,
                    tone.gamma_multiply(if collapsed {
                        0.15
                    } else if toggle.hovered() {
                        0.14
                    } else {
                        0.07
                    }),
                    Stroke::new(1.0_f32, tone.gamma_multiply(if lit { 0.52 } else { 0.28 })),
                );
                ui.painter().text(
                    pill_rect.center(),
                    Align2::CENTER_CENTER,
                    pill_text,
                    FontId::proportional(11.0),
                    tone,
                );
                trailing_left = trailing_left.min(pill_rect.left() - 2.0);
                let tip = if collapsed {
                    format!("{} ({count})", tr("展开分支", "Expand forks"))
                } else {
                    format!("{} ({count})", tr("收起分支", "Collapse forks"))
                };
                if toggle
                    .on_hover_text(tip)
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                {
                    choice = Some(Action::ToggleFork);
                }
            }
        }
        if hover && !locked {
            let r =
                Rect::from_center_size(res.rect.right_center() - vec2(17., 0.), Vec2::splat(26.));
            let trash = ui.interact(r, res.id.with("delete"), Sense::click());
            symbol(
                ui,
                r.center(),
                Icon::Trash2,
                if trash.hovered() {
                    ui.visuals().error_fg_color
                } else {
                    muted(ui)
                },
            );
            if trash
                .on_hover_text(tr("删除会话 · Del", "Delete conversation · Del"))
                .clicked()
                || ((!ui.ctx().wants_keyboard_input()
                    || (chat.draft.is_empty() && ui.memory(|m| m.has_focus(Id::new("draft")))))
                    && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Delete)))
            {
                choice = Some(Action::Delete)
            }
        }
        // Reserve the trailing delete & fork-toggle hit boxes even when the pointer has
        // already moved away by the end of this frame.
        if res.navigated_left_of(trailing_left) && choice.is_none() {
            choice = Some(Action::Open)
        }
        res.context_menu(|ui| {
            choice = menu(ui, thread, pinned, locked).or(choice);
        });
        if res.hovered() {
            res.on_hover_text(format!(
                "{}{}\n{} · {}\n{}",
                thread.title,
                if thread.preview.is_empty() || thread.preview == thread.title {
                    String::new()
                } else {
                    format!("\n{}", thread.preview)
                },
                file_name(&thread.cwd),
                age(thread.updated),
                thread.id
            ));
        }
        choice
    })
    .inner
}

impl App {
    #[cfg(feature = "ui-smoke")]
    pub(in crate::app) fn menu_preview(&self, ctx: &Context) {
        if let Some(thread) = self.chat.history.first() {
            Area::new(Id::new("menu-preview"))
                .order(Order::Foreground)
                .fixed_pos(pos2(152., 230.))
                .show(ctx, |ui| {
                    Frame::popup(ui.style()).show(ui, |ui| {
                        menu(ui, thread, false, false);
                    });
                });
        }
    }
    pub(in crate::app) fn reset_view(&mut self) {
        self.page = Page::Chat;
        self.reset_document();
        self.extensions_ui = Default::default();
    }
    pub(in crate::app) fn reset_document(&mut self) {
        // A read can finish while the user is looking at another page.
        // Reset only document data. Do not change pages or steal focus.
        self.expanded_draft = false;
        self.focus_draft = self.page == Page::Chat;
        if self.focus_draft {
            self.entered = Instant::now();
        }
        self.reader = Default::default();
        self.details = false;
        self.agent_pane = Default::default();
        self.find = Default::default();
        self.heights = Default::default();
        self.ctx
            .data_mut(|d| d.remove::<eframe::egui::text_edit::TextEditState>(Id::new("draft")));
        // Navigation and replies are applied before the transcript is built.
        // Its own size checks request a second pass only when necessary.
    }
    // Header count, default panel height and rendered rows must agree. A
    // mobile read can be busy without running a turn, and a parked document
    // can still exist after its completion has been acknowledged.
    pub(super) fn task_rows(&self) -> Vec<Task> {
        let c = &self.chat;
        let mut rows = Vec::new();
        let mut push = |index, since, id: &str, review: bool, busy: bool| {
            // Use the same outcome as the project tree. A fresh local draft
            // may be running before the engine has assigned a thread ID.
            let state = if !id.is_empty() {
                c.outcome(id)
            } else if review {
                Some(Outcome::Review)
            } else if busy {
                Some(Outcome::Running)
            } else {
                None
            };
            if let Some(state) = state {
                rows.push(Task {
                    since,
                    index,
                    state,
                });
            }
        };
        for (index, s) in c.background.iter().enumerate() {
            let review = !s.approvals.is_empty();
            if review || !s.turn.is_empty() || !s.link_loading && (!s.cached || s.tracked) {
                push(
                    Some(index),
                    s.since,
                    &s.active.id,
                    review,
                    s.busy || !s.turn.is_empty(),
                );
            }
        }
        let review = !c.approvals.is_empty();
        if review || !c.turn.is_empty() || !c.link_loading && c.tracked {
            push(
                None,
                c.since,
                &c.active.id,
                review,
                c.busy || !c.turn.is_empty(),
            );
        }
        rows.sort_unstable_by_key(|r| std::cmp::Reverse(r.since));
        rows
    }
    pub(super) fn background_rows(&mut self, ui: &mut Ui, rows: Vec<Task>) {
        if rows.is_empty() {
            ui.horizontal_centered_height(31., |ui| {
                ui.add_space(8.);
                ui.weak(tr("暂无运行中的任务", "No active tasks"));
            });
            return;
        }
        let mut chosen = None;
        for Task { index, state, .. } in rows {
            let current = index.is_none();
            let thread = index.map_or(&self.chat.active, |i| &self.chat.background[i].active);
            let phase = index.map_or_else(
                || self.chat.phase().map(|(p, _)| p),
                |i| self.chat.background[i].phase(),
            );
            let (status, color) = thread_badge(ui, state, phase);
            let label = status;
            let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 31.), Sense::click());
            ui.painter().rect_filled(
                rect,
                5,
                color.gamma_multiply(if r.hovered() {
                    0.18
                } else if current {
                    0.12
                } else {
                    0.07
                }),
            );
            ui.painter()
                .circle_filled(rect.left_center() + vec2(10., 0.), 3., color);
            let edge = ui.painter().text(
                rect.right_center() - vec2(6., 0.),
                Align2::RIGHT_CENTER,
                label,
                FontId::proportional(12.),
                color,
            );
            let title = &thread.title;
            let galley = WidgetText::from(title.as_str()).into_galley(
                ui,
                Some(TextWrapMode::Truncate),
                (edge.left() - rect.left() - 26.).max(1.),
                TextStyle::Body,
            );
            ui.painter().galley(
                rect.left_center() + vec2(20., -galley.size().y * 0.5),
                galley,
                ink(ui),
            );
            let locate = tr("打开并在项目中定位", "Open and reveal in project");
            if r.on_hover_text(format!("{title}\n{status} · {}\n{locate}", thread.cwd))
                .on_hover_cursor(CursorIcon::PointingHand)
                .navigated()
            {
                chosen = Some(index);
            }
        }
        if let Some(index) = chosen {
            self.reveal_task(index);
        }
    }
    fn reveal_task(&mut self, index: Option<usize>) {
        if let Some(i) = index {
            if i >= self.chat.background.len()
                || self.chat.managing(&self.chat.background[i].active.id)
            {
                return;
            }
            self.nav.history.push(self.chat.active.clone());
            self.nav.forward.clear();
            self.chat.activate(i);
            self.reset_view();
        } else {
            self.chat.cancel_navigation();
            self.page = Page::Chat;
        }
        if self.nav.searching {
            self.nav.searching = false;
            self.focus_search = false;
            self.search.clear();
            self.chat.invalidate_search();
        }
        if !self.chat.active.id.is_empty() && !self.chat.temporary && !self.chat.link_loading {
            self.chat.index_current();
            self.nav.reveal = Some((self.chat.active.id.clone(), Instant::now()));
        }
        self.ctx.request_repaint();
    }
    pub(super) fn avatar(&mut self, ui: &mut Ui) {
        let logged = !self.chat.account.is_empty() || self.chat.external_auth.active().is_some();
        let res = pixel::icon_button(ui, Art::Avatar);
        let force =
            cfg!(feature = "ui-smoke") && std::env::var("VIEW").as_deref() == Ok("account-card");
        let card_clicked = crate::app::quota::hover_card(&res, 278., force, |ui| {
            self.chat.sync_quota(false, false);
            crate::app::quota::account_card(ui, &self.chat, logged)
        });
        if logged {
            ui.painter()
                .circle_filled(res.rect.right_bottom() - vec2(3., 3.), 3., accent(ui));
        }
        if !res.clicked() && !card_clicked {
            return;
        }
        if logged {
            self.page = Page::Account;
        } else if let Some(login) = &self.chat.login {
            if login.code.is_some() {
                self.page = Page::Account;
            }
            ui.ctx().open_url(OpenUrl::new_tab(login.url.clone()));
        } else if self.chat.any_busy() || self.side.as_ref().is_some_and(|s| s.busy) {
            self.notice = tr(
                "任务结束后可登录 ChatGPT。",
                "Finish active tasks before signing in.",
            )
            .into();
        } else if !self.nav.avatar_login && !self.chat.waiting("account/login/start") {
            self.nav.avatar_login = true;
            self.chat.error.clear();
            self.poll_avatar(ui.ctx());
        }
    }
    pub(in crate::app) fn poll_avatar(&mut self, ctx: &Context) {
        if !self.nav.avatar_login {
            return;
        }
        if let Some(login) = &self.chat.login {
            ctx.open_url(OpenUrl::new_tab(login.url.clone()));
            self.nav.avatar_login = false;
        } else if self.chat.waiting("initialize")
            || self.chat.waiting("account/read")
            || self.chat.waiting("account/login/start")
            || self.chat.waiting("account/logout")
            || self.chat.waiting("account/login/cancel")
        {
        } else if !self.chat.ready
            || !self.chat.error.is_empty()
            || !self.chat.account.is_empty()
            || self.chat.external_auth.active().is_some()
            || self.chat.any_busy()
        {
            self.nav.avatar_login = false;
            self.page = Page::Account;
        } else {
            self.chat
                .rpc("account/login/start", json!({"type":"chatgpt"}));
        }
    }
    pub(in crate::app) fn request_rename(&mut self, title: &str) {
        let mut thread = self.chat.active.clone();
        if !title.is_empty() {
            title.clone_into(&mut thread.title);
        }
        self.history_action(thread, Action::Rename);
    }
    pub(in crate::app) fn request_archive(&mut self) {
        self.history_action(self.chat.active.clone(), Action::Archive);
    }
    pub(in crate::app) fn request_delete(&mut self) {
        self.history_action(self.chat.active.clone(), Action::Delete);
    }
    pub(super) fn history_action(&mut self, thread: Thread, action: Action) {
        if thread.ephemeral || thread.id.is_empty() {
            if action == Action::Open {
                self.follow_thread(thread);
            } else if action == Action::Delete {
                if thread.ephemeral {
                    self.chat.close_temporary(&thread.draft_key);
                } else {
                    self.chat
                        .recent_drafts
                        .retain(|d| d.key != thread.draft_key);
                }
                self.nav.history.retain(|t| t.draft_key != thread.draft_key);
                self.nav.forward.retain(|t| t.draft_key != thread.draft_key);
            }
            return;
        }
        match action {
            Action::ToggleFork => {
                if !self.nav.collapsed_forks.remove(&thread.id) {
                    self.nav.collapsed_forks.insert(thread.id);
                }
            }
            Action::Select => {
                let items = self.nav.selection.get_or_insert_with(HashMap::new);
                if !self.chat.running(&thread.id) && items.remove(&thread.id).is_none() {
                    items.insert(thread.id.clone(), thread);
                }
            }
            Action::Fork if thread.id == self.chat.active.id => self.fork_current(None),
            Action::Open | Action::Fork => {
                if action == Action::Open
                    && (thread.id == self.chat.active.id
                        || self
                            .chat
                            .loading
                            .as_ref()
                            .is_some_and(|(_, t)| t.id == thread.id))
                {
                    self.jump(thread);
                    return;
                }
                if self.chat.loading.is_none() {
                    self.nav.history.push(self.chat.active.clone());
                }
                self.nav.forward.clear();
                if action == Action::Open {
                    self.jump(thread)
                } else if self.chat.ready {
                    self.nav.collapsed_forks.remove(&thread.id);
                    self.new_chat(thread.cwd);
                    self.chat.pool = thread.provider == crate::engine::POOL;
                    self.chat.active.provider = thread.provider;
                    self.chat.model.clear();
                    self.chat.fork(&thread.id, false);
                }
            }
            Action::Pin => {
                if self.settings.pinned.contains(&thread.id) {
                    self.settings.pinned.retain(|v| v != &thread.id);
                } else {
                    self.settings.pinned.push(thread.id);
                }
                self.persist();
            }
            _ => {
                if self.chat.running(&thread.id) && action != Action::Rename {
                    self.notice = tr(
                        "请先结束此会话的任务。",
                        "Finish this conversation's turn first.",
                    )
                    .into();
                } else {
                    self.nav.manage = Some(Manage {
                        name: thread.title.clone(),
                        thread,
                        action,
                        focus: true,
                        batch: Vec::new(),
                    });
                }
            }
        }
    }
    #[cfg(feature = "ui-smoke")]
    pub(in crate::app) fn start_selection_preview(&mut self) {
        self.nav.selection.get_or_insert_with(HashMap::new);
    }

    pub(super) fn selection_bar(&mut self, ui: &mut Ui) {
        if !self.chat.library.failures.is_empty() {
            ui.horizontal(|ui| {
                ui.colored_label(
                    ui.visuals().error_fg_color,
                    tr("删除失败", "Deletion failed"),
                );
                if ui.pixel_small_button(tr("关闭", "Dismiss")).clicked() {
                    self.chat.library.failures.clear();
                }
            });
            ScrollArea::vertical()
                .id_salt("delete-errors")
                .max_height(78.)
                .show(ui, |ui| {
                    for message in &self.chat.library.failures {
                        ui.small(message);
                    }
                });
        }
        let Some(items) = &mut self.nav.selection else {
            return;
        };
        let mut done = self.nav.manage.is_none()
            && !self.nav.searching
            && ui.input(|i| i.key_pressed(Key::Escape));
        let selectable: Vec<_> = self
            .chat
            .history
            .iter()
            .filter(|t| !t.id.is_empty() && !self.chat.running(&t.id) && !self.chat.managing(&t.id))
            .collect();
        let total = selectable.len();
        let count = items.len();
        let all_selected = total > 0 && count >= total;
        let danger = ui.visuals().error_fg_color;
        let neon = accent(ui);
        let strip_color = if count > 0 { danger } else { neon };
        let card_fill = ui
            .visuals()
            .panel_fill
            .lerp_to_gamma(ink(ui), if ui.visuals().dark_mode { 0.055 } else { 0.02 });
        let card_edge = line(ui).color.lerp_to_gamma(strip_color, 0.35);

        ui.add_space(4.0);
        let slot = ui.painter().add(Shape::Noop);
        let bar_rect = Frame::NONE
            .inner_margin(Margin {
                left: 10,
                right: 8,
                top: 7,
                bottom: 7,
            })
            .show(ui, |ui| {
                ui.set_width((ui.available_width() - 18.0).max(1.0));
                // Row 1: selected count + select all / clear toggle + compact close icon.
                let (head, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
                let p = ui.painter();
                p.rect_filled(
                    Rect::from_center_size(head.left_center() + vec2(4.0, 0.0), Vec2::splat(5.0)),
                    0,
                    strip_color,
                );
                let summary = if crate::i18n::english() {
                    format!("{count} / {total} selected")
                } else {
                    format!("已选 {count} / {total}")
                };
                p.text(
                    head.left_center() + vec2(13.0, 0.0),
                    Align2::LEFT_CENTER,
                    summary,
                    FontId::proportional(12.5),
                    if count > 0 { ink(ui) } else { muted(ui) },
                );
                let close_rect =
                    Rect::from_min_max(pos2(head.right() - 22.0, head.top()), head.max);
                let close_res = ui.interact(close_rect, Id::new("bulk-close"), Sense::click());
                if close_res.hovered() {
                    cyber_box(
                        ui.painter(),
                        close_rect,
                        ink(ui).gamma_multiply(0.08),
                        Stroke::NONE,
                    );
                }
                symbol(
                    ui,
                    close_rect.center(),
                    Icon::X,
                    if close_res.hovered() {
                        ink(ui)
                    } else {
                        muted(ui)
                    },
                );
                if close_res
                    .on_hover_text(tr("退出批量删除 · Esc", "Exit bulk delete · Esc"))
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                {
                    done = true;
                }
                let toggle_label = if all_selected {
                    tr("清空", "Clear")
                } else {
                    tr("全选", "All")
                };
                let toggle_w = ui
                    .painter()
                    .layout_no_wrap(toggle_label.to_owned(), FontId::proportional(11.5), neon)
                    .size()
                    .x
                    + 14.0;
                let toggle_rect = Rect::from_min_max(
                    pos2(close_rect.left() - toggle_w - 4.0, head.top() + 1.0),
                    pos2(close_rect.left() - 4.0, head.bottom() - 1.0),
                );
                let toggle_res = ui.interact(
                    toggle_rect,
                    Id::new("bulk-select-all"),
                    if total > 0 {
                        Sense::click()
                    } else {
                        Sense::hover()
                    },
                );
                let toggle_tone = if all_selected { muted(ui) } else { neon };
                cyber_box(
                    ui.painter(),
                    toggle_rect,
                    toggle_tone.gamma_multiply(if toggle_res.hovered() && total > 0 {
                        0.16
                    } else {
                        0.08
                    }),
                    Stroke::new(1.0_f32, toggle_tone.gamma_multiply(0.45)),
                );
                ui.painter().text(
                    toggle_rect.center(),
                    Align2::CENTER_CENTER,
                    toggle_label,
                    FontId::proportional(11.5),
                    if total > 0 { toggle_tone } else { muted(ui) },
                );
                if total > 0
                    && toggle_res
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                {
                    if all_selected {
                        items.clear();
                    } else {
                        for t in &selectable {
                            items.insert(t.id.clone(), (*t).clone());
                        }
                    }
                }

                ui.add_space(6.0);
                // Row 2: crisp single-line Cancel + Delete action bar (zero ugly wrap).
                let (actions_rect, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 27.0), Sense::hover());
                let gap = 6.0;
                let cancel_w = ((actions_rect.width() - gap) * 0.36).clamp(52.0, 86.0);
                let cancel_rect = actions_rect.with_max_x(actions_rect.left() + cancel_w);
                let del_rect = actions_rect.with_min_x(cancel_rect.right() + gap);

                let cancel_res = ui.interact(cancel_rect, Id::new("bulk-cancel"), Sense::click());
                cyber_box(
                    ui.painter(),
                    cancel_rect,
                    ui.visuals()
                        .extreme_bg_color
                        .lerp_to_gamma(ink(ui), if cancel_res.hovered() { 0.08 } else { 0.0 }),
                    Stroke::new(
                        1.0_f32,
                        line(ui)
                            .color
                            .lerp_to_gamma(ink(ui), if cancel_res.hovered() { 0.35 } else { 0.0 }),
                    ),
                );
                ui.painter().text(
                    cancel_rect.center(),
                    Align2::CENTER_CENTER,
                    tr("取消", "Cancel"),
                    FontId::proportional(12.5),
                    ink(ui),
                );
                if cancel_res
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                {
                    done = true;
                }

                let enabled = count > 0;
                let del_res = ui.interact(
                    del_rect,
                    Id::new("bulk-delete"),
                    if enabled {
                        Sense::click()
                    } else {
                        Sense::hover()
                    },
                );
                let del_fill = if enabled {
                    let base = if ui.visuals().dark_mode {
                        Color32::from_rgb(198, 46, 68)
                    } else {
                        Color32::from_rgb(186, 36, 58)
                    };
                    if del_res.hovered() {
                        base.lerp_to_gamma(Color32::WHITE, 0.10)
                    } else {
                        base
                    }
                } else {
                    ui.visuals().extreme_bg_color
                };
                let del_stroke = if enabled {
                    Stroke::new(1.0_f32, danger)
                } else {
                    Stroke::new(1.0_f32, line(ui).color.gamma_multiply(0.75))
                };
                cyber_box(ui.painter(), del_rect, del_fill, del_stroke);
                let del_label = format!("{} ({count})", tr("删除", "Delete"));
                ui.painter().text(
                    del_rect.center(),
                    Align2::CENTER_CENTER,
                    del_label,
                    FontId::proportional(12.5),
                    if enabled {
                        Color32::WHITE
                    } else {
                        muted(ui).gamma_multiply(0.65)
                    },
                );
                if enabled
                    && del_res.on_hover_cursor(CursorIcon::PointingHand).clicked()
                    && let Some(first) = items.values().next()
                {
                    self.nav.manage = Some(Manage {
                        thread: first.clone(),
                        name: String::new(),
                        action: Action::Delete,
                        focus: false,
                        batch: items.values().cloned().collect(),
                    });
                }
            })
            .response
            .rect;
        ui.painter().set(
            slot,
            epaint::RectShape::new(
                bar_rect,
                CornerRadius::ZERO,
                card_fill,
                Stroke::new(1.0_f32, card_edge),
                StrokeKind::Inside,
            ),
        );
        ui.painter().rect_filled(
            Rect::from_min_size(
                bar_rect.left_top() + vec2(1.0, 1.0),
                vec2(2.0, (bar_rect.height() - 2.0).max(0.0)),
            ),
            0,
            strip_color,
        );
        ui.add_space(4.0);
        if done {
            self.nav.selection = None;
        }
    }

    pub(super) fn prepare_deletions(&mut self, ui: &Ui) {
        if ui.style().animation_time <= 0.0 {
            self.nav.vanishing.clear();
            return;
        }
        self.nav.vanishing.retain(|g| !g.finished());
        for g in &mut self.nav.vanishing {
            g.painted = false;
        }
    }

    pub(in crate::app) fn deleted_row(&mut self, ctx: &Context, id: &str) {
        if ctx.style().animation_time > 0.
            && self.nav.vanishing.len() < 24
            && let Some(meta) = ctx.data_mut(|d| {
                let key = Id::new(("delete-rect", id));
                let v = d.get_temp::<RowMeta>(key);
                d.remove::<RowMeta>(key);
                v
            })
            && meta.seen.elapsed() < Duration::from_secs(2)
        {
            let recent = self
                .nav
                .vanishing
                .iter()
                .filter(|g| g.started.elapsed() < Duration::from_millis(160))
                .count();
            let stagger = Duration::from_millis((recent as u64).min(8) * 28);
            let mut seed = 0x517C_C1B7_2722_0A95_u64;
            for b in id.bytes() {
                seed = seed.wrapping_mul(1099511628211).wrapping_add(u64::from(b));
            }
            self.nav.vanishing.push(VanishingRow {
                cwd_key: meta.cwd_key,
                title: meta.title,
                depth: meta.depth,
                index: meta.index,
                rect: meta.rect,
                started: Instant::now(),
                delay: stagger,
                seed,
                painted: false,
            });
            ctx.request_repaint();
        }
    }

    pub(super) fn paint_deletions(&mut self, ui: &Ui) {
        if ui.style().animation_time <= 0. {
            self.nav.vanishing.clear();
            return;
        }
        if self.nav.vanishing.is_empty() {
            return;
        }
        for g in &self.nav.vanishing {
            if !g.painted {
                let h = (g.slot_height() - 2.0).max(0.0);
                let r = Rect::from_center_size(g.rect.center(), vec2(g.rect.width(), h));
                paint_vanishing_row(ui, r, g);
            }
        }
        ui.ctx().request_repaint();
    }

    pub(in crate::app) fn history_dialog(&mut self, ctx: &Context) {
        let Some(m) = &mut self.nav.manage else {
            return;
        };
        let mut done = false;
        let modal = crate::app::overlay(ctx,Id::new("history-action")).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 48.).clamp(180., 368.));
            let rename = m.action == Action::Rename;
            let delete = m.action == Action::Delete;
            let (verb, heading) = if rename {
                (tr("保存", "Save"), tr("重命名会话", "Rename conversation"))
            } else if delete {
                (
                    tr("永久删除", "Delete permanently"),
                    tr("永久删除此会话？", "Delete this conversation permanently?"),
                )
            } else {
                (
                    tr("归档", "Archive"),
                    tr("归档此会话？", "Archive this conversation?"),
                )
            };
            crate::app::dialog_title(ui, if rename {Art::Write} else {Art::Folder}, heading);
            ui.add_space(6.);
            let mut enter = false;
            if rename {
                // The undo buffer must belong to the target, even when a late
                // navigation reply replaces the active document behind the modal.
                let edit = ui.push_id(&m.thread.id, |ui| ui.add(
                    crate::widgets::TextEdit::singleline(&mut m.name)
                        .desired_width(f32::INFINITY)
                        .hint_text(tr("输入会话名称", "Conversation name"))
                        .submit_on_enter(ctx),
                )).inner;
                if std::mem::take(&mut m.focus) {
                    edit.request_focus();
                }
                enter = edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                if enter && (m.name.trim().is_empty() || !self.chat.ready || self.chat.history_pending()) {
                    edit.request_focus();
                }
            } else if !m.batch.is_empty() {
                ui.strong(format!("{}  {}",tr("选中会话数","Selected chats"),m.batch.len()));
                ScrollArea::vertical().max_height(156.).show(ui,|ui| {
                    for t in &m.batch {
                        ui.add(Label::new(format!("{} / {}",file_name(&t.cwd),t.title)).truncate()).on_hover_text(&t.id);
                    }
                });
            } else {
                ui.strong(&m.thread.title);
            }
            if m.batch.is_empty() { ui.horizontal(|ui| {
                let (slot, _) = ui.allocate_exact_size(Vec2::splat(19.), Sense::hover());
                pixel::paint(ui, Art::Folder, slot.center(), 18., 0.);
                ui.add(Label::new(RichText::new(format!("{} · {}", file_name(&m.thread.cwd), age(m.thread.updated))).weak()).truncate())
                    .on_hover_text(&m.thread.cwd);
            });
            if !rename && !m.thread.id.is_empty() {
                ui.small(format!("ID  {}", m.thread.id));
            }
            }
            if delete {
                ui.colored_label(
                    ui.visuals().error_fg_color,
                    tr(
                        "永久删除所选会话及其子代理记录，无法恢复。未选中的独立分支会保留。",
                        "Selected chats and their subagent records will be permanently deleted. Unselected forks are kept.",
                    ),
                );
            }
            ui.add_space(8.);
            ui.horizontal(|ui| {
                if ui.pixel_button(tr("取消", "Cancel")).clicked() {
                    done = true;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let unavailable = if !self.chat.ready {
                        Some(tr("正在连接引擎", "Waiting for engine"))
                    } else if !rename && (self.chat.running(&m.thread.id) || m.batch.iter().any(|t| self.chat.running(&t.id))) {
                        Some(tr("请先结束当前任务", "Finish the active task first"))
                    } else if rename && m.name.trim().is_empty() {
                        Some(tr("请输入会话名称", "Enter a conversation name"))
                    } else if self.chat.history_pending() {
                        Some(tr("正在更新会话", "Updating conversations"))
                    } else {None};
                    let color = if delete {
                        Color32::from_rgb(189, 45, 61)
                    } else {
                        Color32::from_rgb(27, 115, 88)
                    };
                    let button = ui.add_enabled(unavailable.is_none(),crate::widgets::Button::new(
                        RichText::new(verb).color(Color32::WHITE),
                    ).fill(color));
                    if let Some(reason)=unavailable {
                        button.on_disabled_hover_text(reason);
                        ui.add(Label::new(RichText::new(reason).small().weak()).truncate());
                    } else if button.clicked() || enter {
                        if delete {
                            if m.batch.is_empty() {m.batch.push(m.thread.clone());}
                            self.chat.delete_chats(&m.batch);
                            self.nav.selection = None;
                        } else {
                            let method = if rename {"thread/name/set"} else {"thread/archive"};
                            self.chat.change_history(&m.thread.id, method, m.name.trim());
                        }
                        done = true;
                    }
                });
            });
        });
        if done || modal.should_close() {
            self.nav.manage = None;
        }
    }
}

#[cfg(test)]
#[tokio::test]
async fn slash_history_actions_pin_their_target_and_share_keyboard_handling() {
    let ctx = Context::default();
    let settings = Settings::default();
    let mut app = App::new(
        &ctx,
        settings.clone(),
        Gateway::new(settings.clone()).unwrap(),
    );
    let (engine, mut requests) = crate::engine::Engine::test_channel();
    app.chat = Chat::with_engine(engine, &settings);
    app.chat.ready = true;
    app.chat.active.id = "original".into();
    app.chat.active.title = "old title".into();
    let render = |app: &mut App, key: Option<Key>| {
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(440., 360.))),
            ..Default::default()
        };
        if let Some(key) = key {
            input.events.push(Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            });
        }
        let _ = ctx.run(input, |ctx| app.dialogs(ctx));
    };
    app.chat.draft = "/archive".into();
    app.submit_draft();
    assert!(
        app.nav
            .manage
            .as_ref()
            .is_some_and(|m| m.action == Action::Archive)
    );
    render(&mut app, None);
    render(&mut app, Some(Key::Escape));
    assert!(app.nav.manage.is_none());
    assert!(requests.try_recv().is_err());
    app.chat.draft = "/rename 新标题".into();
    app.submit_draft();
    app.chat.active.id = "next".into();
    render(&mut app, None);
    render(&mut app, None);
    assert!(ctx.memory(|m| m.focused().is_some()));
    render(&mut app, Some(Key::Enter));
    let packet = requests.try_recv().unwrap();
    assert_eq!(packet["method"], "thread/name/set");
    assert_eq!(
        packet["params"],
        json!({"threadId":"original","name":"新标题"})
    );
    assert!(app.nav.manage.is_none());
    assert!(requests.try_recv().is_err());
}

#[cfg(test)]
#[tokio::test]
async fn task_rows_ignore_mobile_prefetch_and_read_results_but_keep_turns_and_approvals() {
    let ctx = Context::default();
    let settings = Settings::default();
    let mut app = App::new(
        &ctx,
        settings.clone(),
        Gateway::new(settings.clone()).unwrap(),
    );
    let (engine, _wire) = crate::engine::Engine::test_channel();
    app.chat = Chat::with_engine(engine, &settings);
    app.chat.ready = true;
    app.chat.active.id = "worker".into();
    app.chat.tracked = true;
    app.chat.busy = true;
    app.chat.link_loading = true;
    assert!(app.task_rows().is_empty());
    app.chat.turn = "real-turn".into();
    assert_eq!(app.task_rows()[0].state, Outcome::Running);
    app.chat.reset("second".into());
    assert_eq!(app.task_rows()[0].index, Some(0));
    app.chat.background[0].turn.clear();
    assert!(app.task_rows().is_empty());
    app.chat.background[0].approvals.push_back(json!({"id":1}));
    assert_eq!(app.task_rows()[0].state, Outcome::Review);
    app.chat.background[0].approvals.clear();
    app.chat.background[0].link_loading = false;
    app.chat.background[0].busy = false;
    app.chat.outcomes.insert("worker".into(), Outcome::Finished);
    assert_eq!(app.task_rows()[0].state, Outcome::Finished);
    app.chat.outcomes.remove("worker");
    assert!(app.task_rows().is_empty());
    app.chat.background[0].tracked = false;
    assert!(app.task_rows().is_empty());
}

#[cfg(test)]
#[tokio::test]
async fn task_reveals_a_live_project_without_reloading_its_document() {
    let ctx = Context::default();
    ctx.style_mut(|s| s.animation_time = 0.);
    let mut settings = Settings::default();
    let target = r"E:\Games\sandbox";
    settings.projects = (0..22)
        .map(|i| format!("E:\\repo\\{i}"))
        .chain([target.into()])
        .collect();
    settings.sidebar_folded[3] = true;
    settings.pinned.push("selected".into());
    let mut app = App::new(
        &ctx,
        settings.clone(),
        Gateway::new(settings.clone()).unwrap(),
    );
    let (engine, mut wire) = crate::engine::Engine::test_channel();
    app.chat = Chat::with_engine(engine, &settings);
    app.chat.ready = true;
    app.chat.active = Thread {
        id: "selected".into(),
        title: "live task".into(),
        cwd: r"\\?\e:\Games\sandbox".into(),
        ..Default::default()
    };
    app.chat.turn = "turn1".into();
    app.chat.busy = true;
    app.chat.tracked = true;
    app.chat.draft = "kept".into();
    app.chat.reset("another project".into());
    app.nav.expanded.insert(target.into(), false);
    app.nav.searching = true;
    app.search = "no results".into();
    while wire.try_recv().is_ok() {} // Drain initialization and reset before measuring navigation.
    app.reveal_task(Some(0));
    assert_eq!(app.chat.active.id, "selected");
    assert_eq!(app.chat.draft, "kept");
    assert!(!app.nav.searching && app.search.is_empty());
    assert_eq!(app.chat.turn, "turn1");
    assert!(wire.try_recv().is_err());
    let mut labels = Vec::new();
    for frame in 0..16 {
        let input = RawInput {
            time: Some(0.05 * f64::from(frame)),
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(300., 810.))),
            ..Default::default()
        };
        let out = ctx.run(input, |ctx| {
            CentralPanel::default().show(ctx, |ui| app.sidebar_inner(ui));
        });
        labels = out
            .shapes
            .into_iter()
            .filter_map(|s| {
                if let Shape::Text(t) = s.shape {
                    s.clip_rect
                        .contains(t.visual_bounding_rect().center())
                        .then(|| t.galley.text().to_string())
                } else {
                    None
                }
            })
            .collect();
    }
    assert_eq!(app.nav.expanded.get(target), Some(&true));
    assert!(app.nav.reveal.is_none(), "{labels:?}");
    assert_eq!(
        labels.iter().filter(|v| v.as_str() == "live task").count(),
        3,
        "{labels:?}"
    );
    assert!(!app.settings.sidebar_folded[3]);
    app.reveal_task(None);
    assert!(app.nav.reveal.is_some());
    assert_eq!(app.chat.history.len(), 1);
}
