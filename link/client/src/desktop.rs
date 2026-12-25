//! Link's desktop directory follows the main window's dark/light theme and
//! palette, rendered in a compact cyber-pixel style without altering the host UI.
use super::*;
use egui::collapsing_header::CollapsingState;
use egui::emath::GuiRounding;
use skin::hover;
mod workspaces;
pub(super) use workspaces::ProjectPicker;

pub(super) fn theme(ui: &mut Ui) {
    let dark = ui.visuals().dark_mode;
    let defaults = if dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };
    let v = ui.visuals_mut();
    let host_themed = v.panel_fill != defaults.panel_fill;
    let base = if host_themed {
        v.panel_fill
    } else if dark {
        Color32::from_rgb(5, 6, 8)
    } else {
        Color32::from_rgb(244, 246, 250)
    };
    let ink = if host_themed {
        v.text_color()
    } else if dark {
        Color32::from_rgb(240, 244, 248)
    } else {
        Color32::from_rgb(20, 25, 38)
    };
    let muted = if host_themed {
        v.weak_text_color()
    } else if dark {
        Color32::from_rgb(142, 155, 170)
    } else {
        Color32::from_rgb(85, 97, 120)
    };
    let raised = if dark {
        base.lerp_to_gamma(ink, 0.055)
    } else if host_themed {
        v.faint_bg_color
    } else {
        Color32::WHITE
    };
    let field = if dark {
        base.lerp_to_gamma(ink, 0.028)
    } else {
        Color32::WHITE
    };
    let line = raised.lerp_to_gamma(ink, 0.14);
    let gold = if dark {
        Color32::from_rgb(255, 200, 87)
    } else {
        Color32::from_rgb(154, 88, 0)
    };
    let red = if host_themed {
        v.error_fg_color
    } else if dark {
        Color32::from_rgb(255, 107, 132)
    } else {
        Color32::from_rgb(196, 37, 72)
    };
    v.panel_fill = base;
    v.faint_bg_color = raised;
    v.extreme_bg_color = field;
    v.override_text_color = Some(ink);
    v.weak_text_color = Some(muted);
    v.warn_fg_color = gold;
    v.error_fg_color = red;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1_f32, line);
    ui.spacing_mut().item_spacing = vec2(5., 5.);
    ui.spacing_mut().interact_size.y = 26.;
    ui.spacing_mut().button_padding = vec2(8., 4.);
    ui.style_mut()
        .text_styles
        .insert(TextStyle::Body, FontId::proportional(13.5));
}

pub(super) fn accent(ui: &Ui) -> Color32 {
    tint(ui)
}
pub(super) fn edge(ui: &Ui) -> Color32 {
    ui.visuals().widgets.noninteractive.bg_stroke.color
}

pub(super) fn frame_shape(p: &Painter, rect: Rect, fill: Color32, stroke: Stroke) -> Shape {
    let rect = rect.round_to_pixels(p.pixels_per_point());
    if !p.is_visible() || !p.clip_rect().intersects(rect) || !rect.is_positive() {
        return Shape::Noop;
    }
    epaint::RectShape::new(rect, CornerRadius::ZERO, fill, stroke, StrokeKind::Inside).into()
}

pub(super) fn frame(p: &Painter, rect: Rect, fill: Color32, stroke: Stroke) {
    let shape = frame_shape(p, rect, fill, stroke);
    if !matches!(shape, Shape::Noop) {
        p.add(shape);
    }
}

pub(super) fn button(ui: &mut Ui, text: &str, primary: bool, danger: bool) -> bool {
    let label = ui.painter().layout_no_wrap(
        text.to_owned(),
        FontId::proportional(13.),
        ui.visuals().text_color(),
    );
    let width = (label.size().x + 20.).max(48.);
    let (rect, r) = ui.allocate_exact_size(vec2(width, 30.), Sense::click());
    let (over, down) = hover(ui, &r);
    let color = if danger {
        ui.visuals().error_fg_color
    } else {
        accent(ui)
    };
    let bg = ui.visuals().faint_bg_color;
    let fg = ui.visuals().text_color();
    let rect = rect.shrink2(vec2(down, 1. + down));
    let (fill, stroke, ink) = if primary {
        (
            color.lerp_to_gamma(fg, over * 0.12),
            color,
            if ui.visuals().dark_mode {
                Color32::from_rgb(4, 22, 16)
            } else {
                Color32::WHITE
            },
        )
    } else {
        (
            bg.lerp_to_gamma(color, if danger { 0.06 } else { 0.01 } + 0.08 * over),
            edge(ui).lerp_to_gamma(
                color,
                if danger {
                    0.35 + over * 0.55
                } else {
                    over * 0.8
                },
            ),
            if danger {
                color
            } else {
                fg.lerp_to_gamma(color, over)
            },
        )
    };
    frame(ui.painter(), rect, fill, Stroke::new(1_f32, stroke));
    ui.painter().galley_with_override_text_color(
        rect.center() - label.size() * 0.5 + vec2(0., down),
        label,
        ink,
    );
    r.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), text));
    r.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

fn line(ui: &Ui, start: Pos2, width: f32, text: &str, size: f32, color: Color32) {
    let galley = WidgetText::from(RichText::new(text).size(size).color(color)).into_galley(
        ui,
        Some(TextWrapMode::Truncate),
        width.max(1.),
        TextStyle::Body,
    );
    ui.painter()
        .galley(start - vec2(0., galley.size().y * 0.5), galley, color);
}

fn section(ui: &mut Ui, title: &str, count: usize) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.), Sense::hover());
    let p = ui.painter();
    p.rect_filled(
        Rect::from_center_size(rect.left_center() + vec2(1.5, 0.), vec2(2., 10.)),
        0,
        accent(ui),
    );
    let label = p.text(
        rect.left_center() + vec2(8., 0.),
        Align2::LEFT_CENTER,
        title,
        FontId::proportional(12.5),
        ui.visuals().weak_text_color(),
    );
    let n = p.text(
        label.right_center() + vec2(6., 0.),
        Align2::LEFT_CENTER,
        count,
        FontId::monospace(11.5),
        accent(ui),
    );
    if n.right() + 8. < rect.right() {
        p.hline(
            n.right() + 8. ..=rect.right(),
            rect.center().y,
            Stroke::new(1_f32, edge(ui).gamma_multiply(0.7)),
        );
    }
}

