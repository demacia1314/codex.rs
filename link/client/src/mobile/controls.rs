//! Pixel-aligned painting. Hit rectangles never move with their press animation.
use super::*;
use egui::emath::GuiRounding;

pub(super) struct Palette {
    pub(super) face: Color32,
    pub(super) raised: Color32,
    pub(super) edge: Color32,
    pub(super) text: Color32,
    pub(super) sub: Color32,
    pub(super) mint: Color32,
    pub(super) gold: Color32,
    pub(super) rose: Color32,
    pub(super) sky: Color32,
    pub(super) ink: Color32,
}
pub(super) const NIGHT: Palette = Palette {
    face: Color32::from_rgb(13, 16, 21),
    raised: Color32::from_rgb(21, 26, 34),
    edge: Color32::from_rgb(38, 47, 61),
    text: Color32::from_rgb(240, 244, 248),
    sub: Color32::from_rgb(142, 155, 170),
    mint: Color32::from_rgb(53, 237, 150),
    gold: Color32::from_rgb(255, 200, 87),
    rose: Color32::from_rgb(255, 107, 132),
    sky: Color32::from_rgb(76, 201, 255),
    ink: Color32::from_rgb(4, 26, 18),
};
const DAY: Palette = Palette {
    face: Color32::from_rgb(255, 255, 255),
    raised: Color32::from_rgb(234, 238, 245),
    edge: Color32::from_rgb(205, 213, 227),
    text: Color32::from_rgb(20, 25, 38),
    sub: Color32::from_rgb(85, 97, 120),
    mint: Color32::from_rgb(0, 120, 90),
    gold: Color32::from_rgb(154, 88, 0),
    rose: Color32::from_rgb(196, 37, 72),
    sky: Color32::from_rgb(21, 96, 184),
    ink: Color32::from_rgb(255, 255, 255),
};
pub(super) fn palette(ui: &Ui) -> &'static Palette {
    if ui.visuals().dark_mode { &NIGHT } else { &DAY }
}
pub(super) fn surface(p: &Painter, r: Rect, fill: Color32, stroke: Stroke) {
    desktop::frame(p, r, fill, stroke);
}

