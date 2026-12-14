//! winit exposes a physical key even for VK_PROCESSKEY. egui-winit then
//! falls back to that key when the logical key is Process. Some Windows IMEs
//! draw their own candidate window, with no Preedit event in the editor.
use eframe::egui::{Event, ImeEvent, Key, Plugin, RawInput, ViewportId};
use std::cell::RefCell;
use std::collections::VecDeque;
use windows_sys::Win32::UI::{
    Input::KeyboardAndMouse::{GetFocus, VK_PROCESSKEY},
    WindowsAndMessaging::{MSG, WM_KEYDOWN, WM_KILLFOCUS, WM_SYSKEYDOWN},
};

#[derive(Default)]
struct Pending {
    window: isize,
    keys: VecDeque<(Key, bool)>,
}
thread_local! { static PENDING:RefCell<Pending>=RefCell::default(); }

// Only track edit/navigation keys for the focused window. Don't intercept
// native messages: TranslateMessage and the IME must still see them.
pub(super) fn observe(msg: &MSG) {
    if msg.message == WM_KILLFOCUS {
        PENDING.with_borrow_mut(|p| p.keys.clear());
        return;
    }
    if !matches!(msg.message, WM_KEYDOWN | WM_SYSKEYDOWN) {
        return;
    }
    let key = match (msg.lParam >> 16) & 0xff {
        0x0e => Key::Backspace,
        0x53 => Key::Delete,
        0x1c => Key::Enter,
        0x0f => Key::Tab,
        0x01 => Key::Escape,
        0x48 => Key::ArrowUp,
        0x50 => Key::ArrowDown,
        0x4b => Key::ArrowLeft,
        0x4d => Key::ArrowRight,
        0x47 => Key::Home,
        0x4f => Key::End,
        0x49 => Key::PageUp,
        0x51 => Key::PageDown,
        _ => return,
    };
    PENDING.with_borrow_mut(|pending| {
        if pending.window != msg.hwnd as isize {
            pending.window = msg.hwnd as isize;
            pending.keys.clear();
        }
        if pending.keys.len() == 256 {
            pending.keys.pop_front();
        }
        pending
            .keys
            .push_back((key, msg.wParam == VK_PROCESSKEY as usize));
    });
}

#[derive(Default)]
pub(super) struct Composition {
    editing: Option<ViewportId>,
}