fn helper(ui: &mut Ui, text: &str) {
    ui.add(
        Label::new(
            RichText::new(text)
                .size(12.)
                .color(ui.visuals().weak_text_color()),
        )
        .wrap(),
    );
}

// Two interlocking links, painted on a fixed pixel grid.
fn mark(ui: &Ui, center: Pos2) {
    let p = ui.painter();
    let mut mesh = Mesh::default();
    let secondary = if ui.visuals().dark_mode {
        Color32::from_rgb(76, 201, 255)
    } else {
        Color32::from_rgb(21, 96, 184)
    };
    for (offset, color) in [(vec2(0., 4.), secondary), (vec2(4., 0.), accent(ui))] {
        for (x, y, w, h) in [
            (0., 2., 2., 5.),
            (2., 0., 5., 2.),
            (2., 7., 5., 2.),
            (7., 2., 2., 5.),
        ] {
            mesh.add_colored_rect(
                Rect::from_min_size(
                    center - Vec2::splat(11.) + (offset + vec2(x, y)) * 1.7,
                    vec2(w, h) * 1.7,
                ),
                color,
            );
        }
    }
    p.add(mesh);
}

fn masthead(ui: &mut Ui, link: &mut Link, en: bool) {
    let l = |a, b| tr(en, a, b);
    let (rect, id) = ui.allocate_exact_size(vec2(ui.available_width(), 42.), Sense::hover());
    let p = ui.painter();
    let pin = Rect::from_center_size(rect.right_center() - vec2(14., 0.), Vec2::splat(26.));
    let r = ui.interact(pin, id.id.with("pin"), Sense::click());
    if r.clicked() {
        link.pinned = !link.pinned
    }
    let (over, down) = hover(ui, &r);
    let active = ui.ctx().animate_bool(r.id.with("on"), link.pinned);
    let lit = active.max(over);
    let ink = ui
        .visuals()
        .weak_text_color()
        .lerp_to_gamma(accent(ui), lit);
    frame(
        p,
        pin.shrink(down),
        ui.visuals()
            .faint_bg_color
            .lerp_to_gamma(accent(ui), lit * 0.12),
        Stroke::new(1_f32, edge(ui).lerp_to_gamma(ink, lit * 0.85)),
    );
    let center = pin.center() + vec2(0., down + active - 0.5);
    for (x, y, w, h) in [
        (-4., -6., 8., 2.),
        (-2., -4., 4., 4.),
        (-4., 0., 8., 2.),
        (-1., 2., 2., 4.),
    ] {
        p.rect_filled(Rect::from_min_size(center + vec2(x, y), vec2(w, h)), 0, ink);
    }
    let hint = if link.pinned {
        l("取消置顶", "Unpin window")
    } else {
        l("窗口置顶", "Always on top")
    };
    r.widget_info(|| WidgetInfo::selected(WidgetType::SelectableLabel, true, link.pinned, hint));
    r.on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(hint);
    let pos = rect.left_center() + vec2(32., 0.);
    mark(ui, rect.left_center() + vec2(12., 0.));
    p.text(
        pos - vec2(0., 8.),
        Align2::LEFT_CENTER,
        "LINK",
        FontId::monospace(16.5),
        ui.visuals().text_color(),
    );
    let mut right = pin.left() - 8.;
    let caption = if link.logged_in() {
        let (state, color) = if link.online {
            (l("在线", "Online"), accent(ui))
        } else if link.data.is_null() && link.error.is_empty() {
            (l("连接中", "Connecting"), ui.visuals().warn_fg_color)
        } else {
            (l("重连中", "Reconnecting"), ui.visuals().warn_fg_color)
        };
        let label = p.layout_no_wrap(state.into(), FontId::proportional(11.5), color);
        let pill_w = label.size().x + 26.;
        let pill = Rect::from_center_size(
            pos2(right - pill_w * 0.5, rect.center().y),
            vec2(pill_w, 22.),
        );
        frame(
            p,
            pill,
            ui.visuals().faint_bg_color.lerp_to_gamma(color, 0.08),
            Stroke::new(1_f32, edge(ui).lerp_to_gamma(color, 0.35)),
        );
        for i in 0..3 {
            let h = (i + 1) as f32 * 3.;
            p.rect_filled(
                Rect::from_min_size(
                    pill.left_center() + vec2(6. + i as f32 * 4., 4.5 - h),
                    vec2(2.5, h),
                ),
                0,
                if link.online || i == 0 {
                    color
                } else {
                    edge(ui)
                },
            );
        }
        p.galley(
            pos2(pill.left() + 21., pill.center().y - label.size().y * 0.5),
            label,
            color,
        );
        right = pill.left() - 8.;
        format!("@{}", txt(&link.session["user"]))
    } else {
        l("设备与好友", "Devices & friends").into()
    };
    line(
        ui,
        pos + vec2(0., 9.),
        right - pos.x,
        &caption,
        12.,
        ui.visuals().weak_text_color(),
    );
}

