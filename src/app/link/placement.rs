//! Place Link only on launch or explicit recall. Native window management
//! owns position and size between those events, including while pinning.
use super::*;
use crate::config::LinkWindow;
use windows_sys::Win32::{
    Foundation::RECT,
    Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL, MONITORINFO,
        MonitorFromRect,
    },
};

const DEFAULT: Vec2 = Vec2::new(356., 500.);
const MINIMUM: Vec2 = Vec2::new(304., 360.);
const GAP: f32 = 8.;

#[derive(Clone, Copy, Default)]
enum Request {
    #[default]
    Open,
    Recall,
    Remeasure(u8),
    Free,
}

fn key() -> Id {
    Id::new("link-placement")
}

pub(super) fn request(ctx: &Context, open: bool, launcher: Option<Pos2>) {
    let action = if open { Request::Recall } else { Request::Open };
    ctx.data_mut(|d| {
        d.insert_temp(key(), action);
        d.insert_temp(key().with("launcher"), launcher);
        d.remove::<LinkWindow>(key());
    });
}

// The first observation after docking is the baseline, not a preference.
// An untouched window should still follow the main app if it moves.
pub(super) fn changed(ctx: &Context) -> Option<LinkWindow> {
    let sample = ctx.input(|i| {
        let v = i.viewport();
        if v.minimized == Some(true) || v.maximized == Some(true) || v.fullscreen == Some(true) {
            return None;
        }
        let pos = v.outer_rect?.min * i.pixels_per_point();
        let size = v.inner_rect?.size();
        if !pos.is_finite() || !size.is_finite() || size.min_elem() <= 0. {
            return None;
        }
        Some(LinkWindow {
            position: [pos.x.round() as i32, pos.y.round() as i32],
            size: [size.x, size.y],
        })
    })?;
    ctx.data_mut(|d| {
        let last = d.get_temp::<LinkWindow>(key());
        if last == Some(sample) {
            return None;
        }
        d.insert_temp(key(), sample);
        last.map(|_| sample)
    })
}

#[derive(Clone, Copy)]
pub(super) struct Placement {
    // The work area is in physical desktop pixels. The launcher is measured
    // in parent points. A restored window may be on a different DPI monitor.
    work: Rect,
    dock: Rect,
    scale: f32,
    action: Request,
    saved: Option<LinkWindow>,
}

fn work_area(physical: Rect, nearest: bool) -> Option<Rect> {
    let rect = RECT {
        left: physical.left().round() as i32,
        top: physical.top().round() as i32,
        right: physical.right().round() as i32,
        bottom: physical.bottom().round() as i32,
    };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: Both Win32 calls are synchronous. The input and output buffers
    // live through the calls. Windows owns the borrowed monitor handle.
    unsafe {
        let monitor = MonitorFromRect(
            &rect,
            if nearest {
                MONITOR_DEFAULTTONEAREST
            } else {
                MONITOR_DEFAULTTONULL
            },
        );
        if monitor.is_null() || GetMonitorInfoW(monitor, &mut info) == 0 {
            return None;
        }
    }
    let r = info.rcWork;
    (r.left < r.right && r.top < r.bottom).then(|| {
        Rect::from_min_max(
            pos2(r.left as f32, r.top as f32),
            pos2(r.right as f32, r.bottom as f32),
        )
    })
}

fn origin(saved: LinkWindow) -> Pos2 {
    pos2(saved.position[0] as f32, saved.position[1] as f32)
}

fn restore(
    saved: LinkWindow,
    lookup: impl FnOnce(Rect) -> Option<Rect>,
) -> Option<(LinkWindow, Rect)> {
    if !saved
        .size
        .into_iter()
        .all(|n| n.is_finite() && n > 0. && n <= 16384.)
    {
        return None;
    }
    // Allow a snapped window's invisible border to extend just past the
    // monitor. Never snap an unplugged display's coordinates to another one.
    let caption = Rect::from_min_size(origin(saved), Vec2::splat(32.));
    Some((saved, lookup(caption)?))
}

