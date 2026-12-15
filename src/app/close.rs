//! Window lifetime and session lifetime are independent. The OS can retire
//! the frontend while a final turn/start acknowledgement is still in flight.
use super::*;
use std::cell::Cell;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    MSG, PostMessageW, WM_CLOSE, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP,
};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

#[derive(Default, Clone, Copy)]
struct Target {
    hwnd: isize,
    area: Option<Rect>,
    pressed: bool,
}

impl Target {
    fn hit(&mut self, hwnd: isize, message: u32, coord: isize) -> bool {
        if hwnd != self.hwnd || hwnd == 0 {
            return false;
        }
        let pos = pos2(coord as i16 as f32, (coord >> 16) as i16 as f32);
        let inside = self.area.is_some_and(|rect| rect.contains(pos));
        match message {
            WM_LBUTTONDOWN => self.pressed = inside,
            WM_LBUTTONUP => return std::mem::take(&mut self.pressed) && inside,
            WM_KILLFOCUS => self.pressed = false,
            _ => {}
        }
        false
    }
}
thread_local! { static TARGET:Cell<Target>=Cell::new(Target::default()); }
type Exit = tokio::task::JoinHandle<anyhow::Result<bool>>;
pub struct Desktop<'a> {
    inner: Option<App>,
    after: &'a mut Option<Exit>,
}
impl<'a> Desktop<'a> {
    pub fn new(app: App, after: &'a mut Option<Exit>) -> Self {
        Self {
            inner: Some(app),
            after,
        }
    }