fn tabs(ui: &mut Ui, link: &mut Link, en: bool) {
    let (bar, response) = ui.allocate_exact_size(vec2(ui.available_width(), 34.), Sense::hover());
    let step = (bar.width() - 4.) / 3.;
    let selected = link.tab;
    let p = ui.painter();
    frame(
        p,
        bar,
        ui.visuals().extreme_bg_color,
        Stroke::new(1_f32, edge(ui)),
    );
    let pos = ui.ctx().animate_value_with_time(
        response.id.with("tab"),
        selected as f32,
        ui.style().animation_time,
    );
    let active_rect = Rect::from_min_size(
        bar.min + vec2(2. + step * pos, 2.),
        vec2(step, bar.height() - 4.),
    );
    p.rect_filled(
        active_rect,
        0,
        ui.visuals().faint_bg_color.lerp_to_gamma(accent(ui), 0.11),
    );
    p.rect_filled(
        Rect::from_min_max(
            pos2(active_rect.left() + 4., active_rect.bottom() - 2.),
            pos2(active_rect.right() - 4., active_rect.bottom()),
        ),
        0,
        accent(ui),
    );
    let devices = array(&link.data["devices"]);
    let peers = devices.iter().filter(|d| d["online"] == true).count();
    let friends = link.presence().map(|v| v.0);
    let pending = array(&link.data["friends"])
        .iter()
        .any(|f| f["incoming"] == true && f["accepted"] != true);
    for (i, (art, title, count, dot)) in [
        (
            Art::Monitor,
            tr(en, "设备", "Devices"),
            link.online.then_some(peers),
            link.pending() > 0,
        ),
        (Art::Chat, tr(en, "好友", "Friends"), friends, pending),
        (Art::Avatar, tr(en, "我的", "Account"), None, false),
    ]
    .into_iter()
    .enumerate()
    {
        let rect = Rect::from_min_size(
            bar.min + vec2(2. + step * i as f32, 2.),
            vec2(step, bar.height() - 4.),
        );
        let r = ui.interact(rect, response.id.with(i), Sense::click());
        if r.clicked() {
            link.tab = i
        }
        let (over, down) = hover(ui, &r);
        let active = ui.ctx().animate_bool(r.id.with("active"), i == link.tab);
        let color = ui
            .visuals()
            .weak_text_color()
            .lerp_to_gamma(accent(ui), active.max(over * 0.7));
        let label = p.layout_no_wrap(title.into(), FontId::proportional(13.), color);
        let number = count.map(|n| p.layout_no_wrap(n.to_string(), FontId::monospace(11.5), color));
        let room = step - label.size().x - if dot { 14. } else { 8. };
        let extra = number
            .as_ref()
            .map(|g| g.size().x + 5.)
            .filter(|w| *w <= room)
            .unwrap_or_default();
        let icon = if room - extra >= 20. { 20. } else { 0. };
        let center = rect.center() + vec2((icon - extra) * 0.5, down);
        if icon > 0. {
            paint(
                ui,
                art,
                center - vec2(label.size().x * 0.5 + 12., 0.),
                16.,
                over,
            );
        }
        if extra > 0.
            && let Some(n) = number
        {
            p.galley_with_override_text_color(
                center + vec2(label.size().x * 0.5 + 5., -n.size().y * 0.5),
                n,
                color,
            );
        }
        p.galley(center - label.size() * 0.5, label, color);
        if dot {
            p.rect_filled(
                Rect::from_min_size(rect.right_top() + vec2(-7., 3.), Vec2::splat(4.)),
                0,
                ui.visuals().warn_fg_color,
            );
        }
        r.widget_info(|| {
            WidgetInfo::selected(WidgetType::SelectableLabel, true, i == link.tab, title)
        });
        r.on_hover_cursor(CursorIcon::PointingHand);
    }
}

struct Row<'a> {
    art: Art,
    title: &'a str,
    detail: &'a str,
    status: &'a str,
    color: Color32,
    action: Option<&'a str>,
    expanded: bool,
}

impl Row<'_> {
    fn show(self, ui: &mut Ui) -> bool {
        let (rect, r) = ui.allocate_exact_size(
            vec2(ui.available_width(), 48.),
            if self.action.is_some() {
                Sense::click()
            } else {
                Sense::hover()
            },
        );
        if !ui.is_rect_visible(rect) {
            return false;
        }
        let (over, down) = if self.action.is_some() {
            hover(ui, &r)
        } else {
            (0., 0.)
        };
        let p = ui.painter();
        let color = accent(ui);
        let light = over.max(if self.expanded { 0.8 } else { 0. });
        let fill = ui
            .visuals()
            .faint_bg_color
            .lerp_to_gamma(color, light * 0.08);
        let card_rect = rect.shrink2(vec2(0., down));
        frame(
            p,
            card_rect,
            fill,
            Stroke::new(1_f32, edge(ui).lerp_to_gamma(color, light * 0.55)),
        );
        // Subtle cyber status strip along the left edge.
        let strip_color = if self.color == ui.visuals().weak_text_color() {
            edge(ui)
        } else {
            self.color
        };
        p.rect_filled(
            Rect::from_min_max(
                card_rect.left_top() + vec2(1., 1.),
                pos2(card_rect.left() + 3., card_rect.bottom() - 1.),
            ),
            0,
            strip_color.gamma_multiply(0.75 + light * 0.25),
        );
        let origin = rect.left_center() + vec2(22., down);
        let tile = Rect::from_center_size(origin, Vec2::splat(30.));
        frame(
            p,
            tile,
            ui.visuals().extreme_bg_color,
            Stroke::new(1_f32, edge(ui).gamma_multiply(0.7)),
        );
        paint(ui, self.art, origin, 22., over);
        let right = rect.right_center() - vec2(if self.action.is_some() { 26. } else { 10. }, 0.);
        let end = if self.status.is_empty() {
            right.x
        } else {
            let label =
                p.layout_no_wrap(self.status.into(), FontId::proportional(11.5), self.color);
            let pill_w = label.size().x + 18.;
            let pill = Rect::from_center_size(
                pos2(right.x - pill_w * 0.5, rect.center().y),
                vec2(pill_w, 20.),
            );
            frame(
                p,
                pill,
                self.color.gamma_multiply(0.10),
                Stroke::new(1_f32, self.color.gamma_multiply(0.28)),
            );
            p.rect_filled(
                Rect::from_center_size(pill.left_center() + vec2(6., 0.), Vec2::splat(4.)),
                0,
                self.color,
            );
            p.galley(
                pos2(pill.left() + 12., pill.center().y - label.size().y * 0.5),
                label,
                self.color,
            );
            pill.left() - 8.
        };
        let start = origin + vec2(22., 0.);
        let w = end - start.x - 4.;
        line(
            ui,
            start - vec2(0., 8.),
            w,
            self.title,
            13.5,
            ui.visuals().text_color(),
        );
        line(
            ui,
            start + vec2(0., 9.),
            w,
            self.detail,
            11.5,
            ui.visuals().weak_text_color(),
        );
        if let Some(action) = self.action {
            for k in -2..=2i32 {
                let offset = vec2((1 - k.abs()) as f32 * 1.8, k as f32 * 1.8);
                let c = rect.right_center() + vec2(-13. + over * 1.5, down);
                p.rect_filled(
                    Rect::from_center_size(
                        c + if self.expanded {
                            vec2(offset.y, offset.x)
                        } else {
                            offset
                        },
                        Vec2::splat(1.8),
                    ),
                    0,
                    color,
                );
            }
            r.widget_info(|| {
                WidgetInfo::labeled(
                    WidgetType::Button,
                    true,
                    format!("{} · {action}", self.title),
                )
            });
            r.on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(format!("{}\n{}\n{action}", self.title, self.detail))
                .clicked()
        } else {
            r.on_hover_text(format!("{}\n{}", self.title, self.detail));
            false
        }
    }
}