pub(super) fn begin(
    ctx: &Context,
    builder: &mut ViewportBuilder,
    saved: Option<LinkWindow>,
) -> Option<Placement> {
    let action = ctx
        .data(|d| d.get_temp::<Request>(key()))
        .unwrap_or_default();
    if matches!(action, Request::Free) {
        return None;
    }
    let launcher = ctx.data_mut(|d| {
        d.insert_temp(key(), Request::Free);
        d.get_temp::<Option<Pos2>>(key().with("launcher")).flatten()
    });
    let (screen, scale) = ctx.input(|i| {
        let v = i.viewport();
        (v.inner_rect.or(v.outer_rect), i.pixels_per_point())
    });
    let main = screen.unwrap_or_else(|| ctx.content_rect());
    let anchor = launcher
        .map(|pos| main.min + pos.to_vec2())
        .unwrap_or_else(|| main.right_bottom() - vec2(12., 33.));
    let (saved, work) =
        if let Some((saved, work)) = saved.and_then(|s| restore(s, |r| work_area(r, false))) {
            (Some(saved), work)
        } else {
            let area = main * scale;
            (None, work_area(area, true).unwrap_or(area))
        };
    let placement = Placement {
        dock: Rect::from_min_max(main.min + Vec2::splat(GAP), anchor - vec2(0., GAP)),
        work,
        scale,
        action,
        saved,
    };
    if matches!(action, Request::Open) {
        let (pos, size) = placement.fit(scale, Vec2::ZERO);
        builder.position = Some(pos / scale);
        builder.inner_size = Some(size);
        builder.min_inner_size = Some(MINIMUM.min(size));
        builder.visible = Some(false);
    }
    Some(placement)
}

impl Placement {
    // Return the physical outer origin and logical client size. Fit the
    // complete window (including the measured title bar) in the work area.
    fn fit(&self, child_scale: f32, frame: Vec2) -> (Pos2, Vec2) {
        let scale = if self.saved.is_some() {
            child_scale
        } else {
            self.scale
        };
        let safe = (self.work / scale).shrink(GAP);
        let desired = self.saved.map_or_else(
            || DEFAULT.min(self.dock.size() - frame),
            |s| Vec2::from(s.size),
        );
        let size = desired
            .max(MINIMUM)
            .min((safe.size() - frame).max(Vec2::splat(1.)));
        let outer = size + frame;
        let pos = self
            .saved
            .map_or_else(|| self.dock.max - outer, |s| origin(s) / scale);
        (pos.min(safe.max - outer).max(safe.min) * scale, size)
    }