pub(super) fn space(ui: &mut Ui, h: f32) -> Rect {
    ui.allocate_space(vec2(ui.available_width(), h)).1
}
pub(super) fn area(ui: &mut Ui, r: Rect, key: impl std::hash::Hash) -> Ui {
    let mut child = ui.new_child(
        UiBuilder::new()
            .id_salt(key)
            .max_rect(r)
            .layout(Layout::top_down(Align::Min)),
    );
    child.set_clip_rect(ui.clip_rect().intersect(r));
    child
}
pub(super) fn block(p: &Painter, at: Pos2, w: f32, h: f32, color: Color32) {
    let rect = Rect::from_min_size(at, vec2(w, h)).round_to_pixels(p.pixels_per_point());
    p.rect_filled(rect, 0, color);
}
pub(super) fn rule(ui: &Ui, at: Pos2, len: f32) {
    block(ui.painter(), at, len, 1., palette(ui).edge);
}
pub(super) fn line(ui: &Ui, at: Pos2, width: f32, text: &str, size: f32, color: Color32) {
    if width <= 0. || text.is_empty() {
        return;
    }
    let mut job =
        text::LayoutJob::simple_singleline(text.to_owned(), FontId::proportional(size), color);
    job.wrap = text::TextWrapping::truncate_at_width(width);
    let g = ui.painter().layout_job(job);
    ui.painter()
        .galley(at - vec2(0., g.size().y * 0.5), g, color);
}
pub(super) fn center(ui: &Ui, r: Rect, label: &str, size: f32, color: Color32) {
    if label.is_empty() {
        return;
    }
    let layout = |points| {
        WidgetText::from(RichText::new(label).size(points).color(color)).into_galley(
            ui,
            Some(TextWrapMode::Truncate),
            r.width().max(1.),
            TextStyle::Body,
        )
    };
    let mut g = layout(size);
    // A local typeface may be wider. Try a smaller single line for short
    // controls only. Never shrink message text or long filenames to fit.
    if g.elided && size > 12.5 && label.len() <= 32 {
        g = layout((size - 2.).max(12.5));
    }
    ui.painter().galley(r.center() - g.size() * 0.5, g, color);
}
pub(super) fn body(ui: &mut Ui, text: &str, size: f32, color: Color32) {
    ui.add(
        Label::new(RichText::new(text).size(size).color(color))
            .wrap()
            .selectable(false),
    );
}
pub(super) fn tick(ui: &Ui) -> f32 {
    if ui.style().animation_time <= 0. {
        return 0.;
    }
    ui.ctx().request_repaint();
    ui.input(|i| (i.time % 120.) as f32)
}
pub(super) fn dots(ui: &Ui, at: Pos2, c: Color32) {
    let t = tick(ui) * 6.;
    for i in 0..3 {
        let phase = (t - i as f32 * 1.2).cos() * 0.5 + 0.5;
        block(
            ui.painter(),
            at + vec2(i as f32 * 8. - 10., -2. - 3. * phase),
            4.,
            4.,
            c.gamma_multiply(0.48 + 0.52 * phase),
        );
    }
}
pub(super) fn hit(
    ui: &Ui,
    r: Rect,
    key: impl std::hash::Hash,
    label: &str,
    enabled: bool,
) -> (bool, f32) {
    let id = ui.make_persistent_id(key);
    let rsp = ui.interact(
        r,
        id,
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    rsp.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, label));
    let pressed = ui.ctx().animate_bool_with_time(
        id.with("down"),
        rsp.is_pointer_button_down_on(),
        ui.style().animation_time * 0.55,
    );
    (enabled && rsp.clicked(), pressed)
}
pub(super) fn arrow(ui: &Ui, center: Pos2, dir: Vec2, c: Color32) {
    for i in -2i32..=2 {
        block(
            ui.painter(),
            center + dir * (2. - 2. * i.abs() as f32) + dir.rot90() * (i as f32 * 2.)
                - vec2(1., 1.),
            2.4,
            2.4,
            c,
        );
    }
}
pub(super) fn chip(ui: &Ui, r: Rect, title: &str, c: Color32) {
    let p = palette(ui);
    surface(
        ui.painter(),
        r,
        p.face.lerp_to_gamma(c, 0.11),
        Stroke::new(1_f32, c.gamma_multiply(0.45)),
    );
    center(ui, r.shrink(2.), title, 12., c);
}
#[derive(Clone, Copy)]
pub(super) enum Tone {
    Solid,
    Subtle,
    Danger,
    Text,
}
pub(super) fn recent_send(ui: &Ui, started: Instant) -> bool {
    let delay = Duration::from_millis(300).saturating_sub(started.elapsed());
    if delay.is_zero() {
        return false;
    }
    ui.ctx().request_repaint_after(delay);
    true
}

// Keep the hit target fixed when the in-flight turn changes the primary
// action. A release on a newly swapped control cannot stop the next turn.
pub(super) fn compose_action(
    ui: &Ui,
    r: Rect,
    key: impl std::hash::Hash,
    en: bool,
    stop: bool,
    enabled: bool,
) -> bool {
    let label = if stop {
        tr(en, "停止", "Stop")
    } else {
        tr(en, "发送", "Send")
    };
    let (tap, press) = hit(ui, r, (key, stop), label, enabled);
    let p = palette(ui);
    let color = if stop { p.rose } else { p.mint };
    let bg = if enabled {
        color.lerp_to_gamma(p.ink, press * 0.14)
    } else {
        p.raised
    };
    let fg = if !enabled {
        p.sub
    } else if stop && ui.visuals().dark_mode {
        Color32::from_rgb(42, 12, 23)
    } else {
        p.ink
    };
    let rect = r.shrink2(vec2(1. + press, 5. + press));
    surface(
        ui.painter(),
        rect,
        bg,
        Stroke::new(1_f32, if enabled { bg } else { p.edge }),
    );
    if enabled {
        block(
            ui.painter(),
            rect.left_bottom() + vec2(1., -2.),
            (rect.width() - 2.).max(0.),
            2.,
            fg.gamma_multiply(0.28),
        );
    }
    let c = rect.left_center() + vec2(13., 0.);
    if stop {
        block(ui.painter(), c - vec2(5., 5.), 10., 10., fg);
    } else {
        arrow(ui, c - vec2(0., 3.), -Vec2::Y, fg);
        block(ui.painter(), c - vec2(1., 3.), 2., 10., fg);
    }
    center(ui, r.with_min_x(r.left() + 18.), label, 13.5, fg);
    tap
}

