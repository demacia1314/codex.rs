//! Read-only code, commands and results. The copy target and the selectable
//! body always occupy separate rectangles, including in wrapped Markdown rows.
use crate::pixel::{self, Art};
use egui::{emath::GuiRounding, text::LayoutJob, *};
use std::{sync::Arc, time::Duration};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind<'a> {
    Code(Option<&'a str>),
    Command,
    Output,
    Diff,
    Json,
    Source,
}

impl<'a> Kind<'a> {
    fn title(self, en: bool) -> (&'a str, Art) {
        let l = |cn, us| if en { us } else { cn };
        match self {
            Self::Code(lang) => match lang.and_then(|s| s.split_whitespace().next()) {
                None | Some("plaintext" | "text" | "txt") => (l("代码", "Code"), Art::Prompt),
                Some("sh" | "shell") => ("Shell", Art::Terminal),
                Some("bash") => ("Bash", Art::Terminal),
                Some("pwsh" | "powershell") => ("PowerShell", Art::Terminal),
                Some("rs" | "rust") => ("Rust", Art::Chip),
                Some("python" | "py") => ("Python", Art::Chip),
                Some("js" | "javascript") => ("JavaScript", Art::Chip),
                Some("ts" | "typescript") => ("TypeScript", Art::Chip),
                Some("json") => Self::Json.title(en),
                Some("diff" | "patch") => Self::Diff.title(en),
                Some(name) => (name, Art::Prompt),
            },
            Self::Command => (l("命令", "Command"), Art::Terminal),
            Self::Output => (l("输出", "Output"), Art::Monitor),
            Self::Diff => (l("变更", "Diff"), Art::Files),
            Self::Json => ("JSON", Art::Chip),
            Self::Source => (l("原文", "Source"), Art::Files),
        }
    }
}

pub fn show(ui: &mut Ui, text: &str, kind: Kind<'_>, en: bool, touch: bool) {
    limited(ui, text, kind, en, touch, f32::INFINITY);
}

/// Limit only the body of a long tool result. The toolbar stays reachable.
pub fn limited(ui: &mut Ui, text: &str, kind: Kind<'_>, en: bool, touch: bool, height: f32) {
    let font = TextStyle::Monospace.resolve(ui.style());
    let color = ui.visuals().text_color();
    let job = if matches!(kind, Kind::Diff | Kind::Code(Some("patch" | "diff"))) {
        let mut job = LayoutJob::default();
        for line in text.split_inclusive('\n') {
            let v = ui.visuals();
            let c = if line.starts_with('+') {
                if v.dark_mode {
                    Color32::from_rgb(92, 225, 160)
                } else {
                    Color32::from_rgb(11, 113, 72)
                }
            } else if line.starts_with('-') {
                v.error_fg_color
            } else if line.starts_with("@@") || line.starts_with("diff --git ") {
                v.hyperlink_color
            } else {
                color
            };
            job.append(line, 0., TextFormat::simple(font.clone(), c));
        }
        job
    } else {
        LayoutJob::simple(text.to_owned(), font, color, f32::INFINITY)
    };
    paint_block(ui, job, kind, en, touch, height, Some(text));
}

/// Also receives the already highlighted layout from the desktop Markdown parser.
pub fn highlighted(ui: &mut Ui, job: LayoutJob, language: Option<&str>, en: bool) {
    paint_block(
        ui,
        job,
        Kind::Code(language),
        en,
        false,
        f32::INFINITY,
        None,
    );
}

