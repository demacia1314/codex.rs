//! Pane splitters. Keep preferred sizes separate from the temporary viewport clamp.
use super::*;

pub(super) const BOTH: f32 = 226. + 248. + 430.;

pub(super) fn panel_width(saved: u16, full: f32, right: bool, both: bool) -> f32 {
    let (default, min, reserve) = if right {
        ((full - 430.).clamp(248., 348.), 248., 430.)
    } else {
        (
            (full * 0.226).clamp(236., 292.),
            226.,
            if both { 678. } else { 450. },
        )
    };
    let want = if saved == 0 {
        default
    } else {
        f32::from(saved)
    };
    want.clamp(min, (full - reserve).max(min))
}

fn grip(ui: &mut Ui, edge: Rect, id: Id) -> Response {
    let response = ui
        .interact(edge.expand2(vec2(5., 0.)), id, Sense::click_and_drag())
        .on_hover_cursor(CursorIcon::ResizeHorizontal);
    let hot = response.dragged() || response.hovered();
    let tint = accent(ui);
    let x = edge.center().x;
    ui.painter().vline(
        x,
        edge.y_range(),
        if hot {
            Stroke::new(2.0_f32, tint)
        } else {
            line(ui)
        },
    );
    if hot {
        for step in -2..=2 {
            ui.painter().rect_filled(
                Rect::from_center_size(edge.center() + vec2(0., step as f32 * 6.), vec2(6., 3.)),
                0,
                tint,
            );
        }
    }
    response.on_hover_text(tr(
        "拖动调整宽度 · 双击复位",
        "Drag to resize · Double-click to reset",
    ))
}

// Large documents need a wider initial split than Git and task details.
// Resizing a document must not change the saved width of those panels.
pub(super) fn reader_width(ctx: &Context, full: f32) -> f32 {
    let preferred = ctx
        .data(|d| d.get_temp::<f32>(Id::new("reader-width")))
        .unwrap_or((full * 0.49).clamp(374., 820.));
    preferred.clamp(248., (full - 430.).max(248.))
}

pub(super) fn reader_edge(ui: &mut Ui, shown: f32, full: f32) {
    if shown < 0.999 {
        return;
    }
    let bounds = ui.max_rect();
    let edge = Rect::from_center_size(
        bounds.left_center() + vec2(1., 0.),
        vec2(1., bounds.height() - 12.),
    );
    let id = Id::new("reader-width");
    let response = grip(ui, edge, id.with("edge"));
    if response.double_clicked() {
        ui.data_mut(|d| d.remove::<f32>(id));
        ui.ctx().request_repaint();
    } else if response.dragged()
        && let Some(p) = response.interact_pointer_pos()
    {
        ui.data_mut(|d| {
            d.insert_temp(
                id,
                (bounds.right() - p.x).clamp(248., (full - 430.).max(248.)),
            )
        });
        ui.ctx().request_repaint();
    }
}

impl App {
    pub(super) fn panel_edge(
        &mut self,
        ui: &mut Ui,
        right: bool,
        width: f32,
        shown: f32,
        full: f32,
        both: bool,
    ) {
        let rect = ui.max_rect();
        if shown < 0.999 {
            return;
        }
        let i = usize::from(right);
        let x = if right {
            rect.left() + 1.
        } else {
            rect.right() - 1.
        };
        let edge = Rect::from_center_size(pos2(x, rect.center().y), vec2(1., rect.height() - 12.));
        let r = grip(ui, edge, Id::new(("pane-edge", i)));
        if r.double_clicked() {
            self.settings.panel_widths[i] = 0;
        } else if r.dragged()
            && let Some(p) = r.interact_pointer_pos()
        {
            let want = if right {
                rect.right() - p.x
            } else {
                p.x - rect.left()
            };
            let next = panel_width(want.round().max(1.) as u16, full, right, both);
            if (next - width).abs() >= 0.5 {
                self.settings.panel_widths[i] = next.round() as u16;
                ui.ctx().request_repaint();
            }
        }
        if r.double_clicked() || r.drag_stopped() {
            self.edit.panel_widths = self.settings.panel_widths;
            self.persist();
            ui.ctx().request_repaint();
        }
    }
}

pub(super) fn preview_width(ui: &Ui, key: &str, width: f32, default: f32) -> f32 {
    ui.data(|d| d.get_temp::<f32>(Id::new(key)))
        .unwrap_or(default)
        .clamp(146., (width - 268.).max(146.))
}

pub(super) fn preview_edge(ui: &mut Ui, key: &str, left: f32, width: f32, height: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(2., height), Sense::hover());
    let id = Id::new(key);
    let r = grip(ui, rect, id.with("grip"));
    if r.double_clicked() {
        ui.data_mut(|d| d.remove::<f32>(id));
        ui.ctx().request_repaint();
    } else if r.dragged()
        && let Some(p) = r.interact_pointer_pos()
    {
        let next = (left + p.x - rect.center().x).clamp(146., (width - 268.).max(146.));
        ui.data_mut(|d| d.insert_temp(id, next));
        ui.ctx().request_repaint();
    }
}

#[test]
fn width_clamps_without_overwriting_the_desired_size() {
    for w in 790..1800 {
        let w = w as f32;
        let left = if w < BOTH {
            0.
        } else {
            panel_width(510, w, false, true)
        };
        let right = panel_width(620, w - left, true, false);
        assert!(w - left - right >= 430.);
    }
    assert_eq!(panel_width(510, 1850., false, true), 510.);
    assert_eq!(panel_width(0, 1190., false, false).round(), 269.);
}

#[test]
fn preview_drag_tracks_mouse_and_obeys_minimum_width() {
    let ctx = Context::default();
    let frame = |events: Vec<Event>| {
        let mut edge = Pos2::ZERO;
        let mut value = 0.;
        let _ = ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(880., 550.))),
                events,
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.;
                        let w = 820.;
                        let left = preview_width(ui, "drag", w, 260.);
                        ui.add_space(left);
                        edge = ui.cursor().min + vec2(1., 60.);
                        preview_edge(ui, "drag", left, w, 420.);
                        value = preview_width(ui, "drag", w, 260.);
                    });
                });
            },
        );
        (edge, value)
    };
    let (edge, _) = frame(vec![]);
    frame(vec![
        Event::PointerMoved(edge),
        Event::PointerButton {
            pos: edge,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        },
    ]);
    let (_, wide) = frame(vec![Event::PointerMoved(edge + vec2(90., 0.))]);
    assert!((wide - 350.).abs() < 2., "width {wide}");
    let p = edge - vec2(232., 0.);
    let (_, narrow) = frame(vec![Event::PointerMoved(p)]);
    assert_eq!(narrow, 146.);
    frame(vec![Event::PointerButton {
        pos: p,
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    }]);
    assert_eq!(frame(vec![]).1, 146.);
}
