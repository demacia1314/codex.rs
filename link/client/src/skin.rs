//! One set of pixel controls, with hit targets independent from animated paint.
use super::*;

fn ink(ui: &Ui) -> Color32 {
    ui.visuals().text_color()
}
fn border(ui: &Ui) -> Color32 {
    ui.visuals().widgets.noninteractive.bg_stroke.color
}
fn hover(ui: &Ui, r: &Response) -> (f32, f32) {
    let t = ui.style().animation_time;
    let over =
        ui.ctx()
            .animate_bool_with_time(r.id.with("lit"), r.hovered() || r.has_focus(), t * 0.75);
    let down =
        ui.ctx()
            .animate_bool_with_time(r.id.with("down"), r.is_pointer_button_down_on(), t * 0.38);
    (over, down)
}

fn filled(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(6, 33, 24)
    } else {
        Color32::WHITE
    }
}

pub(super) fn button(ui: &mut Ui, text: &str, primary: bool) -> bool {
    let font = FontId::proportional(14.5);
    let label = ui.painter().layout_no_wrap(text.to_string(), font, ink(ui));
    let width = (label.size().x + 30.).max(56.);
    let (rect, r) = ui.allocate_exact_size(vec2(width, 42.), Sense::click());
    let (over, down) = hover(ui, &r);
    let tint = tint(ui);
    let bg = ui.visuals().faint_bg_color;
    let fill = if primary {
        tint.lerp_to_gamma(ink(ui), over * 0.12)
    } else {
        bg.lerp_to_gamma(tint, 0.025 + 0.075 * over)
    };
    let line = if primary {
        tint
    } else {
        border(ui).lerp_to_gamma(tint, over * 0.75)
    };
    let rect = rect.shrink2(vec2(0., 1.)).shrink(down * 1.5);
    panel(ui.painter(), rect, fill, Stroke::new(1_f32, line));
    let c = if primary {
        filled(ui)
    } else {
        ink(ui).lerp_to_gamma(tint, over)
    };
    ui.painter().galley_with_override_text_color(
        rect.center() - label.size() * 0.5 + vec2(0., down),
        label,
        c,
    );
    r.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), text));
    r.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

pub(super) fn card(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    let p = ui.painter().clone();
    let under = p.add(Shape::Noop);
    let area = Frame::new()
        .inner_margin(14)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            content(ui);
        })
        .response
        .rect;
    if ui.is_rect_visible(area) {
        p.set(
            under,
            pixel::panel_shape(
                &p,
                area,
                ui.visuals().faint_bg_color,
                Stroke::new(1_f32, border(ui)),
            ),
        );
    }
    ui.add_space(3.);
}

pub(super) fn field(
    ui: &mut Ui,
    art: Art,
    display: &str,
    hint: &str,
    empty: bool,
    multiline: bool,
) -> bool {
    let width = ui.available_width();
    let mut job = egui::text::LayoutJob::simple(
        display.to_owned(),
        FontId::proportional(15.),
        Color32::PLACEHOLDER,
        (width - 56.).max(1.),
    );
    job.wrap.max_rows = if multiline && !empty { 3 } else { 1 };
    job.wrap.break_anywhere = !multiline;
    let text = ui.painter().layout_job(job);
    let height = (text.size().y + 28.).max(48.);
    let (rect, r) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    let (over, down) = hover(ui, &r);
    let bg = ui.visuals().extreme_bg_color;
    let line = border(ui).lerp_to_gamma(tint(ui), over);
    let p = ui.painter();
    panel(
        p,
        rect.shrink(down),
        bg.lerp_to_gamma(tint(ui), down * 0.06),
        Stroke::new(1_f32, line),
    );
    paint(ui, art, rect.left_center() + vec2(22., 0.), 22., over);
    if !empty {
        let caption = hint.split(" · ").next().unwrap_or(hint);
        let helper = WidgetText::from(RichText::new(caption).size(11.)).into_galley(
            ui,
            Some(TextWrapMode::Truncate),
            (rect.width() - 56.).max(1.),
            TextStyle::Body,
        );
        p.galley(
            rect.left_top() + vec2(43., 6.),
            helper,
            ui.visuals().weak_text_color(),
        );
    }
    let color = if empty {
        ui.visuals().weak_text_color()
    } else {
        ink(ui)
    };
    p.galley(
        rect.left_center() + vec2(43., if empty { 0. } else { 7. } - text.size().y * 0.5),
        text,
        color,
    );
    r.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), hint));
    r.on_hover_cursor(CursorIcon::Text).clicked()
}