fn paint_block(
    ui: &mut Ui,
    mut job: LayoutJob,
    kind: Kind<'_>,
    en: bool,
    touch: bool,
    height: f32,
    original: Option<&str>,
) {
    // The newline before a closing Markdown fence is not an extra blank row.
    // Keep the original clipboard text intact, including CRLF.
    if matches!(kind, Kind::Code(_)) && original.is_some() && job.text.ends_with('\n') {
        job.text.pop();
        if job.text.ends_with('\r') {
            job.text.pop();
        }
        let end = job.text.len();
        while job
            .sections
            .last()
            .is_some_and(|s| s.byte_range.start >= end)
        {
            job.sections.pop();
        }
        if let Some(last) = job.sections.last_mut() {
            last.byte_range.end = end;
        }
    }
    let width = ui.available_size_before_wrap().x.max(1.).floor();
    let (title, art) = kind.title(en);
    let hit = if touch { 48. } else { 28. };
    let pad = if width < 220. { 8. } else { 12. };
    let mono = TextStyle::Monospace.resolve(ui.style());
    // Keep the one-line layout for short commands, including a little reflow.
    // Long flags need the full reading width and an easy-to-find top action.
    let compact = width >= 138.
        && job.text.len() as f32 * mono.size * 0.6 <= 2. * (width - pad * 2. - hit - 34.)
        && !job.text.contains('\n')
        && matches!(
            kind,
            Kind::Command
                | Kind::Code(
                    None | Some(
                        "" | "txt"
                            | "text"
                            | "plaintext"
                            | "sh"
                            | "bash"
                            | "shell"
                            | "pwsh"
                            | "powershell"
                    )
                )
        );
    let gutter = if compact { 25. } else { 0. };
    let controls = if compact { hit + 6. } else { 0. };
    job.wrap.max_width = (width - pad * 2. - gutter - controls).max(1.);
    job.wrap.max_rows = usize::MAX;
    let dark = ui.visuals().dark_mode;
    for section in &mut job.sections {
        section.format.font_id = mono.clone();
        // The default highlighter uses very bright green and lavender on
        // white. Preserve syntax hues, transparent spaces and selection.
        let c = section.format.color;
        if original.is_none() && c.is_opaque() {
            let intensity = c.intensity();
            section.format.color = if !dark && intensity > 0.38 {
                c.lerp_to_gamma(Color32::BLACK, 1. - 0.38 / intensity)
            } else if dark && intensity < 0.56 {
                c.lerp_to_gamma(Color32::WHITE, (0.56 - intensity) / (1. - intensity))
            } else {
                c
            };
        }
    }
    let lines = if !compact && width >= 360. {
        job.text.lines().count()
    } else {
        0
    };
    let body = ui.fonts_mut(|f| f.layout_job(job));
    let text_h = body
        .size()
        .y
        .max(ui.text_style_height(&TextStyle::Monospace))
        .ceil();
    // Keep the visual toolbar small. On phones the touch target extends into
    // the gap above the first line, never into the selectable text itself.
    let header = if compact {
        0.
    } else if touch {
        32.
    } else {
        26.
    };
    let before = if compact {
        ((hit - text_h) * 0.5).max(6.)
    } else if touch {
        12.
    } else {
        7.
    };
    let after = if compact {
        before
    } else if touch {
        9.
    } else {
        7.
    };
    let h = text_h + before + after;
    let body_h = h.min(height.max(before + after + mono.size.ceil()));
    let (r, response) = ui.allocate_exact_size(vec2(width, header + body_h), Sense::hover());
    if !ui.is_rect_visible(r) {
        return;
    }
    let r = r.round_to_pixels(ui.ctx().pixels_per_point());
    let id = response.id;
    let p = ui.painter_at(r);
    let ink = ui.visuals().text_color();
    let hue = match kind {
        Kind::Command => Color32::from_rgb(84, 225, 171),
        Kind::Output => Color32::from_rgb(104, 183, 255),
        Kind::Diff | Kind::Code(Some("diff" | "patch")) => Color32::from_rgb(251, 192, 94),
        Kind::Json | Kind::Code(Some("json")) => Color32::from_rgb(255, 146, 119),
        Kind::Source => Color32::from_rgb(89, 207, 217),
        _ => Color32::from_rgb(190, 156, 255),
    };
    let dark = ui.visuals().dark_mode;
    let accent = if dark {
        hue
    } else {
        hue.lerp_to_gamma(ink, 0.56)
    };
    let base = ui.visuals().panel_fill;
    let fill = base.lerp_to_gamma(hue, if dark { 0.095 } else { 0.08 });
    let edge = fill.lerp_to_gamma(accent, 0.32);
    let band = if compact {
        r
    } else {
        r.with_max_y(r.top() + header)
    };
    let button_w = if !compact && width >= 240. {
        if touch { 85. } else { 78. }
    } else {
        hit
    };
    let button = Rect::from_center_size(
        band.right_center() - vec2(4. + button_w / 2., 0.),
        vec2(button_w, hit),
    )
    .intersect(band);
    pixel::panel(&p, r, fill, Stroke::new(1_f32, edge));
    if !compact {
        p.with_clip_rect(band).rect_filled(
            band.shrink2(vec2(3., 1.)),
            3.,
            fill.lerp_to_gamma(hue, 0.11),
        );
    }
    p.vline(
        r.left() + 2.,
        r.y_range().shrink(5.),
        Stroke::new(3_f32, accent),
    );
    if compact {
        p.vline(
            button.left() - 3.,
            band.y_range().shrink(9.),
            Stroke::new(1_f32, edge),
        );
    } else {
        p.hline(
            band.x_range().shrink(1.),
            band.bottom(),
            Stroke::new(1_f32, edge),
        );
        if button.left() - band.left() > pad + 34. {
            let count = if lines > 1 {
                let label = if en {
                    format!("{lines} lines")
                } else {
                    format!("{lines} 行")
                };
                let g = p.layout_no_wrap(label, FontId::proportional(12.), accent);
                let rect = Rect::from_center_size(
                    pos2(button.left() - 16. - g.size().x * 0.5, band.center().y),
                    g.size() + vec2(14., 5.),
                );
                p.rect_filled(rect, 4., fill);
                p.galley(rect.min + vec2(7., 2.5), g, accent);
                rect.width() + 10.
            } else {
                0.
            };
            let title_rect = Rect::from_min_max(
                band.left_top() + vec2(pad + 22., 0.),
                pos2(button.left() - 6. - count, band.bottom()),
            );
            let title = WidgetText::from(RichText::new(title).size(13.).strong().color(accent))
                .into_galley(
                    ui,
                    Some(TextWrapMode::Truncate),
                    title_rect.width(),
                    TextStyle::Button,
                );
            p.galley(
                title_rect.left_center() - vec2(0., title.size().y / 2.),
                title,
                ink,
            );
        }
    }
    if button.left() > band.left() + pad + 22. {
        let at = band.left_center() + vec2(pad + 8., 0.);
        pixel::paint(ui, art, at, 16., 0.);
    }
    let content = Rect::from_min_max(
        r.min + vec2(pad + gutter, header + before),
        r.max - vec2(pad + controls, after),
    );
    let mut child = ui.new_child(
        UiBuilder::new()
            .id_salt(id)
            .max_rect(content)
            .layout(Layout::top_down(Align::Min)),
    );
    child.shrink_clip_rect(content.expand(0.5));
    let selection = if body_h < h {
        ScrollArea::vertical()
            .id_salt("code-body")
            .max_height(content.height())
            .auto_shrink([false, true])
            .show(&mut child, |ui| text(ui, &body, touch))
            .inner
    } else {
        text(&mut child, &body, touch)
    };
    let value = &body.job.text;
    if copy_button(
        ui,
        (
            button,
            if touch && !compact {
                button.with_max_y(content.top())
            } else {
                button
            },
        ),
        id.with("copy"),
        en,
        touch,
        selection.is_some(),
        accent,
    ) {
        let copied = selection.map_or(original.unwrap_or(value.as_str()), |range| {
            value.char_range(range)
        });
        ui.ctx().copy_text(copied.to_owned());
    }
}