fn presence(ui: &Ui, en: bool, online: bool, busy: bool) -> (&'static str, Color32) {
    if !online {
        (tr(en, "离线", "Offline"), ui.visuals().weak_text_color())
    } else if busy {
        (tr(en, "工作中", "Working"), ui.visuals().warn_fg_color)
    } else {
        (tr(en, "在线", "Online"), tint(ui))
    }
}

impl Link {
    pub(super) fn show_desktop(&mut self, ui: &mut Ui, en: bool) {
        theme(ui);
        ui.painter()
            .rect_filled(ui.clip_rect(), 0, ui.visuals().panel_fill);
        masthead(ui, self, en);
        let signed = self.logged_in();
        if signed {
            let old = self.tab;
            tabs(ui, self, en);
            if old != self.tab {
                self.workspace = None;
                self.confirm = None;
                if self.online {
                    self.error.clear();
                }
            }
            if !self.error.is_empty() && (self.online || self.error != transport::OFFLINE) {
                skin::notice(ui, en, &self.error);
            }
        }
        let page = Id::new((
            "link",
            signed,
            self.auth_mode,
            self.tab,
            &self.target,
            &self.workspace,
        ));
        if signed && self.tab == 0 && self.workspace.is_none() && !self.target.is_empty() {
            ui.add_space(3.);
            let _ = skin::enter(ui, page);
            self.requests(ui, en);
            self.desktop_remote(ui, en);
        } else {
            ScrollArea::vertical()
                .id_salt(page)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.add_space(3.);
                    let elapsed = skin::enter(ui, page);
                    if signed {
                        self.requests(ui, en);
                        match self.tab {
                            1 => self.friends(ui, en),
                            2 => self.account_tab(ui, en),
                            _ if self.workspace.is_some() => self.workspace_list(ui, en),
                            _ => self.devices(ui, en),
                        }
                    } else {
                        let gap = ((ui.available_width() - 464.) * 0.5).max(0.);
                        Frame::NONE
                            .inner_margin(Margin::symmetric(gap.min(127.) as i8, 0))
                            .show(ui, |ui| self.login(ui, en, elapsed));
                    }
                    ui.add_space(12.);
                });
        }
        if let Some((title, b)) = self.confirm.clone() {
            self.confirm_action(ui, en, title, b);
        }
    }

    fn login(&mut self, ui: &mut Ui, en: bool, elapsed: f32) {
        let l = |a, b| tr(en, a, b);
        let ctx = ui.ctx().clone();
        let height = ctx.content_rect().height();
        let mode = self.auth_mode;
        if height > if mode == AuthMode::SignIn { 540. } else { 640. } {
            skyline(ui, elapsed, self.busy);
        }
        ui.add_space(3.);
        ui.label(
            RichText::new(match mode {
                AuthMode::Register => l("创建 codex.rs 账号", "Create a codex.rs account"),
                AuthMode::Reset => l("重置账号密码", "Reset your password"),
                AuthMode::SignIn => l("连接你的设备", "Connect your devices"),
            })
            .strong()
            .size(22.),
        );
        helper(
            ui,
            match mode {
                AuthMode::Reset => l(
                    "输入 codex.rs 账号或已绑定邮箱，通过 6 位邮箱验证码设置新密码。重置后所有设备会退出登录。",
                    "Enter your codex.rs username or bound email to receive a 6-digit code. Resetting signs out all devices.",
                ),
                AuthMode::Register => l(
                    "使用管理员提供的邀请码注册，并绑定用于找回密码的邮箱。",
                    "Register with an admin invitation and bind a recovery email.",
                ),
                AuthMode::SignIn => l(
                    "同账号设备可操作当前会话。好友每次连接都需你同意。",
                    "Your own devices can view and control this chat. Friends need approval for each connection.",
                ),
            },
        );
        ui.add_space(4.);
        if mode == AuthMode::Reset {
            let cooldown = Self::cooldown_left(&ctx, self.reset_cooldown);
            let mut enter_account = false;
            let mut enter_confirm = false;
            ui.add_enabled_ui(!self.busy, |ui| {
                ui.label(RichText::new(l("账号或绑定邮箱", "Username or bound email")).size(13.5));
                enter_account = self.field(
                    ui,
                    8,
                    l("输入 codex.rs 账号或邮箱", "codex.rs username or email"),
                );
            });
            ui.horizontal_wrapped(|ui| {
                let send_label = if self.busy && !self.reset_sent {
                    l("发送中…", "Sending…").to_owned()
                } else if cooldown > 0 {
                    if en {
                        format!("Resend ({cooldown}s)")
                    } else {
                        format!("{cooldown} 秒后重发")
                    }
                } else if self.reset_sent {
                    l("重新发送验证码", "Resend code").to_owned()
                } else {
                    l("发送验证码", "Send code").to_owned()
                };
                if ui
                    .add_enabled_ui(!self.busy && cooldown == 0, |ui| {
                        button(ui, &send_label, !self.reset_sent, false)
                    })
                    .inner
                    || (!self.reset_sent && enter_account)
                {
                    self.request_reset_code(&ctx, en);
                }
                if !self.reset_sent
                    && !self.busy
                    && button(ui, l("已有验证码", "I have a code"), false, false)
                {
                    self.reset_sent = true;
                    self.error.clear();
                }
            });
            if !self.auth_info.is_empty() {
                skin::info(ui, Self::status_banner(en, &self.auth_info));
            }
            if self.reset_sent {
                ui.add_space(2.);
                ui.add_enabled_ui(!self.busy, |ui| {
                    for (id, label, hint) in [
                        (
                            9,
                            l("邮箱验证码", "Verification code"),
                            l("6 位数字验证码", "6-digit code"),
                        ),
                        (
                            10,
                            l("新密码", "New password"),
                            l("至少 6 个字符", "At least 6 characters"),
                        ),
                        (
                            11,
                            l("确认新密码", "Confirm new password"),
                            l("再次输入新密码", "Repeat new password"),
                        ),
                    ] {
                        ui.label(RichText::new(label).size(13.5));
                        enter_confirm |= self.field(ui, id, hint);
                    }
                });
            }
            if !self.error.is_empty() {
                skin::notice(ui, en, &self.error);
            }
            ui.add_space(3.);
            ui.horizontal_wrapped(|ui| {
                if self.reset_sent {
                    let submit_label = if self.busy {
                        l("提交中…", "Resetting…")
                    } else {
                        l("重置密码", "Reset password")
                    };
                    if ui
                        .add_enabled_ui(!self.busy, |ui| button(ui, submit_label, true, false))
                        .inner
                        || enter_confirm
                    {
                        self.confirm_reset_password(&ctx, en);
                    }
                }
                if !self.busy && button(ui, l("返回登录", "Back to sign in"), false, false) {
                    self.set_auth_mode(AuthMode::SignIn);
                }
            });
            ui.add_space(2.);
            helper(
                ui,
                l(
                    "若账号尚未绑定邮箱，请联系管理员在管理后台重置密码或代为绑定邮箱。",
                    "If your account has no bound email yet, ask your administrator to reset your password.",
                ),
            );
            return;
        }
        let register = mode == AuthMode::Register;
        let submit = ui
            .add_enabled_ui(!self.busy, |ui| {
                let user = if register {
                    l("注册账号", "Choose a username")
                } else {
                    l("登录账号", "Username")
                };
                let mut submit = false;
                for (id, label, hint) in [
                    (
                        0,
                        user,
                        if register {
                            l("3–32 位字母、数字、_ 或 -", "3–32 letters, digits, _ or -")
                        } else {
                            l("输入 codex.rs 账号", "codex.rs username")
                        },
                    ),
                    (
                        7,
                        l("绑定邮箱", "Email"),
                        l("用于忘记密码时接收验证码", "Used for password recovery"),
                    ),
                    (
                        1,
                        l("密码", "Password"),
                        l("至少 6 个字符", "At least 6 characters"),
                    ),
                    (
                        2,
                        l("邀请码", "Invitation"),
                        l("管理员提供的 4 位邀请码", "4 characters from your admin"),
                    ),
                    (
                        3,
                        l("设备名", "Device name"),
                        l("在其他设备上显示的名称", "Name shown to other devices"),
                    ),
                ] {
                    if matches!(id, 2 | 7) && !register {
                        continue;
                    }
                    ui.label(RichText::new(label).size(13.5));
                    submit |= self.field(ui, id, hint);
                }
                submit
            })
            .inner;
        if !self.auth_info.is_empty() {
            skin::info(ui, Self::status_banner(en, &self.auth_info));
        }
        if !self.error.is_empty() {
            skin::notice(ui, en, &self.error);
        }
        ui.add_space(3.);
        ui.horizontal_wrapped(|ui| {
            let label = if self.busy {
                l("连接中…", "Connecting…")
            } else if register {
                l("创建账号", "Register")
            } else {
                l("登录", "Sign in")
            };
            if ui
                .add_enabled_ui(!self.busy, |ui| button(ui, label, true, false))
                .inner
                || submit
            {
                self.authenticate(&ctx, en);
            }
            if !self.busy {
                if register {
                    if button(ui, l("返回登录", "Back to sign in"), false, false) {
                        self.set_auth_mode(AuthMode::SignIn);
                    }
                } else {
                    if button(ui, l("注册账号", "Register"), false, false) {
                        self.set_auth_mode(AuthMode::Register);
                    }
                    if button(ui, l("忘记密码", "Forgot password"), false, false) {
                        self.set_auth_mode(AuthMode::Reset);
                    }
                }
            }
        });
        ui.add_space(2.);
        helper(
            ui,
            l(
                "请使用独立的 codex.rs 密码。不要输入 OpenAI 密码或密钥。中继服务可读取同步内容。",
                "Use a separate codex.rs password. Never enter an OpenAI password or API key. The relay can read shared data.",
            ),
        );
    }

    fn requests(&mut self, ui: &mut Ui, en: bool) {
        let l = |a, b| tr(en, a, b);
        let ctx = ui.ctx().clone();
        if !self.note.is_empty() {
            card(ui, |ui| {
                ui.add(Label::new(&self.note).wrap().selectable(true));
                if button(ui, l("知道了", "Dismiss"), false, false) {
                    self.note.clear();
                }
            });
        }
        let roster = self.data.clone();
        for link in array(&roster["links"]) {
            let active = link["allowed"] == true;
            let who = format!("@{} · {}", txt(&link["user"]), txt(&link["label"]));
            let share = access::scope(en, false, &link["level"]);
            let status = if active {
                l("正在共享", "Sharing")
            } else {
                l("连接申请", "Access request")
            };
            ui.push_id(("link",txt(&link["id"])),|ui| {
                card(ui,|ui| {
                    ui.colored_label(if active{tint(ui)}else{ui.visuals().warn_fg_color},format!("{status}  ·  {share}"));
                    ui.add(Label::new(&who).wrap());
                    ui.add_enabled_ui(self.online,|ui|ui.horizontal_wrapped(|ui|{
                        if !active && button(ui,l("允许 30 分钟","Allow 30 min"),true,false) {
                            self.confirm=Some((format!("{who} · {share} · {}",l("30 分钟","30 min")),json!({"op":"permit","device":link["id"],"request":link["request"],"level":link["level"]})));
                        }
                        if button(ui,if active{l("断开","Disconnect")}else{l("拒绝","Decline")},false,true){
                            self.send(&ctx,json!({"op":"disconnect","device":link["id"]}));
                        }
                    }));
                });
            });
        }
    }

    fn devices(&mut self, ui: &mut Ui, en: bool) {
        let l = |a, b| tr(en, a, b);
        let ctx = ui.ctx().clone();
        let roster = self.data.clone();
        let peers = array(&roster["devices"]);
        if peers.is_empty() {
            empty(
                ui,
                Art::Network,
                l("设备列表为空", "No devices"),
                if self.online {
                    l("正在同步设备…", "Syncing devices…")
                } else {
                    l("连接恢复后会自动同步。", "Devices will sync on reconnect.")
                },
            );
            return;
        }
        let owner = txt(&self.session["user"]).to_owned();
        for own in [true, false] {
            let group = peers.iter().filter(|d| (d["user"] == owner) == own);
            let count = group.clone().count();
            if count == 0 {
                continue;
            }
            section(
                ui,
                if own {
                    l("我的设备", "My devices")
                } else {
                    l("好友共享", "Shared by friends")
                },
                count,
            );
            for d in group {
                let me = d["id"] == self.session["id"];
                let online = self.online && d["online"] == true;
                let connected = d["connected"] == true;
                let waiting = d["waiting"] == true;
                let id = txt(&d["id"]);
                let label = txt(&d["label"]);
                let (state, ink) = presence(ui, en, online, d["busy"] == true);
                let (status, color, action) = if me || !online {
                    (state, ink, None)
                } else if !connected && waiting {
                    (
                        l("撤回申请", "Cancel"),
                        ui.visuals().warn_fg_color,
                        Some(l("撤回连接申请", "Cancel request")),
                    )
                } else if !connected {
                    (
                        l("申请连接", "Request"),
                        accent(ui),
                        Some(l("申请连接", "Request access")),
                    )
                } else {
                    let name = match (d["mobile"] == true, d["level"] == 2) {
                        (true, true) => l("给手机留言", "Send a note"),
                        (true, false) => l("查看手机状态", "View phone status"),
                        (false, true) => l("打开远程对话", "Open remote chat"),
                        (false, false) => l("查看对话", "View chat"),
                    };
                    (state, ink, Some(name))
                };
                let detail = if me {
                    l("当前电脑", "This computer").to_owned()
                } else if own && !online {
                    format!("@{}", txt(&d["user"]))
                } else if waiting && !connected {
                    format!(
                        "@{} · {}",
                        txt(&d["user"]),
                        l("待对方同意", "Pending approval")
                    )
                } else {
                    format!("@{} · {}", txt(&d["user"]), access::peer_scope(en, d))
                };
                ui.push_id(("device", id), |ui| {
                    let row = Row {
                        art: if me {
                            Art::Monitor
                        } else {
                            access::device_art(d)
                        },
                        title: label,
                        detail: &detail,
                        status,
                        color,
                        action,
                        expanded: false,
                    };
                    if row.show(ui) {
                        if connected {
                            self.watch(&ctx, id);
                        } else {
                            self.send(
                                &ctx,
                                json!({"op":if waiting{"leave"}else{"connect"},"device":id}),
                            );
                        }
                    }
                });
            }
            if !own {
                helper(
                    ui,
                    l(
                        "每次连接都需要对方同意，最长 30 分钟。",
                        "Each connection needs approval and lasts up to 30 minutes.",
                    ),
                );
            }
        }
    }

    fn friends(&mut self, ui: &mut Ui, en: bool) {
        let ctx = ui.ctx().clone();
        let l = |a, b| tr(en, a, b);
        let sending = self.friend_pending.is_some();
        ui.horizontal(|ui| {
            let width = (ui.available_width() - if en { 102. } else { 87. }).max(88.);
            let enter = ui
                .allocate_ui(vec2(width, 36.), |ui| {
                    self.field(
                        ui,
                        4,
                        l("好友的 codex.rs 账号", "Friend’s codex.rs username"),
                    )
                })
                .inner;
            let label = if sending {
                l("发送中…", "Sending…")
            } else {
                l("加好友", "Add friend")
            };
            if ui
                .add_enabled_ui(
                    self.online && !sending && !self.inputs[4].trim().is_empty(),
                    |ui| button(ui, label, true, false),
                )
                .inner
                || (self.online && enter)
            {
                self.request_friend(&ctx, en);
            }
        });
        let roster = self.data.clone();
        let friends = array(&roster["friends"]);
        let total = friends.iter().filter(|f| f["accepted"] == true).count();
        let pending = friends.len() - total;
        if pending > 0 {
            section(ui, l("好友申请", "Requests"), pending);
            for f in friends.iter().filter(|f| f["accepted"] != true) {
                let user = txt(&f["user"]);
                let incoming = f["incoming"] == true;
                ui.push_id(("request", user), |ui| {
                    card(ui, |ui| {
                        ui.label(RichText::new(format!("@{user}")).strong());
                        ui.add_enabled_ui(self.online, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                if incoming {
                                    if button(ui, l("接受", "Accept"), true, false) {
                                        self.send(&ctx, json!({"op":"accept","user":user}));
                                    }
                                } else {
                                    helper(ui, l("等待对方接受", "Request sent"));
                                }
                                if button(
                                    ui,
                                    if incoming {
                                        l("拒绝", "Decline")
                                    } else {
                                        l("撤回申请", "Withdraw")
                                    },
                                    false,
                                    true,
                                ) {
                                    self.confirm = Some((
                                        format!("@{user}"),
                                        json!({"op":"remove","user":user}),
                                    ));
                                }
                            })
                        });
                    });
                });
            }
        }
        if total == 0 {
            empty(
                ui,
                Art::Chat,
                l("暂无好友", "No friends yet"),
                l(
                    "成为好友可查看在线状态。设备默认不共享。",
                    "Friends can see your presence. Devices stay private until shared.",
                ),
            );
            return;
        }
        let (online, working) = self.presence().unwrap_or_default();
        ui.horizontal_wrapped(|ui| {
            let label = if self.online_only {
                l("显示全部", "Show all")
            } else {
                l("只看在线", "Online only")
            };
            if button(ui, label, false, false) {
                self.online_only = !self.online_only;
            }
            ui.colored_label(
                tint(ui),
                format!("{online}/{total} {}", l("在线", "online")),
            );
            if working > 0 {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    format!("{working} {}", l("人工作中", "working")),
                );
            }
        });
        if self.online_only && online == 0 {
            empty(
                ui,
                Art::Clock,
                l("暂无在线好友", "No friends online"),
                l(
                    "选择“显示全部”可查看离线好友。",
                    "Choose Show all to see offline friends.",
                ),
            );
        }
        for f in friends.iter().filter(|f| f["accepted"] == true) {
            let online = self.online && f["online"] == true;
            if self.online_only && !online {
                continue;
            }
            let user = txt(&f["user"]);
            let (status, color) = presence(ui, en, online, f["working"] == true);
            let id = ui.make_persistent_id(("friend", txt(&self.session["id"]), user));
            ui.push_id(id, |ui| {
                let mut state = CollapsingState::load_with_default_open(
                    &ctx,
                    ui.id().with("permissions"),
                    false,
                );
                let row = Row {
                    art: Art::agent(user),
                    title: &format!("@{user}"),
                    detail: &format!(
                        "{} · {}",
                        l("本机", "This PC"),
                        access::scope(en, false, &f["level"])
                    ),
                    status,
                    color,
                    action: Some(l("管理本机权限", "Manage access")),
                    expanded: state.is_open(),
                };
                if row.show(ui) {
                    state.toggle(ui);
                }
                state.show_body_unindented(ui, |ui| {
                    card(ui, |ui| {
                        ui.strong(l("对方能在本机做什么", "Access to this computer"));
                        ui.add_enabled_ui(self.online, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                for (level, name) in access::choices(en, false).iter().enumerate() {
                                    if button(ui, name, f["level"] == level, false)
                                        && f["level"] != level
                                    {
                                        let b = json!({"op":"grant","user":user,"level":level});
                                        if level == 0 {
                                            self.send(&ctx, b);
                                        } else {
                                            self.confirm = Some((format!("@{user} · {name}"), b));
                                        }
                                    }
                                }
                            })
                        });
                        helper(ui, access::explain(en, false, &f["level"]));
                        helper(ui, access::grant_note(en));
                        if ui
                            .add_enabled_ui(self.online, |ui| {
                                button(ui, l("移除好友", "Remove friend"), false, true)
                            })
                            .inner
                        {
                            self.confirm =
                                Some((format!("@{user}"), json!({"op":"remove","user":user})));
                        }
                    });
                });
            });
        }
    }

    fn account_tab(&mut self, ui: &mut Ui, en: bool) {
        let l = |a, b| tr(en, a, b);
        let user = txt(&self.session["user"]);
        let label = txt(&self.session["label"]);
        let id = ui.make_persistent_id(("copied", user));
        let now = Instant::now();
        let copied = ui
            .data(|d| d.get_temp::<Instant>(id))
            .and_then(|t| t.checked_duration_since(now));
        let title = if let Some(delay) = copied {
            ui.ctx().request_repaint_after(delay);
            l("已复制", "Copied")
        } else {
            l("复制账号", "Copy ID")
        };
        let row = Row {
            art: Art::Avatar,
            title: &format!("@{user}"),
            detail: label,
            status: title,
            color: accent(ui),
            action: Some(l("复制账号", "Copy username")),
            expanded: false,
        };
        if row.show(ui) {
            ui.ctx().copy_text(user.into());
            ui.data_mut(|d| d.insert_temp(id, now + Duration::from_secs(2)));
        }
        let ctx = ui.ctx().clone();
        let bound_email = txt(&self.data["email"]).to_owned();
        let email_status = if self.email_editing {
            l("收起", "Close")
        } else if bound_email.is_empty() {
            l("绑定邮箱", "Bind email")
        } else {
            l("更换邮箱", "Change")
        };
        let email_row = Row {
            art: Art::Globe,
            title: l("绑定邮箱", "Recovery email"),
            detail: if bound_email.is_empty() {
                l(
                    "未绑定 · 绑定后可找回密码",
                    "Not set · Bind for password recovery",
                )
            } else {
                &bound_email
            },
            status: if self.online { email_status } else { "" },
            color: if bound_email.is_empty() {
                ui.visuals().warn_fg_color
            } else {
                accent(ui)
            },
            action: self.online.then_some(email_status),
            expanded: self.email_editing,
        };
        if ui.push_id("account-email", |ui| email_row.show(ui)).inner {
            self.open_email_editor(!self.email_editing);
        }
        if !self.email_editing && !self.email_info.is_empty() {
            skin::info(ui, Self::status_banner(en, &self.email_info));
        }
        if self.email_editing {
            let cooldown = Self::cooldown_left(&ctx, self.email_cooldown);
            card(ui, |ui| {
                ui.strong(if bound_email.is_empty() {
                    l("绑定恢复邮箱", "Bind recovery email")
                } else {
                    l("更换恢复邮箱", "Change recovery email")
                });
                helper(
                    ui,
                    l(
                        "输入新邮箱与当前密码，获取 6 位验证码后完成绑定。",
                        "Enter your new email and current password, then verify the 6-digit code.",
                    ),
                );
                let mut enter_code = false;
                ui.add_enabled_ui(self.online && !self.email_busy, |ui| {
                    ui.label(RichText::new(l("新邮箱地址", "New email")).size(13.));
                    self.field(ui, 7, l("name@example.com", "name@example.com"));
                    ui.label(RichText::new(l("当前密码", "Current password")).size(13.));
                    self.field(
                        ui,
                        1,
                        l("输入当前 codex.rs 密码", "Current codex.rs password"),
                    );
                    ui.horizontal_wrapped(|ui| {
                        let send_label = if self.email_busy && !self.email_sent {
                            l("发送中…", "Sending…").to_owned()
                        } else if cooldown > 0 {
                            if en {
                                format!("Resend ({cooldown}s)")
                            } else {
                                format!("{cooldown} 秒后重发")
                            }
                        } else {
                            l("发送验证码", "Send code").to_owned()
                        };
                        if ui
                            .add_enabled_ui(cooldown == 0, |ui| {
                                button(ui, &send_label, !self.email_sent, false)
                            })
                            .inner
                        {
                            self.request_email_code(&ctx, en);
                        }
                        if !self.email_sent && button(ui, l("取消", "Cancel"), false, false) {
                            self.open_email_editor(false);
                        }
                    });
                    if !self.email_info.is_empty() {
                        skin::info(ui, Self::status_banner(en, &self.email_info));
                    }
                    if self.email_sent {
                        ui.label(RichText::new(l("邮箱验证码", "Verification code")).size(13.));
                        enter_code = self.field(ui, 9, l("6 位数字验证码", "6-digit code"));
                        ui.horizontal_wrapped(|ui| {
                            if button(
                                ui,
                                if self.email_busy {
                                    l("保存中…", "Saving…")
                                } else {
                                    l("确认绑定", "Save email")
                                },
                                true,
                                false,
                            ) || enter_code
                            {
                                self.confirm_email_bind(&ctx, en);
                            }
                            if button(ui, l("取消", "Cancel"), false, false) {
                                self.open_email_editor(false);
                            }
                        });
                    }
                });
            });
        }
        let others = array(&self.data["devices"])
            .iter()
            .filter(|d| d["user"] == self.session["user"] && d["id"] != self.session["id"]);
        let count = others.clone().count();
        if count > 0 {
            section(ui, l("其他已登录设备", "Other signed-in devices"), count);
        }
        for d in others {
            let id = txt(&d["id"]);
            let suffix = id.get(id.len().saturating_sub(6)..).unwrap_or_default();
            let label = txt(&d["label"]);
            let (state, _) = presence(
                ui,
                en,
                self.online && d["online"] == true,
                d["busy"] == true,
            );
            let action = l("退出此设备", "Sign out");
            let row = Row {
                art: access::device_art(d),
                title: label,
                detail: &format!("{state} · #{suffix}"),
                status: if self.online { action } else { "" },
                color: ui.visuals().error_fg_color,
                action: self.online.then_some(action),
                expanded: false,
            };
            if ui.push_id(("device", id), |ui| row.show(ui)).inner {
                self.confirm = Some((
                    format!("{label} · #{suffix}"),
                    json!({"op":"revoke","device":id}),
                ));
            }
        }
        ui.add_space(5.);
        helper(
            ui,
            l(
                "退出登录会结束同步，并撤销该设备的全部共享权限。",
                "Signing out ends sync and revokes that device’s access grants.",
            ),
        );
        if button(ui, l("退出本机", "Sign out here"), false, true) {
            self.confirm = Some((l("退出登录", "Sign out").into(), json!({"op":"logout"})));
        }
    }
}