pub(super) fn action(
    ui: &Ui,
    r: Rect,
    key: impl std::hash::Hash,
    label: &str,
    tone: Tone,
    enabled: bool,
) -> bool {
    let (clicked, press) = hit(ui, r, key, label, enabled);
    let p = palette(ui);
    let (bg, fg, border) = match tone {
        Tone::Solid => (p.mint, p.ink, p.mint),
        Tone::Danger => (
            p.face.lerp_to_gamma(p.rose, 0.12),
            p.rose,
            p.rose.gamma_multiply(0.48),
        ),
        Tone::Subtle => (p.raised, p.text, p.edge),
        Tone::Text => (Color32::TRANSPARENT, p.mint, Color32::TRANSPARENT),
    };
    let rect = r.shrink2(vec2(press, 1. + press));
    let (bg, fg, stroke) = if enabled {
        let fill = if bg == Color32::TRANSPARENT {
            fg.gamma_multiply(press * 0.10)
        } else {
            bg.lerp_to_gamma(fg, press * 0.14)
        };
        let stroke = if border == Color32::TRANSPARENT {
            Stroke::NONE
        } else {
            Stroke::new(1_f32, border.lerp_to_gamma(fg, press * 0.35))
        };
        (fill, fg, stroke)
    } else {
        (
            p.face,
            p.sub,
            if matches!(tone, Tone::Text) {
                Stroke::NONE
            } else {
                Stroke::new(1_f32, p.edge.gamma_multiply(0.75))
            },
        )
    };
    surface(ui.painter(), rect, bg, stroke);
    if matches!(tone, Tone::Solid) && enabled {
        block(
            ui.painter(),
            rect.left_bottom() + vec2(1., -2.),
            (rect.width() - 2.).max(0.),
            2.,
            p.ink.gamma_multiply(0.32),
        );
    }
    center(ui, r.shrink2(vec2(4., 0.)), label, 15.5, fg);
    clicked
}
pub(super) fn pair(r: Rect) -> [Rect; 2] {
    [
        r.with_max_x(r.center().x - 4.),
        r.with_min_x(r.center().x + 4.),
    ]
}
pub(super) fn split(r: Rect, right: f32) -> [Rect; 2] {
    [
        r.with_max_x(r.right() - right - 8.),
        r.with_min_x(r.right() - right),
    ]
}

// Reserve exactly the same wrapped height in the footer and field. Limit
// preview rows; Android's full editor retains the entire draft.
fn preview(ui: &Ui, text: &str, w: f32) -> std::sync::Arc<Galley> {
    let mut job = text::LayoutJob::simple(
        text.to_owned(),
        FontId::proportional(16.),
        palette(ui).text,
        (w - 24.).max(1.),
    );
    job.wrap.max_rows = if ui.ctx().content_rect().height() < 410. {
        1
    } else {
        3
    };
    ui.painter().layout_job(job)
}
pub(super) fn draft_height(ui: &Ui, text: &str, w: f32) -> f32 {
    if text.is_empty() {
        50.
    } else {
        (preview(ui, text, w).size().y + 20.).max(50.)
    }
}

