//! Font changes can reflow the whole settings page. While the pointer is down
//! only the sample uses the pending size. The page changes on release.
use super::*;
use crate::config::Typography;
use eframe::egui::emath::GuiRounding;

pub(super) fn show(ui: &mut Ui, fonts: &mut Typography) {
    #[cfg(feature = "ui-smoke")]
    if ui.ctx().cumulative_frame_nr() == 34
        && matches!(
            std::env::var("VIEW").as_deref(),
            Ok("fonts" | "fonts-small" | "fonts-light" | "fonts-max")
        )
    {
        ui.scroll_to_cursor_animation(Some(Align::Min), style::ScrollAnimation::none());
    }
    settings_card(ui, |ui| {
        ui.horizontal(|ui| {
            let (mark, _) = ui.allocate_exact_size(vec2(3., 15.), Sense::hover());
            ui.painter().rect_filled(mark, 0, accent(ui));
            ui.label(
                RichText::new(tr("字体与输入框", "Fonts & composer"))
                    .strong()
                    .size(16.),
            );
            let reset = if ui.available_width() < 176. {
                tr("重置", "Reset")
            } else {
                tr("恢复默认", "Restore defaults")
            };
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .pixel_small_button(reset)
                    .on_hover_text(tr("恢复所有字号和行数", "Reset all sizes and input rows"))
                    .clicked()
                {
                    *fonts = Typography::default();
                }
            });
        });
        let wide = ui.available_width() >= 628.;
        let pitch = if wide { 48. } else { 34. };
        let w = ui.available_width();
        let height = pitch * 5.;
        let (rect, _) = ui.allocate_exact_size(
            vec2(w, height + if wide { 0. } else { 198. }),
            Sense::hover(),
        );
        let width = if wide { (w * 0.53).round() } else { w };
        let scene = if wide {
            rect.with_min_x(rect.left() + width + 18.)
        } else {
            rect.with_min_y(rect.top() + height + 8.)
        };
        let mut sample = *fonts;
        for (i, (name, art, value, pending, range)) in [
            (
                tr("界面", "Interface"),
                Art::Monitor,
                &mut fonts.interface,
                &mut sample.interface,
                12..=19,
            ),
            (
                tr("聊天与输入", "Chat & input"),
                Art::Chat,
                &mut fonts.chat,
                &mut sample.chat,
                12..=24,
            ),
            (
                tr("代码", "Code"),
                Art::Files,
                &mut fonts.code,
                &mut sample.code,
                11..=22,
            ),
            (
                tr("终端", "Terminal"),
                Art::Terminal,
                &mut fonts.terminal,
                &mut sample.terminal,
                11..=22,
            ),
            (
                tr("起始行数", "Input rows"),
                Art::Keyboard,
                &mut fonts.draft_rows,
                &mut sample.draft_rows,
                1..=10,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let row =
                Rect::from_min_size(rect.min + vec2(0., pitch * i as f32), vec2(width, pitch));
            let id = ui.id().with(("type-scale", i));
            *pending = scale(ui, row, id, name, art, value, range);
        }
        #[cfg(test)]
        ui.data_mut(|d| d.insert_temp(Id::new("type-scene"), (rect, scene, sample)));
        if ui.is_rect_visible(scene) {
            preview(ui, scene, sample);
        }
    });
}