    // winit supplies the last cursor-move position for mouse buttons. With
    // coalesced moves this can refer to another control. Windows includes the
    // actual client coordinates in each button event, even on a scaled display.
    pub fn message(raw: *const std::ffi::c_void) -> bool {
        // SAFETY: this callback only runs for winit's borrowed Windows MSG.
        let msg = unsafe { &*raw.cast::<MSG>() };
        ime::observe(msg);
        if msg.message == windows_sys::Win32::UI::WindowsAndMessaging::WM_KEYDOWN {
            // Other native viewports share the same winit message hook.
            return !msg.hwnd.is_null()
                && TARGET.get().hwnd == msg.hwnd as isize
                && crate::media::message(msg);
        }
        if !matches!(msg.message, WM_LBUTTONDOWN | WM_LBUTTONUP | WM_KILLFOCUS) {
            return false;
        }
        let mut target = TARGET.get();
        if target.hwnd != msg.hwnd as isize {
            return false;
        }
        let release = msg.message == WM_LBUTTONUP && target.pressed;
        let hit = target.hit(msg.hwnd as isize, msg.message, msg.lParam);
        TARGET.set(target);
        if hit {
            #[cfg(feature = "ui-smoke")]
            crate::trace_close("native close command");
            unsafe {
                PostMessageW(msg.hwnd, WM_CLOSE, 0, 0);
            }
        }
        // Consume both halves of a native close gesture. Do not also click
        // an underlying egui widget at an old cursor location.
        release || (msg.message == WM_LBUTTONDOWN && target.pressed)
    }
}
impl eframe::App for Desktop<'_> {
    #[cfg(feature = "ui-smoke")]
    fn raw_input_hook(&mut self, ctx: &Context, raw: &mut RawInput) {
        if std::env::var("VIEW").as_deref() == Ok("questions-multi")
            && let Some(app) = self.inner.as_ref()
            && let Some((_, entry)) = app.chat.quick_question()
            && let Some(qs) = entry.questions.as_deref()
        {
            // Exercise the rendered controls, without pre-selecting answers in
            // the widget or changing how a normal question starts.
            let scope = (&app.chat.active.id, &entry.turn_id, &entry.id);
            let panel = Id::new(("choice-panel", scope, qs, true));
            let step = ctx.cumulative_frame_nr();
            for (first, j) in [(32_u64, 0_usize), (40, 1), (48, 4)] {
                if (first..=first + 3).contains(&step)
                    && let Some(hit) = ctx.read_response(panel.with((0_usize, j)))
                {
                    let pos = hit.rect.center();
                    raw.events.push(Event::PointerMoved(pos));
                    if step == first + 1 || step == first + 2 {
                        raw.events.push(Event::PointerButton {
                            pos,
                            button: PointerButton::Primary,
                            pressed: step == first + 1,
                            modifiers: Modifiers::NONE,
                        });
                    }
                }
            }
        }
        let probe = match std::env::var("VIEW").as_deref() {
            Ok("workspace-top" | "workspace-top-small") => Some("welcome-workspace-picker"),
            Ok("workspace-bottom-light") => Some("workspace-picker"),
            _ => None,
        };
        if let Some(name) = probe
            && let Some((pos, _)) = ctx.data(|d| d.get_temp::<(Pos2, Id)>(Id::new(name)))
        {
            let step = ctx.cumulative_frame_nr();
            raw.events.push(Event::PointerMoved(pos));
            if matches!(step, 42 | 43) {
                raw.events.push(Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed: step == 42,
                    modifiers: Modifiers::NONE,
                });
            }
        }
        if std::env::var("VIEW").as_deref() == Ok("media-hover")
            && let Some(p) = ctx.data(|d| d.get_temp::<Pos2>(Id::new("cover-probe")))
        {
            raw.events.push(Event::PointerMoved(p));
        }
        let context_probe = match std::env::var("VIEW").as_deref() {
            Ok("image-menu" | "image-menu-light") => Some("image-probe"),
            Ok("link-menu") => Some("link-probe"),
            _ => None,
        };
        if let Some(id) = context_probe
            && let Some(pos) = ctx.data(|d| d.get_temp::<Pos2>(Id::new(id)))
        {
            let step = ctx.cumulative_frame_nr();
            raw.events.push(Event::PointerMoved(pos));
            if matches!(step, 42 | 43) {
                raw.events.push(Event::PointerButton {
                    pos,
                    button: PointerButton::Secondary,
                    pressed: step == 42,
                    modifiers: Modifiers::NONE,
                });
            }
        }
    }
    fn update(&mut self, ctx: &Context, frame: &mut eframe::Frame) {
        let Some(app) = self.inner.as_mut() else {
            return;
        };
        if ctx.input(|i| i.viewport().close_requested()) {
            #[cfg(feature = "ui-smoke")]
            crate::trace_close("window close");
            // Begin cancelling frontend-only extraction before GPU teardown.
            // The session worker has its own process and cancellation flag.
            crate::runtime::stop();
            ctx.send_viewport_cmd(ViewportCommand::Visible(false));
            return;
        }
        app.close_area = None;
        app.update(ctx, frame);
        if let Ok(handle) = frame.window_handle()
            && let RawWindowHandle::Win32(window) = handle.as_raw()
        {
            let hwnd = window.hwnd.get();
            let area = app
                .close_area
                .filter(|(r, layer)| {
                    ctx.memory(|m| m.allows_interaction(*layer))
                        && ctx.layer_id_at(r.center()) == Some(*layer)
                })
                .map(|(r, _)| r * ctx.pixels_per_point());
            let prev = TARGET.get();
            TARGET.set(Target {
                hwnd,
                area,
                pressed: prev.hwnd == hwnd && area.is_some() && prev.pressed,
            });
        }
    }
    fn on_exit(&mut self) {
        #[cfg(feature = "ui-smoke")]
        crate::trace_close("on_exit");
        TARGET.set(Target::default());
        if let Some(mut app) = self.inner.take() {
            if app.save_choice_at.is_some() {
                app.persist();
            }
            app.ctx.set_request_repaint_callback(|_| {});
            let writing = app.shelf.pending()
                || app.media_export.is_some()
                || app.provider_ui.transfer_busy()
                || app.instructions.saving()
                || app.changes.writing();
            let mut updater = app.updater;
            let mut chat = app.chat;
            // Finish a committed install or a two-phase submission concurrently
            // with renderer shutdown. No waits, sleeps or joins on the UI thread.
            *self.after = Some(tokio::spawn(async move {
                updater.finish().await?;
                chat.handoff().await;
                chat.release_temporary_chats();
                chat.save_titles();
                Ok(writing)
            }));
        }
    }
    fn clear_color(&self, visuals: &Visuals) -> [f32; 4] {
        visuals.panel_fill.to_normalized_gamma_f32()
    }
}

#[test]
fn close_requires_matching_press_and_release_on_the_same_window() {
    let mut target = Target {
        hwnd: 4,
        area: Some(Rect::from_min_max(pos2(1200., 0.), pos2(1280., 76.))),
        pressed: false,
    };
    let close = 1240 | (10 << 16);
    assert!(!target.hit(4, WM_LBUTTONUP, close));
    assert!(!target.hit(4, WM_LBUTTONDOWN, close));
    assert!(!target.hit(4, WM_LBUTTONUP, 1130));
    assert!(!target.hit(4, WM_LBUTTONDOWN, close));
    assert!(!target.hit(4, WM_KILLFOCUS, 0));
    assert!(!target.hit(4, WM_LBUTTONUP, close));
    assert!(!target.hit(4, WM_LBUTTONDOWN, close));
    assert!(!target.hit(8, WM_LBUTTONUP, close));
    assert!(target.hit(4, WM_LBUTTONUP, close));
}
