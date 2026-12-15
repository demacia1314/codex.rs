//! Floating transcript control. It does not take space in the scroll content,
//! reset the editor or share scroll state between conversations.
use egui::{scroll_area::ScrollAreaOutput, *};

#[derive(Clone, Copy, Default)]
struct Jump {
    start: f64,
    from: f32,
}

/// A late history page or a layout pass can replace egui's scroll anchor.
/// Remember the user's choice separately for each transcript.
pub fn stop_following(ctx: &Context, id: Id) {
    let key = id.with("jump-to-latest");
    ctx.data_mut(|d| {
        d.remove::<Jump>(key.with("travel"));
        d.remove::<bool>(key.with("follow"));
    });
}

pub(crate) fn follow<R>(ctx: &Context, output: &ScrollAreaOutput<R>) {
    let key = output.id.with("jump-to-latest");
    ctx.data_mut(|d| {
        d.remove::<Jump>(key.with("travel"));
        d.insert_temp(key.with("follow"), true);
    });
    let mut state = scroll_area::State::default();
    state.offset.y = (output.content_size.y - output.inner_rect.height()).max(0.);
    state.store(ctx, output.id);
    ctx.request_repaint();
}

// The input spans the entire pane, including the space the scroll bar may
// temporarily reserve. Keep the arrow aligned with the input, even when
// that bar appears. Only shift it if a floating tool would cover the hit area.
fn target(viewport: Rect, axis: f32, touch: bool, clearance: f32) -> Option<Rect> {
    let size = if touch { 46. } else { 38. };
    let gap = if touch { 2. } else { 4. };
    let usable = viewport.right() - clearance;
    if viewport.height() < size + gap || usable - viewport.left() < size + 8. {
        return None;
    }
    let half = size * 0.5;
    let x = axis.clamp(viewport.left() + half + 4., usable - half - 4.);
    Some(Rect::from_center_size(
        pos2(x, viewport.bottom() - gap - half),
        Vec2::splat(size),
    ))
}

fn chevrons(p: &Painter, center: Pos2, accent: Color32, contrast: Color32, touch: bool) {
    // Outline only the two glyphs to keep them legible over an image or code.
    let step = if touch { 2.7 } else { 2.4 };
    let center = center.round();
    for (width, color) in [(step + 3., contrast), (step + 0.6, accent)] {
        for row in [-3., 0.] {
            for col in -3_i32..=3 {
                let pos = center + vec2(col as f32, row + (3 - col.abs()) as f32) * step;
                p.rect_filled(Rect::from_center_size(pos, Vec2::splat(width)), 0, color);
            }
        }
    }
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
    let button = target(viewport, ui.max_rect().center().x, touch, clearance);
    let id = output.id.with("jump-to-latest");
    let tween = id.with("travel");
    let (time, interrupt) = ui.input(|input| {
        let region = viewport.with_max_x(ui.max_rect().right());
        let pointer = &input.pointer;
        let wheel = pointer.hover_pos().is_some_and(|p| region.contains(p))
            && input
                .events
                .iter()
                .any(|event| matches!(event, Event::MouseWheel { delta, .. } if delta.y != 0.));
        let drag = pointer.press_origin().is_some_and(|p| {
            region.contains(p)
                && (pointer.is_decidedly_dragging() && pointer.delta().y != 0.
                    || pointer.any_pressed() && p.x >= viewport.right() - 12.)
        });
        (
            input.time,
            wheel || drag || input.key_pressed(Key::PageUp) || input.key_pressed(Key::Home),
        )
    });
    if interrupt {
        stop_following(ui.ctx(), output.id);
    }
    let (mut jump, following) = ui.data_mut(|d| {
        (
            d.remove_temp::<Jump>(tween),
            d.get_temp::<bool>(id.with("follow")).unwrap_or(false),
        )
    });
    let duration = ui.style().animation_time;
    let show = !following && remaining > 24. && button.is_some();
    let opacity = ui
        .ctx()
        .animate_bool_with_time(id.with("visible"), show, duration * 0.75);
    let mut clicked = false;
    if opacity > 0.001
        && let Some(hit) = button
    {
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
        let center = hit.center() + vec2(0., (1. - opacity) * 4. + hot * 2.);
        let contrast = if ui.visuals().dark_mode {
            Color32::from_black_alpha(180)
        } else {
            Color32::from_white_alpha(210)
        };
        chevrons(&p, center, accent, contrast, touch);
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
    } else if following && remaining > 0.5 {
        follow(ui.ctx(), output);
    }
    clicked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrow_tracks_input_center_with_scrollbars_cutouts_and_small_viewports() {
        for (width, height, cutout) in [
            (320., 54., 0.),
            (390., 146., 12.),
            (550., 172., 0.),
            (1200., 656., 48.),
        ] {
            let pane = Rect::from_min_size(pos2(83., 31.), vec2(width, height));
            let mut visible = pane;
            visible.min.x += cutout;
            visible.max.x -= 14.;
            for touch in [true, false] {
                let hit = target(visible, pane.center().x, touch, 24.).unwrap();
                assert!(visible.contains_rect(hit));
                assert_eq!(hit.center().x, pane.center().x);
                assert!(hit.width() >= if touch { 44. } else { 38. });
                assert!((visible.bottom() - hit.bottom()) <= 4.);
                assert!(!hit.contains(visible.right_bottom() - vec2(32., 32.)));
                assert!(target(visible, pane.center().x, touch, width - 25.).is_none());
            }
        }
    }

    #[test]
    fn click_rejoins_a_growing_tail_on_desktop_and_touch() {
        for (touch, motion) in [(false, 0.), (false, 0.2), (true, 0.18)] {
            let ctx = Context::default();
            ctx.style_mut(|s| s.animation_time = motion);
            let screen = Rect::from_min_size(Pos2::ZERO, vec2(384., 614.));
            let mut clicked = 0;
            let mut last = 0.;
            for i in 0..28 {
                let pos = screen.center_bottom() - vec2(0., 24.);
                let mut events = vec![Event::PointerMoved(pos)];
                if i == 7 || i == 8 {
                    events.push(Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed: i == 7,
                        modifiers: Modifiers::NONE,
                    });
                }
                if i == 26 {
                    events.push(Event::MouseWheel {
                        unit: MouseWheelUnit::Point,
                        delta: vec2(0., 128.),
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
                            let mut timeline = ScrollArea::vertical()
                                .stick_to_bottom(i > 0)
                                .auto_shrink([false, false]);
                            // Simulate a delayed page restoring the old viewport after the jump.
                            if i == 18 {
                                timeline =
                                    timeline.stick_to_bottom(false).vertical_scroll_offset(120.);
                            }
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
                            if i == 25 {
                                assert!(last.abs() < 1., "lost the live reply: {last}");
                            }
                        });
                    },
                );
            }
            assert_eq!(clicked, 1);
            assert!(last > 1., "manual scroll was overridden: {last}");
        }
    }
}