fn scale(
    ui: &mut Ui,
    rect: Rect,
    id: Id,
    name: &str,
    art: Art,
    value: &mut u8,
    range: std::ops::RangeInclusive<u8>,
) -> u8 {
    let (low, high) = range.into_inner();
    let slots = high - low;
    let tight = rect.width() < 310.;
    let stepper = Rect::from_center_size(rect.right_center() - vec2(42., 0.), vec2(84., 28.));
    let rail = Rect::from_min_max(
        rect.min + vec2(if tight { 90. } else { 118. }, 1.),
        pos2(stepper.left() - 7., rect.bottom() - 1.),
    );
    let from = rail.left() + 10.;
    let stride = (rail.width() - 20.).max(1.) / f32::from(slots);
    let mut grip = ui.interact(rail, id, Sense::click_and_drag());
    let held =
        grip.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_down() && i.focused);
    let release =
        grip.clicked_by(PointerButton::Primary) || grip.drag_stopped_by(PointerButton::Primary);
    let old = *value;
    if !ui.is_rect_visible(rect) && !held && !release && !grip.has_focus() {
        return old;
    }
    #[cfg(test)]
    if art == Art::Monitor {
        ui.data_mut(|d| d.insert_temp(Id::new("type-track"), (id, rail, stepper)));
    }
    let mut next = old.clamp(low, high);
    let mut pos = f32::from(next - low);
    let mut pressure = 0.;
    if (held || release)
        && ui.input(|i| i.focused)
        && let Some(p) = grip
            .interact_pointer_pos()
            .or_else(|| ui.input(|i| i.pointer.interact_pos()))
    {
        grip.request_focus();
        // On a short rail the thumb is wider than a detent. Hold the
        // original grab point instead of jumping when its edge is pressed.
        let origin = ui.input(|i| i.pointer.press_origin()).unwrap_or(p);
        let key = id.with("grab");
        let offset = ui.data_mut(|d| {
            if held {
                let dx = origin.x - (from + stride * pos);
                let dx = if dx.abs() < (0.5 * stride).min(8.) {
                    dx
                } else {
                    0.
                };
                d.insert_temp(key, dx);
                dx
            } else {
                d.remove_temp::<f32>(key).unwrap_or_default()
            }
        });
        pos = ((p.x - from - offset) / stride).clamp(0., f32::from(slots));
        next = low + pos.round() as u8;
        if held {
            let notch = crate::widgets::Notch::at(pos, stride);
            pos = notch.position;
            if ui.style().animation_time > 0. {
                pressure = notch.pressure;
            }
        }
    } else if grip.has_focus() {
        ui.input_mut(|i| {
            if i.consume_key(Modifiers::NONE, Key::ArrowLeft) {
                next = next.saturating_sub(1).max(low);
            }
            if i.consume_key(Modifiers::NONE, Key::ArrowRight) {
                next = (next + 1).min(high);
            }
            if i.consume_key(Modifiers::NONE, Key::Home) {
                next = low;
            }
            if i.consume_key(Modifiers::NONE, Key::End) {
                next = high;
            }
        });
    }
    if grip.has_focus() {
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                id,
                EventFilter {
                    horizontal_arrows: true,
                    ..Default::default()
                },
            )
        });
    }
    let p = ui.painter();
    // Match the control to its sample icon. Keep the value and a distinct
    // index line on every thumb so the color carries no required information.
    let (bright, deep) = match art {
        Art::Monitor => ([105, 192, 255], [22, 104, 181]),
        Art::Chat => ([197, 151, 255], [122, 68, 179]),
        Art::Files => ([152, 166, 255], [80, 92, 184]),
        Art::Keyboard => ([255, 192, 100], [158, 93, 18]),
        _ => ([74, 227, 170], [0, 114, 85]),
    };
    let [r, g, b] = if ui.visuals().dark_mode { bright } else { deep };
    let tone = Color32::from_rgb(r, g, b);
    let base = ui.visuals().panel_fill;
    let active = held || grip.has_focus() || grip.hovered();
    let hot = ease(ui.ctx().animate_bool(id.with("lit"), active));
    let edge = line(ui).color.lerp_to_gamma(tone, hot * 0.48);
    pixel::panel(p, stepper, base, Stroke::new(1_f32, edge));
    for plus in [false, true] {
        let x = if plus {
            stepper.right() - 13.
        } else {
            stepper.left() + 13.
        };
        let center = pos2(x, stepper.center().y);
        let cell = Rect::from_center_size(center, vec2(26., 28.));
        let enabled = if plus { next < high } else { next > low };
        let hit = ui.interact(
            cell,
            id.with(plus),
            if enabled {
                Sense::click()
            } else {
                Sense::hover()
            },
        );
        let action = if plus {
            tr("增大", "Increase")
        } else {
            tr("减小", "Decrease")
        };
        hit.widget_info(|| {
            WidgetInfo::labeled(WidgetType::Button, enabled, format!("{action} {name}"))
        });
        if enabled && hit.clicked() {
            next = if plus { next + 1 } else { next - 1 };
        }
        let hot = hit.hovered() || hit.has_focus();
        if hot && enabled {
            pixel::panel(
                p,
                cell.shrink(2.),
                tone.gamma_multiply(if hit.is_pointer_button_down_on() {
                    0.27
                } else {
                    0.15
                }),
                Stroke::NONE,
            );
        }
        let color = if !enabled {
            muted(ui).gamma_multiply(0.35)
        } else if hot {
            tone
        } else {
            muted(ui)
        };
        p.rect_filled(Rect::from_center_size(center, vec2(10., 2.)), 0, color);
        if plus {
            p.rect_filled(Rect::from_center_size(center, vec2(2., 10.)), 0, color);
        }
        if enabled {
            hit.on_hover_cursor(CursorIcon::PointingHand);
        }
    }
    if !held {
        pos = f32::from(next - low);
        if old != next {
            *value = next;
            grip.mark_changed();
            ui.ctx().request_repaint();
        }
    }
    grip.widget_info(|| WidgetInfo::slider(grip.enabled(), f64::from(next), name));
    if grip.hovered() || held {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if !ui.is_rect_visible(rect) {
        return next;
    }
    if !tight {
        pixel::paint(ui, art, rect.left_center() + vec2(11., 0.), 21., hot);
    }
    let origin = rect.left_center() + vec2(if tight { 0. } else { 29. }, 0.);
    p.text(
        origin,
        Align2::LEFT_CENTER,
        name,
        FontId::proportional(14.),
        ink(ui),
    );
    p.text(
        stepper.center(),
        Align2::CENTER_CENTER,
        next,
        FontId::monospace(15.),
        ink(ui).lerp_to_gamma(tone, hot),
    );
    let y = rect.center().y;
    let thumb = pos2(from + stride * pos, y);
    #[cfg(test)]
    if art == Art::Monitor {
        ui.data_mut(|d| d.insert_temp(Id::new("type-grip"), thumb));
    }
    let ppp = p.pixels_per_point();
    let mut mesh = Mesh::default();
    let mut paint = |rect: Rect, color: Color32| {
        mesh.add_colored_rect(rect.round_to_pixels(ppp), color);
    };
    let x1 = from + stride * f32::from(slots);
    let track = Rect::from_min_max(pos2(from, y - 2.), pos2(x1, y + 2.));
    let unlit = base.lerp_to_gamma(ink(ui), 0.21);
    paint(track.expand(1.), base);
    paint(track, unlit);
    if thumb.x > from {
        let lit = track.with_max_x(thumb.x);
        paint(lit, base.lerp_to_gamma(tone, 0.68 + 0.32 * hot));
        paint(lit.with_max_y(y - 1.), tone);
    }
    // A continuous rail with a ruler underneath. At very small widths
    // keep only the endpoints rather than merging ticks into a second line.
    for i in 0..=slots {
        let endpoint = i == 0 || i == slots;
        if stride < 5. && !endpoint {
            continue;
        }
        let x = from + stride * f32::from(i);
        let height = if endpoint { 4. } else { 2. + hot };
        let color = if x <= thumb.x {
            base.lerp_to_gamma(tone, 0.56 + hot * 0.32)
        } else {
            unlit
        };
        paint(
            Rect::from_min_size(pos2(x - 0.5, y + 6.), vec2(1., height)),
            color,
        );
    }
    // A stepped, enamel fader with a single engraved index. The cap flexes
    // against each notch without displacing the actual pointer target.
    let squeeze = pressure.abs();
    let cap = Rect::from_center_size(
        thumb,
        vec2(12. - 2. * squeeze, 16. + 2. * hot + 2. * squeeze),
    )
    .round_to_pixels(ppp);
    let rim = Color32::from_rgb(20, 26, 36);
    let face = Color32::from_rgb(221, 230, 241).lerp_to_gamma(tone, 0.16 + 0.64 * hot);
    let shade = face.lerp_to_gamma(rim, 0.40);
    for (r, color) in [
        (cap.expand(1.), rim),
        (cap, shade),
        (cap.with_max_y(cap.bottom() - 2.), face),
    ] {
        paint(r.shrink2(vec2(0., 2.)), color);
        paint(r.shrink2(vec2(2., 0.)), color);
    }
    paint(
        Rect::from_min_max(cap.min + vec2(2., 0.), cap.right_top() + vec2(-2., 1.)),
        Color32::WHITE,
    );
    paint(
        Rect::from_center_size(thumb + vec2(pressure, -1.), vec2(2., 8.)),
        rim,
    );
    ui.painter().add(Shape::mesh(mesh));
    if !held {
        grip.on_hover_text(format!("{name}  ·  {low} – {high}"));
    }
    next
}