pub(crate) fn input(
    ui: &mut Ui,
    id: usize,
    art: Art,
    val: &str,
    hint: &str,
    empty: bool,
    accent: Option<Color32>,
) -> bool {
    let h = match id {
        0..=3 => 58.,
        5 => ui.available_height().clamp(50., 150.),
        _ => 50.,
    };
    let r = space(ui, h);
    let (clicked, press) = hit(ui, r, ("input", id), hint, ui.is_enabled());
    let rect = r.shrink2(vec2(press, 1. + press));
    if id != 5 {
        let p = palette(ui);
        surface(
            ui.painter(),
            rect,
            p.face.lerp_to_gamma(p.mint, press * 0.07),
            Stroke::new(
                1_f32,
                if let Some(tone) = accent {
                    p.edge.lerp_to_gamma(tone, 0.64 + 0.36 * press)
                } else {
                    p.edge.lerp_to_gamma(p.mint, press)
                },
            ),
        );
    } else if press > 0. {
        surface(
            ui.painter(),
            rect,
            accent
                .unwrap_or(palette(ui).mint)
                .gamma_multiply(0.065 * press),
            Stroke::NONE,
        );
    }
    if id == 5 {
        let left = 12.;
        let start = r.left_center() + vec2(left, 0.);
        if empty {
            line(
                ui,
                start,
                r.width() - left - 10.,
                hint,
                14.,
                palette(ui).sub,
            );
        } else {
            let g = preview(ui, val, r.width());
            ui.painter()
                .galley(start - vec2(0., g.size().y * 0.5), g, palette(ui).text);
        }
        return clicked;
    }
    let caption = hint.split(" · ").next().unwrap_or(hint);
    let rich = id <= 3;
    let mut at = r.left_center() + vec2(if rich { 50. } else { 44. }, 0.);
    let w = r.width() - if rich { 76. } else { 54. };
    let icon_at = r.left_center() + vec2(if rich { 25. } else { 22. }, 0.);
    if rich {
        surface(
            ui.painter(),
            Rect::from_center_size(icon_at, vec2(32., 32.)),
            palette(ui).raised,
            Stroke::new(1_f32, palette(ui).edge),
        );
    }
    paint(ui, art, icon_at, 22., press);
    if rich {
        line(
            ui,
            at - vec2(0., 10.),
            w,
            caption,
            12.5,
            if empty {
                palette(ui).sub
            } else {
                palette(ui).mint
            },
        );
        arrow(
            ui,
            r.right_center() - vec2(16., 0.),
            Vec2::X,
            palette(ui).sub,
        );
        at.y += 9.;
    }
    let value = if rich && empty {
        hint.split_once(" · ").map_or(val, |(_, tip)| tip)
    } else {
        val
    };
    line(
        ui,
        at,
        w,
        value,
        if empty { 14. } else { 16. },
        if empty {
            palette(ui).sub
        } else {
            palette(ui).text
        },
    );
    clicked
}
pub(super) fn section(ui: &mut Ui, title: &str) {
    let r = space(ui, 34.);
    let p = palette(ui);
    block(
        ui.painter(),
        r.left_center() - vec2(0., 6.),
        3.,
        12.,
        p.mint,
    );
    let title_w = ui
        .painter()
        .layout_no_wrap(title.to_owned(), FontId::proportional(13.5), p.sub)
        .size()
        .x
        .min(r.width() - 12.);
    line(
        ui,
        r.left_center() + vec2(10., 0.),
        r.width() - 10.,
        title,
        13.5,
        p.sub,
    );
    let rule_x = r.left() + title_w + 20.;
    if r.right() - rule_x > 16. {
        block(
            ui.painter(),
            pos2(rule_x, r.center().y),
            r.right() - rule_x,
            1.,
            p.edge.gamma_multiply(0.7),
        );
    }
}
pub(super) fn empty(ui: &mut Ui, art: Art, title: &str, detail: &str) {
    let r = space(ui, 100.);
    paint(ui, art, r.center_top() + vec2(0., 26.), 40., 0.);
    center(
        ui,
        r.with_min_y(r.top() + 50.).with_max_y(r.top() + 73.),
        title,
        17.,
        palette(ui).text,
    );
    center(
        ui,
        r.with_min_y(r.top() + 76.),
        detail,
        13.,
        palette(ui).sub,
    );
}
pub(super) fn panel_group(ui: &mut Ui, show: impl FnOnce(&mut Ui)) {
    let slot = ui.painter().add(Shape::Noop);
    let r = Frame::NONE
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            show(ui);
        })
        .response
        .rect;
    ui.painter().set(
        slot,
        desktop::frame_shape(
            ui.painter(),
            r,
            palette(ui).face,
            Stroke::new(1_f32, palette(ui).edge),
        ),
    );
}