pub(super) fn notice(ui: &mut Ui, en: bool, message: &str) {
    let text = if en {
        message
    } else {
        match message {
            "Session expired" => "登录已过期，请重新登录",
            "Connection lost · reconnecting" => "连接中断，正在重连",
            "Could not reach Link. Check your connection and try again." => {
                "暂时无法连接，请检查网络后重试"
            }
            "Check username and password" => "请检查账号和密码",
            "Username unavailable" => "此账号不可用，请更换账号",
            "Invalid or expired invitation" => "邀请码无效或已过期",
            "Slow down and try again" => "操作过于频繁，请稍后重试",
            "Friend request unavailable" => "无法发送申请，请核对好友账号",
            "Device offline" => "设备已离线",
            "Permission denied" => "没有此操作的权限",
            "Busy · retry" => "正在忙，请稍后重试",
            _ => message,
        }
    };
    let c = ui.visuals().error_fg_color;
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(3., 16.), Sense::hover());
        ui.painter().rect_filled(r, 0, c);
        ui.add(Label::new(RichText::new(text).size(14.).color(c)).wrap());
    });
}

pub(super) fn heading(ui: &mut Ui, name: &str) {
    ui.add_space(4.);
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(4., 17.), Sense::hover());
        ui.painter().rect_filled(rect, 0, tint(ui));
        ui.add(Label::new(RichText::new(name).size(19.).strong()).wrap());
    });
}

/// A full-width row with a fixed hit rectangle while feedback animates.
fn thread_row(
    ui: &mut Ui,
    id: Id,
    label: &str,
    art: Art,
    selected: bool,
    disclosure: bool,
) -> bool {
    let (_, rect) = ui.allocate_space(vec2(ui.available_width(), 44.));
    let r = ui.interact(rect, id, Sense::click());
    let (over, down) = hover(ui, &r);
    let p = ui.painter();
    let mint = tint(ui);
    let fg = if selected {
        mint
    } else {
        ink(ui).lerp_to_gamma(mint, over)
    };
    let bg = ui
        .visuals()
        .faint_bg_color
        .lerp_to_gamma(mint, if selected { 0.10 } else { over * 0.05 });
    panel(
        p,
        rect.shrink(down),
        bg,
        Stroke::new(
            1_f32,
            if selected {
                mint.gamma_multiply(0.50)
            } else {
                border(ui)
            },
        ),
    );
    paint(ui, art, rect.left_center() + vec2(21., 0.), 22., over);
    let name = WidgetText::from(RichText::new(label).size(14.5)).into_galley(
        ui,
        Some(TextWrapMode::Truncate),
        (rect.width() - 72.).max(1.),
        TextStyle::Body,
    );
    p.galley(
        rect.left_center() + vec2(41., down - 0.5 * name.size().y),
        name,
        fg,
    );
    if disclosure {
        let progress = ui.ctx().animate_bool(r.id.with("caret"), selected);
        for i in -2..=2i32 {
            let point = rect.right_center()
                + vec2(
                    -18. + i as f32 * 2.,
                    (1. - i.abs() as f32) * 2. * (1. - 2. * progress),
                );
            p.rect_filled(Rect::from_center_size(point, Vec2::splat(2.5)), 0, fg);
        }
    } else if selected {
        p.rect_filled(
            Rect::from_center_size(rect.right_center() - vec2(16., 0.), Vec2::splat(6.)),
            0,
            mint,
        );
    }
    r.widget_info(|| {
        WidgetInfo::selected(
            WidgetType::SelectableLabel,
            ui.is_enabled(),
            selected,
            label,
        )
    });
    r.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

pub(super) fn thread_menu(ui: &mut Ui, en: bool, device: &str, view: &V) -> Option<String> {
    let id = ui.make_persistent_id(("threads", device));
    let mut state =
        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false);
    let title = tr(en, "切换主机会话", "Switch host conversation");
    if thread_row(ui, id.with("tab"), title, Art::Chat, state.is_open(), true) {
        state.toggle(ui);
    }
    let mut choice = None;
    state.show_body_unindented(ui, |ui| {
        let threads = array(&view["threads"]);
        if threads.is_empty() {
            ui.weak(tr(en, "暂无其他会话", "No other conversations"));
        }
        for item in threads {
            let key = txt(&item["id"]);
            if key.is_empty() {
                continue;
            }
            let active = item["id"] == view["thread"];
            let label = match txt(&item["title"]) {
                "" => tr(en, "新对话", "New chat"),
                title => title,
            };
            if thread_row(ui, id.with(("item", key)), label, Art::Files, active, false) {
                if !active {
                    choice = Some(key.to_owned());
                }
                ui.close();
            }
        }
    });
    choice
}