fn preview(ui: &mut Ui, rect: Rect, fonts: Typography) {
    let palette = current(ui.ctx());
    let p = ui.painter_at(rect);
    let accent = accent(ui);
    let border = line(ui);
    let base = ui.visuals().panel_fill;
    pixel::panel(&p, rect, base, border);
    let inner = rect.shrink(10.);
    let left = inner.left();
    let wide = rect.height() > 200.;
    let top = inner.top() + 18.;
    let chat = FontId::proportional(fonts.chat.into());
    let text = p.layout_no_wrap(tr("跑下测试", "Run tests").into(), chat.clone(), ink(ui));
    let bubble = Rect::from_center_size(
        pos2(inner.right() - 12. - text.size().x * 0.5, top),
        text.size() + vec2(22., 7.),
    );
    let logo = pos2(left + 12., top);
    pixel::paint(ui, Art::Prompt, logo, 24., 0.);
    let caption_text = if bubble.left() - left < 155. {
        tr("预览", "Preview")
    } else {
        tr("实时预览", "Live preview")
    };
    let caption = p.layout_no_wrap(
        caption_text.into(),
        FontId::proportional(fonts.interface.into()),
        ink(ui),
    );
    if left + 36. + caption.size().x < bubble.left() {
        p.galley(
            pos2(left + 30., top - caption.size().y * 0.5),
            caption,
            ink(ui),
        );
    }
    pixel::panel(
        &p,
        bubble,
        palette.bubble.color().lerp_to_gamma(accent, 0.07),
        Stroke::new(1_f32, base.lerp_to_gamma(accent, 0.35)),
    );
    p.galley(bubble.center() - text.size() * 0.5, text, ink(ui));
    let code = Rect::from_min_size(
        pos2(left, top + if wide { 35. } else { 24. }),
        vec2(inner.width(), if wide { 38. } else { 30. }),
    );
    let console = code.translate(vec2(0., code.height()));
    pixel::panel(&p, code.union(console), surface(ui), border);
    p.rect_filled(console.shrink(2.), 0, palette.terminal.color());
    let mut x = left + 10.;
    for (part, color) in [
        ("let ", accent),
        ("fps = ", ink(ui)),
        ("60", ui.visuals().warn_fg_color),
        (";", ink(ui)),
    ] {
        x = p
            .text(
                pos2(x, code.center().y),
                Align2::LEFT_CENTER,
                part,
                FontId::monospace(fonts.code.into()),
                color,
            )
            .right();
    }
    p.text(
        console.left_center() + vec2(10., 0.),
        Align2::LEFT_CENTER,
        "> cargo test",
        FontId::monospace(fonts.terminal.into()),
        palette.terminal_text.color(),
    );
    // Keep the outer sample stationary. Additional editable lines are
    // represented by compact ruled guides so even ten rows stay in view.
    let rows = fonts.draft_rows.clamp(1, 10);
    let pitch = if wide { 4.5 } else { 3. };
    let h = if wide { 43. } else { 36. } + pitch * f32::from(rows - 1);
    let input = inner.with_min_y(inner.bottom() - h);
    pixel::panel(
        &p,
        input,
        surface(ui),
        Stroke::new(1_f32, border.color.lerp_to_gamma(accent, 0.4)),
    );
    let first = input.top() + if wide { 21. } else { 18. };
    let prompt = tr("继续提问", "Ask a follow-up");
    let body = p.text(
        pos2(left + 12., first),
        Align2::LEFT_CENTER,
        prompt,
        chat,
        muted(ui),
    );
    p.rect_filled(
        Rect::from_center_size(
            body.left_center() - vec2(3., 0.),
            vec2(2., f32::from(fonts.chat)),
        ),
        0,
        accent,
    );
    let send = pos2(inner.right() - 18., first);
    if body.right() + 18. < send.x {
        pixel::panel(
            &p,
            Rect::from_center_size(send, Vec2::splat(22.)),
            accent,
            Stroke::NONE,
        );
        p.rect_filled(
            Rect::from_center_size(send + vec2(0., 1.), vec2(2., 10.)),
            0,
            base,
        );
        for k in [-2_i8, -1, 1, 2] {
            let tip = send + vec2(2. * f32::from(k), 2. * f32::from(k.abs()) - 4.);
            p.rect_filled(Rect::from_center_size(tip, Vec2::splat(2.)), 0, base);
        }
    }
    for i in 1..rows {
        let y = input.bottom() - pitch * f32::from(i) - 3.;
        p.hline(left + 10. ..=inner.right() - 10., y, border);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(
        ctx: &Context,
        width: f32,
        fonts: &mut Typography,
        events: Vec<Event>,
    ) -> (Rect, Rect, Typography) {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 500.))),
            events,
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| {
            CentralPanel::default()
                .frame(Frame::NONE)
                .show(ctx, |ui| show(ui, fonts));
        });
        ctx.data(|d| {
            d.get_temp::<(Rect, Rect, Typography)>(Id::new("type-scene"))
                .unwrap()
        })
    }

    #[test]
    fn fonts_and_minimum_rows_do_not_move_the_rails_or_overflow_the_preview() {
        for dark in [true, false] {
            let ctx = Context::default();
            let mut data = Typography::default();
            crate::theme::apply(
                &ctx,
                dark,
                codex_theme::ThemePack::default().palette(dark),
                data,
            );
            ctx.style_mut(|s| s.animation_time = 0.);
            for width in [304., 446., 675., 810.] {
                let (rect, preview, _) = render(&ctx, width, &mut data, vec![]);
                assert!(rect.contains_rect(preview) && rect.right() <= width);
                assert!(preview.bottom() < 430.);
                data.chat = 24;
                data.terminal = 22;
                data.code = 22;
                data.draft_rows = 10;
                let (after, scene, sample) = render(&ctx, width, &mut data, vec![]);
                assert_eq!(rect, after);
                assert_eq!(preview, scene);
                assert_eq!(data, sample);
                data = Typography::default();
            }
        }
    }

    #[test]
    fn font_grip_resists_at_each_tick_and_taps_reach_neighboring_sizes() {
        for width in [304., 690., 900.] {
            let ctx = Context::default();
            let mut fonts = Typography::default();
            render(&ctx, width, &mut fonts, vec![]);
            let (_, rail, _) = ctx.data(|d| {
                d.get_temp::<(Id, Rect, Rect)>(Id::new("type-track"))
                    .unwrap()
            });
            let stride = (rail.width() - 20.) / 7.;
            let at = |step: f32| rail.left_center() + vec2(10. + step * stride, 0.);
            let press = |pos, pressed| Event::PointerButton {
                pos,
                pressed,
                button: PointerButton::Primary,
                modifiers: Modifiers::NONE,
            };
            let grip = || ctx.data(|d| d.get_temp::<Pos2>(Id::new("type-grip")).unwrap());
            let start = at(3.);
            render(
                &ctx,
                width,
                &mut fonts,
                vec![Event::PointerMoved(start), press(start, true)],
            );
            for step in [3., 4., 5., 4.] {
                let pos = at(step + 0.18);
                let (_, _, preview) =
                    render(&ctx, width, &mut fonts, vec![Event::PointerMoved(pos)]);
                assert!(grip().distance(at(step)) < 0.5);
                assert_eq!(preview.interface, 12 + step as u8);
                assert_eq!(fonts.interface, 15);
            }
            render(&ctx, width, &mut fonts, vec![press(at(4.18), false)]);
            assert_eq!(fonts.interface, 16);
            let next = at(5.);
            for pressed in [true, false] {
                render(
                    &ctx,
                    width,
                    &mut fonts,
                    vec![Event::PointerMoved(next), press(next, pressed)],
                );
            }
            assert_eq!(fonts.interface, 17);
        }
    }

    #[test]
    fn drag_updates_only_the_sample_until_release_and_arrows_adjust_exactly_one_step() {
        let ctx = Context::default();
        let mut fonts = Typography::default();
        let pane = 690.;
        let (initial, _, _) = render(&ctx, pane, &mut fonts, vec![]);
        let (id, rail, stepper) = ctx.data(|d| {
            d.get_temp::<(Id, Rect, Rect)>(Id::new("type-track"))
                .unwrap()
        });
        let button = |pos, pressed| {
            vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    pressed,
                    button: PointerButton::Primary,
                    modifiers: Modifiers::NONE,
                },
            ]
        };
        let thumb = rail.left_center() + vec2(10. + (rail.width() - 20.) * 3. / 7., 0.);
        render(&ctx, pane, &mut fonts, button(thumb, true));
        let end = rail.right_center() + vec2(16., 30.);
        let (rect, _, sample) = render(&ctx, pane, &mut fonts, vec![Event::PointerMoved(end)]);
        assert_eq!(rect, initial);
        assert_eq!(fonts.interface, 15);
        assert_eq!(sample.interface, 19);
        render(&ctx, pane, &mut fonts, button(end, false));
        assert_eq!(fonts.interface, 19);
        assert!(ctx.memory(|m| m.has_focus(id)));
        for (key, expected) in [(Key::ArrowLeft, 18), (Key::Home, 12), (Key::ArrowRight, 13)] {
            render(
                &ctx,
                pane,
                &mut fonts,
                vec![Event::Key {
                    key,
                    pressed: true,
                    repeat: false,
                    physical_key: None,
                    modifiers: Modifiers::NONE,
                }],
            );
            assert_eq!(fonts.interface, expected);
        }
        let plus = stepper.right_center() - vec2(13., 0.);
        for pressed in [true, false] {
            render(&ctx, pane, &mut fonts, button(plus, pressed));
        }
        assert_eq!(fonts.interface, 14);
    }
}