impl Plugin for Composition {
    fn debug_name(&self) -> &'static str {
        "Windows IME"
    }
    fn input_hook(&mut self, raw: &mut RawInput) {
        if !raw.focused {
            if self.editing == Some(raw.viewport_id) {
                self.editing = None;
            }
            return;
        }
        if raw.events.is_empty() {
            return;
        }
        PENDING.with_borrow_mut(|pending| {
            // SAFETY: called on winit's UI thread. GetFocus is read-only.
            if !pending.keys.is_empty() && pending.window == unsafe { GetFocus() } as isize {
                self.filter(raw, &mut pending.keys);
                pending.keys.clear();
            } else {
                self.filter(raw, &mut VecDeque::new());
            }
        });
    }
}
impl Composition {
    fn filter(&mut self, raw: &mut RawInput, keys: &mut VecDeque<(Key, bool)>) {
        let current = Some(raw.viewport_id);
        raw.events.retain(|event| {
            match event {
                Event::Ime(ImeEvent::Preedit(s)) => {
                    self.editing = (!s.is_empty()).then_some(raw.viewport_id)
                }
                Event::Ime(ImeEvent::Commit(_) | ImeEvent::Disabled)
                | Event::WindowFocused(false)
                | Event::PointerButton { pressed: true, .. } => self.editing = None,
                Event::Key {
                    key, pressed: true, ..
                } => {
                    // Consume one marker per press, not all occurrences in
                    // a frame. The next Backspace may be a real edit.
                    if let Some(i) = keys.iter().position(|(k, _)| k == key)
                        && matches!(keys.remove(i), Some((_, true)))
                    {
                        return false;
                    }
                    if self.editing == current
                        && matches!(
                            key,
                            Key::Backspace
                                | Key::Delete
                                | Key::Enter
                                | Key::Tab
                                | Key::Escape
                                | Key::ArrowUp
                                | Key::ArrowDown
                                | Key::ArrowLeft
                                | Key::ArrowRight
                                | Key::Home
                                | Key::End
                                | Key::PageUp
                                | Key::PageDown
                        )
                    {
                        return false;
                    }
                }
                _ => {}
            }
            true
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{CentralPanel, Context, Id, Modifiers, TextEdit};
    fn down(key: Key) -> Event {
        Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }
    }
    #[test]
    fn composition_edits_only_the_preedit_and_then_releases_backspace() {
        let ctx = Context::default();
        ctx.add_plugin(Composition::default());
        let id = Id::new("draft");
        let mut draft = "你".to_string();
        let mut edit = |events| {
            let _ = ctx.run(
                RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        ui.memory_mut(|m| m.request_focus(id));
                        ui.add(TextEdit::multiline(&mut draft).id(id));
                    });
                },
            );
            draft.clone()
        };
        assert_eq!(edit(vec![]), "你");
        assert_eq!(
            edit(vec![
                Event::Ime(ImeEvent::Enabled),
                Event::Ime(ImeEvent::Preedit("shi".into()))
            ]),
            "你shi"
        );
        assert_eq!(
            edit(vec![
                down(Key::Backspace),
                down(Key::Delete),
                down(Key::Enter)
            ]),
            "你shi"
        );
        assert_eq!(edit(vec![Event::Ime(ImeEvent::Preedit("s".into()))]), "你s");
        assert_eq!(
            edit(vec![
                down(Key::Backspace),
                Event::Ime(ImeEvent::Preedit("".into())),
                Event::Ime(ImeEvent::Disabled)
            ]),
            "你"
        );
        assert_eq!(
            edit(vec![
                Event::Ime(ImeEvent::Enabled),
                Event::Ime(ImeEvent::Preedit("hao".into()))
            ]),
            "你hao"
        );
        assert_eq!(
            edit(vec![
                down(Key::Enter),
                Event::Ime(ImeEvent::Commit("好".into())),
                Event::Ime(ImeEvent::Disabled)
            ]),
            "你好"
        );
        assert_eq!(edit(vec![down(Key::Backspace)]), "你");
    }
    #[test]
    fn native_candidate_popup_has_no_preedit_and_can_close_mid_frame() {
        let mut filter = Composition::default();
        for (vk, scan) in [(VK_PROCESSKEY, 14), (VK_PROCESSKEY, 14), (8, 14)] {
            observe(&MSG {
                message: WM_KEYDOWN,
                wParam: vk as usize,
                lParam: scan << 16,
                ..Default::default()
            });
        }
        let mut raw = RawInput {
            events: vec![
                down(Key::Backspace),
                down(Key::Backspace),
                Event::Ime(ImeEvent::Commit("是".into())),
                down(Key::Backspace),
            ],
            ..Default::default()
        };
        PENDING.with_borrow_mut(|p| filter.filter(&mut raw, &mut p.keys));
        assert_eq!(
            raw.events,
            [
                Event::Ime(ImeEvent::Commit("是".into())),
                down(Key::Backspace)
            ]
        );
    }
    #[test]
    fn focus_change_drops_stale_composition() {
        let mut filter = Composition::default();
        let mut raw = RawInput {
            events: vec![Event::Ime(ImeEvent::Preedit("s".into()))],
            ..Default::default()
        };
        filter.input_hook(&mut raw);
        raw.focused = false;
        filter.input_hook(&mut raw);
        raw.focused = true;
        raw.events = vec![down(Key::Backspace)];
        filter.input_hook(&mut raw);
        assert_eq!(raw.events.len(), 1);
    }
}