pub(super) fn identity(ui: &mut Ui, art: Art, title: &str, secondary: &str) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(40., 44.), Sense::hover());
        paint(ui, art, rect.center(), 35., 0.);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 3.;
            ui.label(RichText::new(title).strong().size(17.));
            ui.label(
                RichText::new(secondary)
                    .size(13.)
                    .color(ui.visuals().weak_text_color()),
            );
        });
    });
}

pub(super) fn editor(ui: &mut Ui, art: Art, edit: TextEdit<'_>, hint: &str) {
    let p = ui.painter().clone();
    let bg = p.add(Shape::Noop);
    let r = ui.add(
        edit.frame(false)
            .margin(Margin {
                left: 42,
                right: 10,
                top: 12,
                bottom: 12,
            })
            .desired_width(f32::INFINITY),
    );
    let (over, _) = hover(ui, &r);
    let line = border(ui).lerp_to_gamma(tint(ui), over);
    p.set(
        bg,
        pixel::panel_shape(
            &p,
            r.rect,
            ui.visuals().extreme_bg_color,
            Stroke::new(1_f32, line),
        ),
    );
    paint(ui, art, r.rect.left_center() + vec2(21., 0.), 22., over);
    r.on_hover_text(hint);
}

pub(super) fn activity(ui: &mut Ui, en: bool, online: bool, working: bool, me: bool) {
    let (color, label) = if !online {
        (ui.visuals().weak_text_color(), tr(en, "离线", "Offline"))
    } else if working {
        (ui.visuals().warn_fg_color, tr(en, "工作中", "Working"))
    } else {
        (tint(ui), tr(en, "在线", "Online"))
    };
    ui.horizontal(|ui| {
        let (slot, _) = ui.allocate_exact_size(vec2(18., 16.), Sense::hover());
        if online && working {
            if ui.is_rect_visible(slot) {
                let t = if ui.style().animation_time > 0. {
                    ui.ctx().request_repaint_after(Duration::from_millis(33));
                    ui.input(|i| i.time as f32) * 6.
                } else {
                    0.
                };
                for i in 0..4 {
                    let h = 8. + 4. * (t - 1.6 * i as f32).sin();
                    ui.painter().rect_filled(
                        Rect::from_min_size(
                            slot.left_bottom() + vec2(4. * i as f32, -h),
                            vec2(3., h),
                        ),
                        0,
                        color,
                    );
                }
            }
        } else {
            ui.painter().rect_filled(
                Rect::from_center_size(slot.center(), Vec2::splat(8.)),
                0,
                color,
            );
        }
        ui.colored_label(
            color,
            if me {
                format!("{} · {label}", tr(en, "本机", "This device"))
            } else {
                label.to_owned()
            },
        );
    });
}

