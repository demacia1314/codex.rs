//! Floating transcript control. It does not take space in the scroll content,
//! reset the editor or share scroll state between conversations.
use egui::{scroll_area::ScrollAreaOutput, *};

#[derive(Clone, Copy, Default)]
struct Jump {
    start: f64,
    from: f32,
}

/// A successful send rejoins the live tail once, even with motion disabled.
/// Reset kinetic scrolling and the old target so a growing reply stays visible.
/// A later manual scroll can still take over immediately.
pub(crate) fn follow<R>(ctx: &Context, output: &ScrollAreaOutput<R>) {
    let tween = output.id.with("jump-to-latest").with("travel");
    ctx.data_mut(|d| d.remove::<Jump>(tween));
    let mut state = scroll_area::State::default();
    state.offset.y = (output.content_size.y - output.inner_rect.height()).max(0.);
    state.store(ctx, output.id);
    ctx.request_repaint();
}

/// Draw after the scroll area so code blocks cannot steal its pointer. Returns
/// true once per activation, including keyboard and accessibility activations.
pub fn show<R>(
    ui: &Ui,
    output: &ScrollAreaOutput<R>,
    label: &str,
    accent: Color32,
    touch: bool,
    clearance: f32,
) -> bool {
    let viewport = output.inner_rect.intersect(ui.clip_rect());
    let extent = (output.content_size.y - output.inner_rect.height()).max(0.);
    let remaining = extent - output.state.offset.y;
    let size = if touch { 46. } else { 38. };
    let id = output.id.with("jump-to-latest");
    let tween = id.with("travel");
    let (time, interrupt) = ui.input(|input| {
        (
            input.time,
            input.pointer.any_pressed()
                || input.events.iter().any(|event| {
                    matches!(
                        event,
                        Event::MouseWheel { .. }
                            | Event::Touch {
                                phase: TouchPhase::Start,
                                ..
                            }
                    )
                }),
        )
    });
    let mut jump = ui
        .data_mut(|d| d.remove_temp::<Jump>(tween))
        .filter(|_| !interrupt);
    let duration = ui.style().animation_time;
    let show = remaining > 24.
        && viewport.height() > size + 10.
        && viewport.width() > size + clearance + 14.;
    let opacity = ui
        .ctx()
        .animate_bool_with_time(id.with("visible"), show, duration * 0.75);
    let mut clicked = false;
    if opacity > 0.001 && viewport.height() > size {
        let corner = viewport.right_bottom()
            - vec2(
                clearance + if touch { 6. } else { 12. },
                if touch { 6. } else { 10. },
            );
        let hit = Rect::from_min_size(corner - Vec2::splat(size), Vec2::splat(size));
        let hovered = if show {
            let response = ui.interact(hit, id, Sense::click());
            response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, label));
            clicked = response.clicked();
            let hovered = response.hovered() || response.has_focus();
            if !touch {
                response
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(label);
            }
            hovered
        } else {
            false
        };
        let hot = ui
            .ctx()
            .animate_bool_with_time(id.with("hover"), hovered, duration * 0.6);
        let mut p = ui.painter().with_clip_rect(viewport);
        p.multiply_opacity(opacity);
        let r = hit
            .shrink(if touch { 2. } else { 1. })
            .translate(vec2(0., (1. - opacity) * 4. - hot * 2.));
        let fill = if ui.visuals().dark_mode {
            Color32::from_rgb(18, 35, 38)
        } else {
            Color32::from_rgb(230, 247, 242)
        };
        crate::pixel::panel(
            &p,
            r.translate(vec2(0., 3.)),
            Color32::from_black_alpha(64),
            Stroke::NONE,
        );
        crate::pixel::panel(
            &p,
            r,
            fill.lerp_to_gamma(accent, 0.14 * hot),
            Stroke::new(1_f32, accent.gamma_multiply(0.67 + 0.33 * hot)),
        );
        let center = r.center().round();
        for y in [-6., 0.] {
            for x in -3_i32..=3 {
                let point = center + vec2(x as f32 * 2., y + (3 - x.abs()) as f32 * 2.);
                p.rect_filled(Rect::from_center_size(point, Vec2::splat(2.6)), 0, accent);
            }
        }
        if clicked {
            jump = Some(Jump {
                start: time,
                from: output.state.offset.y,
            });
        }
    }
    if let Some(run) = jump {
        let t = if duration > 0. {
            ((time - run.start) as f32 / duration.min(0.22)).clamp(0., 1.)
        } else {
            1.
        };
        let y = extent - (extent - run.from).max(0.) * (1. - t).powi(3);
        if t < 1. && extent - y > 1. {
            let mut state = output.state;
            state.offset.y = y;
            state.store(ui.ctx(), output.id);
            ui.data_mut(|d| d.insert_temp(tween, run));
            ui.ctx().request_repaint();
        } else {
            follow(ui.ctx(), output);
        }
    }
    clicked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn click_rejoins_a_growing_tail_on_desktop_and_touch() {
        for (touch, motion) in [(false, 0.), (false, 0.2), (true, 0.18)] {
            let ctx = Context::default();
            ctx.style_mut(|s| s.animation_time = motion);
            let screen = Rect::from_min_size(Pos2::ZERO, vec2(384., 614.));
            let mut clicked = 0;
            let mut last = 0.;
            for i in 0..28 {
                let pos = screen.right_bottom() - vec2(34., 32.);
                let mut events = vec![Event::PointerMoved(pos)];
                if i == 7 || i == 8 {
                    events.push(Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed: i == 7,
                        modifiers: Modifiers::NONE,
                    });
                }
                let _ = ctx.run(
                    RawInput {
                        time: Some(i as f64 / 30.),
                        screen_rect: Some(screen),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                            let timeline = ScrollArea::vertical()
                                .stick_to_bottom(i > 0)
                                .auto_shrink([false, false]);
                            let output =
                                timeline.show(ui, |ui| ui.add_space(3000. + i as f32 * 30.));
                            if show(ui, &output, "Jump", Color32::GREEN, touch, 0.) {
                                clicked += 1;
                            }
                            last = output.content_size.y
                                - output.inner_rect.height()
                                - output.state.offset.y;
                            if i == 5 {
                                assert!(last > 2100.);
                            }
                        });
                    },
                );
            }
            assert_eq!(clicked, 1);
            assert!(last.abs() < 1., "{last}");
        }
    }
}