pub(super) fn folder_item(
    ui: &mut Ui,
    art: Art,
    title: &str,
    subtitle: &str,
    badge: &str,
    enabled: bool,
) -> bool {
    let c = palette(ui);
    let key = ui.next_auto_id();
    let r = space(ui, if subtitle.is_empty() { 54. } else { 66. }).shrink2(vec2(0., 3.));
    if !ui.is_rect_visible(r) {
        return false;
    }
    let (tap, press) = hit(ui, r, (key, title), title, enabled);
    let card = r.shrink(press * 0.5);
    let accent = if enabled { c.mint } else { c.edge };
    surface(
        ui.painter(),
        card,
        c.face.lerp_to_gamma(c.mint, press * 0.10),
        Stroke::new(1_f32, c.edge.lerp_to_gamma(accent, press * 0.65)),
    );
    if enabled && (!badge.is_empty() || press > 0.) {
        block(
            ui.painter(),
            card.left_top() + vec2(1., 1.),
            2.,
            (card.height() - 2.).max(0.),
            c.mint.gamma_multiply(0.55 + 0.45 * press),
        );
    }
    let icon_at = card.left_center() + vec2(25., 0.);
    surface(
        ui.painter(),
        Rect::from_center_size(icon_at, vec2(34., 34.)),
        c.raised,
        Stroke::new(1_f32, c.edge),
    );
    paint(ui, art, icon_at, 23., press);
    let right = if badge.is_empty() {
        26.
    } else {
        (badge.chars().count() as f32 * 8.5 + 24.).clamp(52., 94.)
    };
    let base = card.left_center() + vec2(50., 0.);
    line(
        ui,
        base - vec2(0., if subtitle.is_empty() { 0. } else { 10. }),
        (card.width() - 52. - right).max(1.),
        title,
        15.,
        if enabled { c.text } else { c.sub },
    );
    if !subtitle.is_empty() {
        line(
            ui,
            base + vec2(0., 11.),
            (card.width() - 52. - right).max(1.),
            subtitle,
            12.5,
            c.sub,
        );
    }
    if !badge.is_empty() {
        let rec = card
            .with_min_x(card.right() - right)
            .with_max_x(card.right() - 10.)
            .shrink2(vec2(0., (card.height() - 22.) / 2.));
        chip(ui, rec, badge, if enabled { c.mint } else { c.sub });
    } else if enabled {
        arrow(ui, card.right_center() - vec2(14., 0.), Vec2::X, c.sub);
    }
    tap
}

// Keep vertical scrolling independent. A swipe must start and finish on the
// same visible row, with a real release (never a cancelled touch).
pub(super) fn delete_row(ui: &Ui, row: Rect, id: &str, en: bool, enabled: bool) -> bool {
    let button = row.with_min_x(row.right() - 49.).shrink2(vec2(1., 6.));
    let clicked = action(
        ui,
        button,
        ("delete-chat", id),
        tr(en, "删除", "Delete"),
        Tone::Danger,
        enabled,
    );
    let key = ui.id().with(("swipe-delete", id));
    let (start, pos, pressed, released, down, cancel) = ui.input(|i| {
        (
            i.pointer.press_origin(),
            i.pointer.interact_pos(),
            i.pointer.primary_pressed(),
            i.pointer.primary_released(),
            i.pointer.primary_down(),
            !i.focused
                || i.events.iter().any(|e| {
                    matches!(
                        e,
                        egui::Event::Touch {
                            phase: TouchPhase::Cancel,
                            ..
                        }
                    )
                }),
        )
    });
    if pressed || cancel || !enabled {
        ui.data_mut(|data| data.remove::<Pos2>(key));
        if enabled
            && pressed
            && !cancel
            && let Some(p) = start.filter(|p| {
                row.contains(*p)
                    && ui.clip_rect().contains(*p)
                    && p.x < button.left()
                    && ui.rect_contains_pointer(row)
            })
        {
            ui.data_mut(|data| data.insert_temp(key, p));
        }
    }
    if let Some(origin) = ui.data(|d| d.get_temp::<Pos2>(key)) {
        let p = pos.unwrap_or(origin);
        let delta = p - origin;
        let valid = row.contains(origin) && row.contains(p) && delta.y.abs() < 22. && !cancel;
        if !valid || !down || released {
            ui.data_mut(|d| d.remove::<Pos2>(key));
        }
        if valid && delta.x > 14. {
            let width = (delta.x / 90.).min(1.) * row.width();
            ui.painter().rect_filled(
                row.with_max_x(row.left() + width).shrink2(vec2(0., 3.)),
                0.,
                palette(ui).rose.gamma_multiply(0.24),
            );
            if released && delta.x >= 90. {
                return true;
            }
        }
    }
    clicked
}

pub(super) fn temporary_button(ui: &Ui, r: Rect, en: bool, enabled: bool) -> bool {
    let (tap, press) = hit(
        ui,
        r,
        "temporary-chat",
        tr(en, "临时对话", "Temporary chat"),
        enabled,
    );
    let color = if enabled {
        palette(ui).mint
    } else {
        palette(ui).sub
    };
    let p = r.center() - vec2(0., 8.);
    let stroke = Stroke::new(1.7_f32, color);
    ui.painter().circle_stroke(p, 9. - press, stroke);
    ui.painter()
        .line_segment([p + vec2(-8., 8.), p + vec2(8., -8.)], stroke);
    center(
        ui,
        r.translate(vec2(0., 14.)),
        tr(en, "临时", "Temp"),
        11.5,
        color,
    );
    tap
}