    // eframe applies commands after painting. Check the resulting bounds
    // before revealing. Never keep correcting the window during a drag.
    pub(super) fn apply(self, ctx: &Context) {
        let (inner, outer, scale, minimized, maximized) = ctx.input(|i| {
            let v = i.viewport();
            (
                v.inner_rect,
                v.outer_rect,
                i.pixels_per_point(),
                v.minimized == Some(true),
                v.maximized == Some(true),
            )
        });
        let mut remeasure = false;
        if minimized || maximized {
            if minimized {
                ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
            }
            if maximized {
                ctx.send_viewport_cmd(ViewportCommand::Maximized(false));
            }
            remeasure = true;
        } else if let (Some(inner), Some(outer)) = (inner, outer) {
            let frame = (outer.size() - inner.size()).max(Vec2::ZERO);
            let (pos, size) = self.fit(scale, frame);
            if (outer.min * scale - pos).abs().max_elem() > 0.75 {
                ctx.send_viewport_cmd(ViewportCommand::OuterPosition(pos / scale));
                remeasure = true;
            }
            ctx.send_viewport_cmd(ViewportCommand::MinInnerSize(MINIMUM.min(size)));
            if (size - inner.size()).abs().max_elem() * scale > 0.75 {
                ctx.send_viewport_cmd(ViewportCommand::InnerSize(size));
                remeasure = true;
            }
            remeasure |= self.saved.is_none() && (self.scale - scale).abs() > 0.001;
        } else {
            remeasure = true;
        }
        let attempt = match self.action {
            Request::Remeasure(n) => n,
            _ => 0,
        };
        if remeasure && attempt < 3 {
            ctx.data_mut(|d| d.insert_temp(key(), Request::Remeasure(attempt + 1)));
            ctx.request_repaint_of(ViewportId::ROOT);
            return;
        }
        if !remeasure {
            let _ = changed(ctx);
        }
        ctx.send_viewport_cmd(ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(ViewportCommand::Focus);
    }
}

pub(super) fn embedded<'a>(ctx: &Context, open: &'a mut bool) -> Window<'a> {
    let bounds = ctx.content_rect().shrink(GAP);
    let limit = (bounds.size() - vec2(20., 50.)).max(Vec2::splat(1.));
    Window::new("codex.rs · Link")
        .open(open)
        .pivot(Align2::RIGHT_BOTTOM)
        .constrain_to(bounds)
        .min_size(MINIMUM.min(limit))
        .default_size(DEFAULT.min(limit))
        .max_size(limit)
        .default_pos(bounds.right_bottom() - vec2(4., 33.))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: Vec2 = Vec2::new(16., 39.);

    fn placement(main: Rect, work: Rect) -> Placement {
        Placement {
            dock: Rect::from_min_max(main.min + Vec2::splat(GAP), main.max - vec2(12., 33. + GAP)),
            work,
            scale: 1.,
            action: Request::Open,
            saved: None,
        }
    }

    #[test]
    fn docks_inside_even_with_room_beside_and_leaves_the_launcher_visible() {
        let work = Rect::from_min_max(pos2(48., 0.), pos2(1920., 1020.));
        for height in [550., 780., 900.] {
            let main = Rect::from_min_size(pos2(80., 40.), vec2(1190., height));
            let (pos, size) = placement(main, work).fit(1., FRAME);
            let outer = Rect::from_min_size(pos, size + FRAME);
            assert_eq!(outer.right_bottom(), main.max - vec2(12., 33. + GAP));
            assert!(main.contains_rect(outer));
            assert_eq!(size.x, DEFAULT.x);
        }
        let (pos, size) = placement(work.expand(60.), work).fit(1., FRAME);
        assert!(work.contains_rect(Rect::from_min_size(pos, size + FRAME)));
    }

    #[test]
    fn restored_origin_and_size_survive_restart_and_mixed_dpi() {
        let previous = LinkWindow {
            position: [-2320, -1300],
            size: [570., 650.],
        };
        let settings = Settings {
            link_window: Some(previous),
            ..Default::default()
        };
        let loaded: Settings =
            serde_json::from_slice(&serde_json::to_vec(&settings).unwrap()).unwrap();
        let saved = loaded.link_window.unwrap();
        assert_eq!(saved, previous);
        let work = Rect::from_min_size(pos2(-2560., -1440.), vec2(2560., 1440.));
        let parent = Rect::from_min_size(Pos2::ZERO, vec2(1190., 780.));
        let mut dock = placement(parent, work);
        dock.saved = Some(saved);
        for scale in [1., 1.25, 1.5, 1.75] {
            let (pos, size) = dock.fit(scale, FRAME);
            assert!((pos - origin(saved)).length_sq() < 0.01);
            assert_eq!(size, Vec2::from(saved.size));
        }
    }

    #[test]
    fn disconnected_monitor_and_invalid_sizes_revert_to_launcher() {
        let saved = LinkWindow {
            position: [-1310, 0],
            size: [420., 670.],
        };
        let work = Rect::from_min_size(Pos2::ZERO, vec2(1920., 1040.));
        assert!(restore(saved, |caption| work.intersects(caption).then_some(work)).is_none());
        assert!(
            restore(
                LinkWindow {
                    size: [0., 300.],
                    ..saved
                },
                |_| Some(work)
            )
            .is_none()
        );
        assert!(
            restore(
                LinkWindow {
                    size: [f32::INFINITY, 300.],
                    ..saved
                },
                |_| Some(work)
            )
            .is_none()
        );
    }

    #[test]
    fn negative_origin_mixed_dpi_and_small_work_areas_bound_the_whole_window() {
        for scale in [1., 1.25, 1.5, 2.] {
            for pixels in [vec2(640., 480.), vec2(1280., 720.), vec2(2560., 1440.)] {
                let area = Rect::from_min_size(pos2(-2560., -1440.), pixels);
                let mut dock = placement(area / scale, area);
                dock.scale = scale;
                for saved in [
                    None,
                    Some(LinkWindow {
                        position: [-2200, -1240],
                        size: [540., 790.],
                    }),
                ] {
                    dock.saved = saved;
                    let (pos, size) = dock.fit(scale, FRAME);
                    let outer = Rect::from_min_size(pos, (size + FRAME) * scale);
                    assert!(area.contains_rect(outer), "{area:?} {outer:?} at {scale}");
                }
            }
        }
    }

    #[test]
    fn remember_only_changes_to_the_normal_window() {
        let ctx = Context::default();
        let sample = |pos: Pos2, size: Vec2, min: bool, max: bool| {
            let mut input = RawInput::default();
            let view = input.viewports.get_mut(&ViewportId::ROOT).unwrap();
            view.inner_rect = Some(Rect::from_min_size(pos, size));
            view.outer_rect = Some(Rect::from_min_size(pos, size + FRAME));
            view.native_pixels_per_point = Some(1.5);
            view.minimized = Some(min);
            view.maximized = Some(max);
            let mut state = None;
            let _ = ctx.run(input, |ctx| state = changed(ctx));
            state
        };
        assert!(sample(Pos2::ZERO, DEFAULT, false, false).is_none());
        assert!(sample(Pos2::ZERO, DEFAULT, false, false).is_none());
        let pos = pos2(-1000., 150.);
        assert_eq!(
            sample(pos, DEFAULT, false, false).unwrap().position,
            [-1500, 225]
        );
        assert_eq!(
            sample(pos, vec2(429., 563.), false, false).unwrap().size,
            [429., 563.]
        );
        assert!(sample(Pos2::ZERO, DEFAULT, true, false).is_none());
        assert!(sample(Pos2::ZERO, DEFAULT, false, true).is_none());
        assert!(sample(pos, vec2(429., 563.), false, false).is_none());
        request(&ctx, false, None);
        assert!(sample(Pos2::ZERO, DEFAULT, false, false).is_none());
    }

    #[test]
    fn only_open_or_recall_repositions_the_window() {
        let ctx = Context::default();
        let _ = ctx.run(RawInput::default(), |ctx| {
            request(ctx, false, Some(pos2(980., 720.)));
            let mut builder = ViewportBuilder::default();
            let placement = begin(ctx, &mut builder, None).unwrap();
            assert_eq!(placement.dock.max, pos2(980., 712.));
            assert_eq!(builder.visible, Some(false));
            assert!(builder.position.is_some());
            let mut update = ViewportBuilder::default().with_window_level(WindowLevel::AlwaysOnTop);
            assert!(begin(ctx, &mut update, None).is_none());
            assert!(update.position.is_none() && update.inner_size.is_none());
            request(ctx, true, None);
            assert!(begin(ctx, &mut update, None).is_some());
            assert!(update.visible.is_none() && update.inner_size.is_none());
            assert!(begin(ctx, &mut update, None).is_none());
        });
    }
}