fn empty(ui: &mut Ui, art: Art, title: &str, description: &str) {
    ui.add_space(18.);
    ui.vertical_centered(|ui| {
        let (slot, _) = ui.allocate_exact_size(Vec2::splat(46.), Sense::hover());
        paint(ui, art, slot.center(), 40., 0.);
        ui.label(RichText::new(title).size(16.).strong());
        helper(ui, description);
    });
}

// Compact, procedural cyber-pixel skyline adapting to dark and light themes.
fn skyline(ui: &mut Ui, elapsed: f32, busy: bool) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 68.), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let dark = ui.visuals().dark_mode;
    let neon = accent(ui);
    let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let mut mesh = Mesh::default();
    let mut block = |x: f32, y: f32, w: f32, h: f32, c: Color32| {
        mesh.add_colored_rect(Rect::from_min_size(rect.min + vec2(x, y), vec2(w, h)), c)
    };
    let w = rect.width();
    let rgb = Color32::from_rgb;
    let (sky_top, sky_bot, far_bldg, near_bldg, tower, star_col, win_a, win_b) = if dark {
        (
            rgb(5, 7, 10),
            rgb(13, 21, 24),
            rgb(20, 29, 36),
            rgb(11, 15, 20),
            rgb(8, 12, 16),
            neon.gamma_multiply(0.55),
            rgb(255, 200, 87),
            rgb(76, 201, 255),
        )
    } else {
        (
            rgb(232, 238, 247),
            rgb(212, 231, 227),
            rgb(176, 194, 210),
            rgb(142, 164, 184),
            rgb(76, 98, 122),
            neon.gamma_multiply(0.45),
            rgb(255, 244, 198),
            rgb(225, 246, 255),
        )
    };
    for i in 0..9 {
        block(
            0.,
            8. * i as f32,
            w,
            8.,
            sky_top.lerp_to_gamma(sky_bot, i as f32 / 8.),
        );
    }
    for i in 0..(w / 17.) as i32 {
        block(
            (i * 43 % w as i32) as f32,
            (i * i * 27 % 28 + 4) as f32,
            2.,
            2.,
            star_col,
        );
    }
    for i in 0..(w / 20.) as i32 + 1 {
        let h = (i * 37 % 17 + 20) as f32;
        let x = i as f32 * 20.;
        block(x, 68. - h, 20., h, far_bldg);
        let h = (i * 13 % 19 + 8) as f32;
        block(x, 68. - h, 20., h, near_bldg);
        for row in 0..(h / 6.) as i32 {
            for col in 0..3 {
                if (row * 7 + col * 13 + i * 23) % 5 > 2 {
                    block(
                        x + 3. + 5. * col as f32,
                        71. - h + row as f32 * 6.,
                        3.,
                        2.,
                        if i % 3 == 0 { win_a } else { win_b },
                    );
                }
            }
        }
    }
    let x = (w * 0.32).round();
    block(x - 2., 14., 4., 44., tower);
    block(x - 5., 24., 10., 3., tower);
    for i in 0..8 {
        for sign in [-1., 1.] {
            block(
                x - 2. + i as f32 * 2. * sign,
                25. + i as f32 * 5.,
                4.,
                6.,
                tower,
            );
        }
    }
    let animate = ui.style().animation_time > 0.;
    let phase = if animate && busy {
        ui.input(|i| i.time as f32).fract()
    } else {
        elapsed.min(1.)
    };
    for i in 0..3 {
        let d = i as f32 * 6.;
        let glow = (phase * 4. - i as f32).clamp(0., 1.);
        for sign in [-1., 1.] {
            for step in -2..=2i32 {
                block(
                    x - 1. + sign * (10. + d - step.abs() as f32 * 2.),
                    14. + step as f32 * 2.5,
                    2.,
                    2.5,
                    edge(ui).lerp_to_gamma(neon, glow),
                );
            }
        }
    }
    block(x - 3., 12., 6., 6., neon);
    p.add(mesh);
    frame(&p, rect, Color32::TRANSPARENT, Stroke::new(1_f32, edge(ui)));
    if animate && (busy || elapsed < 1.) {
        ui.ctx().request_repaint_after(Duration::from_millis(33));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_contacts_are_operable_at_minimum_width_without_implicit_grants() {
        let ctx = Context::default();
        ctx.style_mut(|s| s.animation_time = 0.);
        let mut link = Link::new(V::Null, false);
        let (tx, mut rx) = tokio::sync::mpsc::channel(4);
        let (_, events) = std::sync::mpsc::sync_channel(1);
        link.net = Some(Transport { tx, events });
        link.account(json!({"user":"a","id":"local","token":"test"}));
        link.update_roster(
            json!({"friends":[{"user":"nova","accepted":true,"online":true,"level":0}]}),
        );
        let draw = |link: &mut Link, events| {
            ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(350., 650.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default()
                        .frame(Frame::NONE.inner_margin(16))
                        .show(ctx, |ui| link.show(ui, true));
                },
            )
        };
        for title in [
            "Friends", "@nova", "Control", "Cancel", "Account", "Copy ID",
        ] {
            draw(&mut link, vec![]);
            let pos = draw(&mut link, vec![])
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    Shape::Text(g) if g.galley.text() == title => {
                        Some(g.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing {title}"));
            for pressed in [true, false] {
                let out = draw(
                    &mut link,
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: PointerButton::Primary,
                            pressed,
                            modifiers: Modifiers::NONE,
                        },
                    ],
                );
                if title == "Copy ID" && !pressed {
                    assert!(
                        out.platform_output
                            .commands
                            .iter()
                            .any(|cmd| matches!(cmd,OutputCommand::CopyText(t) if t=="a"))
                    );
                }
            }
            if title == "Control" {
                assert_eq!(link.confirm.as_ref().unwrap().1["level"], 2);
            }
            assert!(rx.try_recv().is_err());
        }
        assert!(link.confirm.is_none());
    }
}