pub(super) fn header(ui: &mut Ui, signed: bool, online: bool, en: bool, pin: Option<&mut bool>) {
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), 46.), Sense::hover());
    let p = ui.painter();
    let mut area = area;
    if let Some(pin) = pin {
        let hit = Rect::from_center_size(area.right_center() - vec2(16., 0.), Vec2::splat(32.));
        area.max.x -= 40.;
        let r = ui.interact(hit, Id::new("link-pin"), Sense::click());
        if r.clicked() {
            *pin = !*pin;
        }
        let (over, down) = hover(ui, &r);
        let active = ui.ctx().animate_bool(r.id.with("pinned"), *pin);
        let c = ui
            .visuals()
            .weak_text_color()
            .lerp_to_gamma(tint(ui), active.max(over));
        panel(
            p,
            hit.shrink(down),
            c.gamma_multiply(0.09 + over * 0.06),
            Stroke::new(1_f32, c.gamma_multiply(0.35)),
        );
        let center = hit.center() + vec2(0., down + active - 1.);
        for (x, y, w, h) in [
            (-5., -7., 10., 2.),
            (-3., -5., 6., 5.),
            (-5., 0., 10., 2.),
            (-1., 2., 2., 6.),
        ] {
            p.rect_filled(Rect::from_min_size(center + vec2(x, y), vec2(w, h)), 0, c);
        }
        let hint = if *pin {
            tr(en, "取消置顶", "Unpin window")
        } else {
            tr(en, "窗口置顶", "Always on top")
        };
        r.widget_info(|| WidgetInfo::selected(WidgetType::SelectableLabel, true, *pin, hint));
        r.on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(hint);
    }
    let left = area.left_center();
    paint(ui, Art::Prompt, left + vec2(17., 0.), 35., 0.);
    let font = FontId::monospace(23.);
    let a = p.text(
        left + vec2(42., 0.),
        Align2::LEFT_CENTER,
        "codex",
        font.clone(),
        ink(ui),
    );
    let b = p.text(
        a.right_center(),
        Align2::LEFT_CENTER,
        ".rs",
        font,
        if ui.visuals().dark_mode {
            Color32::from_rgb(255, 136, 85)
        } else {
            Color32::from_rgb(166, 60, 9)
        },
    );
    let mint = tint(ui);
    if !signed || area.width() > 300. {
        p.text(
            b.right_center() + vec2(10., 1.),
            Align2::LEFT_CENTER,
            "LINK",
            FontId::monospace(14.),
            mint,
        );
    }
    if signed {
        let color = if online {
            mint
        } else {
            ui.visuals().warn_fg_color
        };
        let label = if online {
            tr(en, "在线", "Online")
        } else {
            tr(en, "重连中", "Reconnecting")
        };
        let right = area.right_center() - vec2(2., 0.);
        let text = p.layout_no_wrap(label.into(), FontId::proportional(13.), color);
        let mut pos = right - vec2(5., 0.);
        if area.width() > text.size().x + 226. {
            pos.x -= text.size().x + 9.;
            p.galley(
                right - vec2(text.size().x, text.size().y * 0.5),
                text,
                color,
            );
        }
        p.rect_filled(
            Rect::from_center_size(pos, Vec2::splat(12.)),
            1,
            color.gamma_multiply(0.15),
        );
        p.rect_filled(Rect::from_center_size(pos, Vec2::splat(6.)), 0, color);
    }
}