fn text(ui: &mut Ui, body: &Arc<Galley>, touch: bool) -> Option<std::ops::Range<usize>> {
    if touch {
        // Do not intercept swipe gestures or open a virtual keyboard.
        let (r, _) = ui.allocate_exact_size(body.size(), Sense::hover());
        ui.painter()
            .galley(r.min, Arc::clone(body), ui.visuals().text_color());
        return None;
    }
    let mut value = body.job.text.as_str();
    let response = TextEdit::multiline(&mut value)
        .frame(false)
        .margin(0)
        .font(TextStyle::Monospace)
        .desired_width(f32::INFINITY)
        .desired_rows(1)
        .layouter(&mut |_, _, _| Arc::clone(body))
        .show(ui);
    response
        .cursor_range
        .map(|r| r.as_sorted_char_range())
        .filter(|r| !r.is_empty())
}

pub(super) fn copy_button(
    ui: &mut Ui,
    (r, target): (Rect, Rect),
    id: Id,
    en: bool,
    touch: bool,
    selected: bool,
    accent: Color32,
) -> bool {
    let l = |cn, us| if en { us } else { cn };
    let res = ui
        .interact(target, id, Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    let clicked = res.clicked();
    let now = ui.input(|i| i.time);
    let until = ui.ctx().data_mut(|d| {
        if clicked {
            d.insert_temp(id, now + 1.4);
        }
        let deadline = d.get_temp::<f64>(id)?;
        if deadline <= now {
            d.remove::<f64>(id);
            return None;
        }
        Some(deadline)
    });
    if let Some(until) = until {
        ui.ctx()
            .request_repaint_after(Duration::from_secs_f64(until - now));
    }
    let copied = until.is_some();
    let tooltip = if copied {
        l("已复制", "Copied")
    } else if selected {
        l("复制选中内容", "Copy selection")
    } else {
        l("复制全部", "Copy all")
    };
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, tooltip));
    let active = res.is_pointer_button_down_on();
    let t = ui
        .ctx()
        .animate_bool(id.with("hover"), res.hovered() || res.has_focus() || copied);
    let color = ui.visuals().weak_text_color().lerp_to_gamma(accent, t);
    let p = ui.painter_at(r);
    pixel::panel(
        &p,
        r.shrink(if active { 3. } else { 1. }),
        accent.gamma_multiply(t * if active { 0.19 } else { 0.095 }),
        Stroke::NONE,
    );
    let label = if copied {
        l("已复制", "Copied")
    } else {
        l("复制", "Copy")
    };
    let at = r.center() + vec2(0., if active { 1. } else { 0. });
    let center = if r.width() >= 75. {
        let font = FontId::proportional(13.);
        let title = p.layout_no_wrap(label.into(), font, color);
        let start = at - vec2((title.size().x + 20.) / 2., 0.);
        p.galley(start + vec2(20., -title.size().y / 2.), title, color);
        start + vec2(7., 0.)
    } else {
        at
    };
    glyph(&p, center, color, copied);
    if !touch {
        res.on_hover_text(tooltip);
    }
    clicked
}

// Both glyphs share an integer physical-pixel grid. No fallback emoji fonts.
fn glyph(p: &Painter, center: Pos2, color: Color32, done: bool) {
    const COPY: [u8; 8] = [0x7c, 0x84, 0x9e, 0xa1, 0xa1, 0xe1, 0x21, 0x1e];
    const CHECK: [u8; 8] = [0, 0x01, 0x03, 0x06, 0xcc, 0x78, 0x30, 0];
    let ppp = p.pixels_per_point();
    let unit = (1.8 * ppp).round().max(1.) / ppp;
    let origin = (center - Vec2::splat(unit * 4.)).round_to_pixels(ppp);
    for (y, row) in (if done { CHECK } else { COPY }).into_iter().enumerate() {
        for x in 0..8 {
            if row & (128 >> x) != 0 {
                p.rect_filled(
                    Rect::from_min_size(
                        origin + vec2(x as f32, y as f32) * unit,
                        Vec2::splat(unit),
                    ),
                    0,
                    color,
                );
            }
        }
    }
}