pub(super) fn tabs(ui: &mut Ui, en: bool, selected: &mut usize) {
    let (bar, row) = ui.allocate_exact_size(vec2(ui.available_width(), 50.), Sense::hover());
    let step = bar.width() / 3.;
    let mint = tint(ui);
    let items = [
        (Art::Monitor, tr(en, "设备", "Devices")),
        (Art::Chat, tr(en, "好友", "Friends")),
        (Art::Avatar, tr(en, "我的", "Account")),
    ];
    for (i, (art, title)) in items.into_iter().enumerate() {
        let hit = Rect::from_min_size(
            bar.min + vec2(step * i as f32, 0.),
            vec2(step, bar.height()),
        );
        let r = ui.interact(hit, row.id.with(i), Sense::click());
        let (over, down) = hover(ui, &r);
        if r.clicked() {
            *selected = i;
        }
        let active = ui.ctx().animate_bool(r.id.with("selected"), i == *selected);
        let color = ui
            .visuals()
            .weak_text_color()
            .lerp_to_gamma(mint, active.max(over * 0.5));
        let name = ui
            .painter()
            .layout_no_wrap(title.into(), FontId::proportional(14.5), color);
        let show = step >= name.size().x + 32.;
        let center = hit.center() + vec2(0., down - 1.);
        if show {
            paint(
                ui,
                art,
                center - vec2(name.size().x * 0.5 + 3., 0.),
                22.,
                active + over * 0.3,
            );
        }
        ui.painter().galley(
            center - name.size() * 0.5 + vec2(if show { 14. } else { 0. }, 0.),
            name,
            color,
        );
        r.widget_info(|| {
            WidgetInfo::selected(
                WidgetType::SelectableLabel,
                ui.is_enabled(),
                i == *selected,
                title,
            )
        });
        r.on_hover_cursor(CursorIcon::PointingHand);
    }
    let progress = ui.ctx().animate_value_with_time(
        row.id.with("rail"),
        *selected as f32,
        ui.style().animation_time * 1.35,
    );
    ui.painter()
        .hline(bar.x_range(), bar.bottom(), Stroke::new(1_f32, border(ui)));
    let x = bar.left() + step * (0.5 + progress);
    ui.painter().rect_filled(
        Rect::from_center_size(pos2(x, bar.bottom() - 1.), vec2(step * 0.72, 3.)),
        0,
        mint,
    );
}

pub(super) fn enter(ui: &mut Ui, page: Id) -> f32 {
    let id = Id::new("link-enter");
    let now = ui.input(|i| i.time);
    let start = ui.data_mut(|d| {
        let state = d.get_temp_mut_or_insert_with(id, || (page, now));
        if state.0 != page {
            *state = (page, now)
        }
        state.1
    });
    let elapsed = (now - start) as f32;
    if ui.style().animation_time <= 0. {
        return 1.;
    }
    let t = (elapsed / 0.18).clamp(0., 1.);
    if t < 1. {
        ui.multiply_opacity(1. - 0.6 * (1. - t).powi(3));
        ui.ctx().request_repaint();
    }
    elapsed
}

pub(super) fn scene(ui: &mut Ui, elapsed: f32, busy: bool) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 78.), Sense::hover());
    let p = ui.painter();
    let phase = if busy {
        ui.input(|i| i.time as f32).fract()
    } else {
        elapsed.min(1.)
    };
    let mint = tint(ui);
    let muted = ui.visuals().panel_fill.lerp_to_gamma(mint, 0.17);
    let center = r.center();
    for x in 0..(r.width() / 15.) as usize {
        for y in 0..5 {
            p.rect_filled(
                Rect::from_center_size(
                    pos2(
                        r.left() + 7. + 15. * x as f32,
                        center.y + 15. * (y as f32 - 2.),
                    ),
                    Vec2::splat(1.),
                ),
                0,
                muted,
            );
        }
    }
    paint(ui, Art::Terminal, center - vec2(79., 0.), 56., 0.);
    paint(ui, Art::Phone, center + vec2(79., 0.), 56., 0.);
    for i in 0..9 {
        let lit = (1. - (phase * 10. - i as f32).abs() * 0.6).max(0.);
        let pos = center + vec2((i as f32 - 4.) * 11., -1.);
        p.rect_filled(
            Rect::from_center_size(pos, Vec2::splat(4. + 2. * lit)),
            0,
            muted.lerp_to_gamma(mint, 0.28 + 0.7 * lit),
        );
    }
    if (busy || elapsed < 1.) && ui.style().animation_time > 0. {
        ui.ctx().request_repaint_after(Duration::from_millis(32));
    }
}
