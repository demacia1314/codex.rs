pub use crate::pixel::panel;
use crate::theme::{UiColor, accent, current, ink, line, surface};
use eframe::egui::*;

/// Display position in ticks and signed pressure in the range -1 to 1.
/// Selection still uses the unmodified pointer so a flick can skip stops.
pub(crate) struct Notch {
    pub position: f32,
    pub pressure: f32,
    pub seated: bool,
    pub clear: bool,
}

impl Notch {
    pub(crate) fn at(raw: f32, stride: f32) -> Self {
        // Give the grip a firm seat for almost 40% of each step. Cap both
        // distances in points so a two-stop rail never traps the pointer.
        let hold = 0.195_f32.min(10. / stride);
        let edge = 0.45_f32.min(24. / stride);
        let offset = raw - raw.round();
        let d = offset.abs();
        // Inside the seat the grip moves 1 pt for every 25 pt of input.
        // Smoothstep joins both slopes continuously. No frame history or
        // accumulated velocity, so reversing direction responds immediately.
        let pull = offset * 0.96 * (1. - crate::theme::ease((d - hold) / (edge - hold)));
        Self {
            position: raw - pull,
            pressure: (pull / hold).clamp(-1., 1.),
            seated: d <= hold,
            clear: d >= hold + (edge - hold) * 0.32,
        }
    }
}

// Paint beneath the contents after measuring them, so growth and localization
// never clip the border or force a second layout pass.
pub fn card<R>(ui: &mut Ui, content: impl FnOnce(&mut Ui) -> R) -> R {
    let layer = ui.painter().add(Shape::Noop);
    let margin = if ui.available_width() < 430. { 10 } else { 15 };
    let out = Frame::NONE
        .inner_margin(Margin::symmetric(margin, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            content(ui)
        });
    let rect = out.response.rect;
    if ui.is_rect_visible(rect) {
        let fill = ui
            .visuals()
            .panel_fill
            .lerp_to_gamma(ink(ui), if ui.visuals().dark_mode { 0.066 } else { 0.025 });
        let stroke = Stroke::new(1_f32, fill.lerp_to_gamma(ink(ui), 0.15));
        ui.painter().set(
            layer,
            crate::pixel::panel_shape(ui.painter(), rect, fill, stroke),
        );
    }
    out.inner
}

pub struct Button {
    text: WidgetText,
    fill: Option<Color32>,
    min_size: Vec2,
    selected: bool,
    framed: bool,
}

impl Button {
    pub fn new(text: impl Into<WidgetText>) -> Self {
        Self {
            text: text.into(),
            fill: None,
            min_size: Vec2::ZERO,
            selected: false,
            framed: true,
        }
    }

    pub fn fill(mut self, color: Color32) -> Self {
        self.fill = Some(color);
        self
    }
    pub fn min_size(mut self, size: Vec2) -> Self {
        self.min_size = size;
        self
    }
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }
    pub fn frame_when_inactive(mut self, framed: bool) -> Self {
        self.framed = framed;
        self
    }
}

impl Widget for Button {
    fn ui(self, ui: &mut Ui) -> Response {
        let padding = ui.spacing().button_padding;
        let galley = self.text.into_galley(
            ui,
            Some(TextWrapMode::Truncate),
            (ui.available_width() - padding.x * 2.0 - 8.0).max(24.0),
            TextStyle::Button,
        );
        let in_menu = eframe::egui::containers::menu::is_in_menu(ui);
        let mut size = (galley.size() + padding * 2.0 + vec2(8.0, 3.0))
            .max(self.min_size)
            .max(vec2(26.0, ui.spacing().interact_size.y));
        if in_menu && ui.layout().main_dir().is_vertical() {
            size.x = size.x.max(ui.min_size().x.min(ui.available_width()));
        }
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        response.widget_info(|| {
            WidgetInfo::selected(
                WidgetType::Button,
                ui.is_enabled(),
                self.selected,
                galley.text(),
            )
        });
        if ui.is_rect_visible(rect) {
            let hover = ui.ctx().animate_bool_with_time(
                response.id.with("hover"),
                response.hovered() || response.has_focus(),
                ui.style().animation_time * 0.68,
            );
            let press = ui.ctx().animate_bool_with_time(
                response.id.with("press"),
                response.is_pointer_button_down_on(),
                ui.style().animation_time * 0.35,
            );
            let tone = accent(ui);
            let face = rect
                .shrink2(vec2(0.0, 1.0))
                .shrink(press)
                .translate(vec2(0.0, press));
            let focus = response.has_focus();
            if self.selected {
                panel(
                    ui.painter(),
                    face,
                    tone.gamma_multiply(0.14 + hover * 0.07),
                    Stroke::new(1_f32, tone.gamma_multiply(0.48 + hover * 0.32)),
                );
            } else if in_menu || !self.framed {
                if hover > 0. || response.has_focus() {
                    panel(
                        ui.painter(),
                        face,
                        ink(ui).gamma_multiply(0.09 * hover),
                        Stroke::NONE,
                    );
                }
            } else {
                let fill = self.fill.unwrap_or_else(|| surface(ui));
                let fill = if hover == 0. {
                    fill
                } else {
                    Color32::from(
                        Rgba::from(fill) * (1.0 - hover * 0.08) + Rgba::from(tone) * (hover * 0.08),
                    )
                };
                panel(
                    ui.painter(),
                    face,
                    fill,
                    Stroke::new(1_f32, line(ui).color.lerp_to_gamma(tone, 0.62 * hover)),
                );
            }
            if focus {
                panel(
                    ui.painter(),
                    face,
                    Color32::TRANSPARENT,
                    Stroke::new(1_f32, tone),
                );
            }
            let position = if in_menu {
                face.left_center() + vec2(padding.x + 5., -galley.size().y / 2.)
            } else {
                face.center() - galley.size() * 0.5
            };
            ui.painter()
                .galley(position, galley, if self.selected { tone } else { ink(ui) });
        }
        response.on_hover_cursor(CursorIcon::PointingHand)
    }
}

pub trait PixelUi {
    fn pixel_button(&mut self, text: impl Into<WidgetText>) -> Response;
    fn pixel_small_button(&mut self, text: impl Into<WidgetText>) -> Response;
    fn pixel_selectable_label(&mut self, selected: bool, text: impl Into<WidgetText>) -> Response;
    fn pixel_selectable_value<Value: PartialEq>(
        &mut self,
        current: &mut Value,
        value: Value,
        text: impl Into<WidgetText>,
    ) -> Response;
    fn pixel_switch(&mut self, checked: &mut bool, text: impl Into<WidgetText>) -> Response;
    fn pixel_checkbox(&mut self, checked: &mut bool, text: impl Into<WidgetText>) -> Response;
    fn pixel_menu_button<R>(
        &mut self,
        text: impl Into<WidgetText>,
        content: impl FnOnce(&mut Ui) -> R,
    ) -> InnerResponse<Option<R>>;
}

impl PixelUi for Ui {
    fn pixel_button(&mut self, text: impl Into<WidgetText>) -> Response {
        self.add(Button::new(text))
    }
    fn pixel_small_button(&mut self, text: impl Into<WidgetText>) -> Response {
        self.add(Button::new(text).frame_when_inactive(false))
    }
    fn pixel_selectable_label(&mut self, selected: bool, text: impl Into<WidgetText>) -> Response {
        self.add(
            Button::new(text)
                .selected(selected)
                .frame_when_inactive(false),
        )
    }
    fn pixel_selectable_value<Value: PartialEq>(
        &mut self,
        current: &mut Value,
        value: Value,
        text: impl Into<WidgetText>,
    ) -> Response {
        let mut response = self.pixel_selectable_label(*current == value, text);
        if response.clicked() && *current != value {
            *current = value;
            response.mark_changed();
        }
        response
    }
    fn pixel_switch(&mut self, checked: &mut bool, text: impl Into<WidgetText>) -> Response {
        let g = text.into().into_galley(
            self,
            Some(TextWrapMode::Wrap),
            (self.available_width() - 49.).max(65.),
            TextStyle::Button,
        );
        let (rect, mut r) = self.allocate_exact_size(
            vec2(g.size().x + 49., (g.size().y + 4.).max(30.)),
            Sense::click(),
        );
        if r.clicked() {
            *checked = !*checked;
            r.mark_changed();
        }
        r.widget_info(|| {
            WidgetInfo::selected(WidgetType::Checkbox, self.is_enabled(), *checked, g.text())
        });
        if !self.is_rect_visible(rect) {
            return r;
        }
        let tone = accent(self);
        let hover = self
            .ctx()
            .animate_bool(r.id.with("hover"), r.hovered() || r.has_focus());
        let progress = crate::theme::ease(self.ctx().animate_bool_with_time(
            r.id.with("on"),
            *checked,
            self.style().animation_time * 0.75,
        ));
        let center = rect.left_center() + vec2(18., 0.);
        let track = Rect::from_center_size(center, vec2(34., 18.));
        let fill = surface(self).lerp_to_gamma(tone, progress * 0.28);
        panel(
            self.painter(),
            track,
            fill,
            Stroke::new(
                1_f32,
                line(self)
                    .color
                    .lerp_to_gamma(tone, progress.max(hover * 0.8)),
            ),
        );
        let thumb = center + vec2(14. * progress - 7., 0.);
        self.painter()
            .rect_filled(Rect::from_center_size(thumb, vec2(12., 8.)), 0, ink(self));
        self.painter()
            .rect_filled(Rect::from_center_size(thumb, vec2(8., 12.)), 0, ink(self));
        self.painter().galley(
            rect.left_center() + vec2(46., -g.size().y * 0.5),
            g,
            ink(self),
        );
        r.on_hover_cursor(CursorIcon::PointingHand)
    }
    fn pixel_checkbox(&mut self, checked: &mut bool, text: impl Into<WidgetText>) -> Response {
        let galley = text.into().into_galley(
            self,
            Some(TextWrapMode::Extend),
            f32::INFINITY,
            TextStyle::Button,
        );
        let width = if galley.is_empty() {
            26.0
        } else {
            32.0 + galley.size().x
        };
        let (rect, mut response) =
            self.allocate_exact_size(vec2(width, galley.size().y.max(30.0)), Sense::click());
        if response.clicked() {
            *checked = !*checked;
            response.mark_changed();
        }
        response.widget_info(|| {
            WidgetInfo::selected(
                WidgetType::Checkbox,
                self.is_enabled(),
                *checked,
                galley.text(),
            )
        });
        if !self.is_rect_visible(rect) {
            return response;
        }
        let center = pos2(rect.left() + 12.0, rect.center().y);
        let border = if *checked || response.hovered() || response.has_focus() {
            Stroke::new(1.0_f32, accent(self))
        } else {
            line(self)
        };
        panel(
            self.painter(),
            Rect::from_center_size(center, Vec2::splat(18.0)),
            surface(self),
            border,
        );
        if *checked {
            for (horizontal, vertical) in [(0, 3), (1, 4), (2, 5), (3, 4), (4, 3), (5, 2), (6, 1)] {
                let position =
                    center + vec2(horizontal as f32 * 1.5 - 4.5, vertical as f32 * 1.5 - 4.5);
                self.painter().rect_filled(
                    Rect::from_min_size(position, Vec2::splat(2.0)),
                    0,
                    accent(self),
                );
            }
        }
        self.painter().galley(
            pos2(rect.left() + 30.0, rect.center().y - galley.size().y * 0.5),
            galley,
            ink(self),
        );
        response.on_hover_cursor(CursorIcon::PointingHand)
    }
    fn pixel_menu_button<R>(
        &mut self,
        text: impl Into<WidgetText>,
        content: impl FnOnce(&mut Ui) -> R,
    ) -> InnerResponse<Option<R>> {
        let response = self.add(Button::new(text).frame_when_inactive(false));
        let inner = Popup::menu(&response)
            .show(content)
            .map(|result| result.inner);
        InnerResponse { inner, response }
    }
}

pub struct TextEdit<'text> {
    inner: eframe::egui::TextEdit<'text>,
}

impl<'text> TextEdit<'text> {
    pub fn singleline(text: &'text mut dyn TextBuffer) -> Self {
        Self {
            // Windows IMEs may emit Enter in the same frame as Commit or the
            // next one. A form field should not relinquish focus on either.
            inner: eframe::egui::TextEdit::singleline(text).return_key(None),
        }
    }
    pub fn submit_on_enter(mut self, ctx: &Context) -> Self {
        // Only a prompt which explicitly submits on Enter opts back in.
        // Keep preedit active across frames with no IME events.
        let focus = ctx.memory(|memory| memory.focused());
        let key = Id::new(("prompt-ime", focus));
        let mut composing = ctx.data(|data| data.get_temp::<bool>(key).unwrap_or(false));
        let mut skip = composing;
        ctx.input(|input| {
            for event in &input.events {
                if let Event::Ime(ime) = event {
                    skip = true;
                    composing = matches!(ime, ImeEvent::Enabled | ImeEvent::Preedit(_));
                }
            }
        });
        ctx.data_mut(|data| data.insert_temp(key, composing));
        if !skip {
            self.inner = self
                .inner
                .return_key(KeyboardShortcut::new(Modifiers::NONE, Key::Enter));
        }
        self
    }
    pub fn multiline(text: &'text mut dyn TextBuffer) -> Self {
        Self {
            inner: eframe::egui::TextEdit::multiline(text),
        }
    }
    pub fn hint_text(mut self, text: impl Into<WidgetText>) -> Self {
        self.inner = self.inner.hint_text(text.into().weak());
        self
    }
    pub fn desired_width(mut self, width: f32) -> Self {
        self.inner = self.inner.desired_width(width);
        self
    }
    pub fn desired_rows(mut self, rows: usize) -> Self {
        self.inner = self.inner.desired_rows(rows);
        self
    }
    pub fn char_limit(mut self, limit: usize) -> Self {
        self.inner = self.inner.char_limit(limit);
        self
    }
    pub fn password(mut self, password: bool) -> Self {
        self.inner = self.inner.password(password);
        self
    }
    pub fn background_color(mut self, color: Color32) -> Self {
        self.inner = self.inner.background_color(color);
        self
    }
    pub fn show(self, ui: &mut Ui) -> text_edit::TextEditOutput {
        let background = ui.painter().add(Shape::Noop);
        let padding = vec2(10.0, 6.0);
        let output = self.inner.frame(false).margin(padding).show(ui);
        if !ui.is_rect_visible(output.response.rect) {
            return output;
        }
        let fill = current(ui.ctx()).sidebar.color();
        let focus = ui.ctx().animate_bool_with_time(
            output.response.id.with("lit"),
            output.response.has_focus(),
            ui.style().animation_time * 0.6,
        );
        let hovered = ui
            .ctx()
            .animate_bool(output.response.id.with("hover"), output.response.hovered());
        let stroke = line(ui)
            .color
            .lerp_to_gamma(accent(ui), focus.max(hovered * 0.45));
        let p = ui.painter();
        p.set(
            background,
            crate::pixel::panel_shape(
                p,
                output.response.rect,
                fill.lerp_to_gamma(accent(ui), focus * 0.025),
                Stroke::new(1_f32, stroke),
            ),
        );
        output
    }
}

impl Widget for TextEdit<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        self.show(ui).response
    }
}

pub fn color(ui: &mut Ui, rgb: &mut [u8; 3]) {
    let response = ui.add(
        Button::new("")
            .min_size(vec2(26.0, 24.0))
            .fill(Color32::from_rgb(rgb[0], rgb[1], rgb[2])),
    );
    Popup::menu(&response).show(|ui| {
        let mut value = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
        if color_picker::color_picker_color32(ui, &mut value, color_picker::Alpha::Opaque) {
            *rgb = [value.r(), value.g(), value.b()];
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enter() -> Event {
        Event::Key {
            key: Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }
    }

    fn edit_frame(ctx: &Context, value: &mut String, events: Vec<Event>, submit: bool) -> bool {
        let input = RawInput {
            events,
            ..Default::default()
        };
        let mut focused = false;
        let _ = ctx.run(input, |ctx| {
            CentralPanel::default().show(ctx, |ui| {
                let mut field = TextEdit::singleline(value);
                if submit {
                    field = field.submit_on_enter(ctx);
                }
                let response = ui.add(field);
                if ctx.cumulative_frame_nr() == 0 {
                    response.request_focus();
                }
                focused = response.has_focus();
            });
        });
        focused
    }

    #[test]
    fn chinese_commit_and_enter_keep_settings_field_ready_for_english() {
        for delayed_enter in [false, true] {
            let ctx = Context::default();
            let mut value = String::new();
            edit_frame(&ctx, &mut value, vec![], false);
            edit_frame(&ctx, &mut value, vec![], false);
            let composing = vec![
                Event::Ime(ImeEvent::Enabled),
                Event::Ime(ImeEvent::Preedit("zhong".into())),
            ];
            assert!(edit_frame(&ctx, &mut value, composing, false));
            let mut commit = vec![
                Event::Ime(ImeEvent::Commit("中".into())),
                Event::Ime(ImeEvent::Disabled),
            ];
            if !delayed_enter {
                commit.push(enter());
            }
            assert!(edit_frame(&ctx, &mut value, commit, false));
            if delayed_enter {
                assert!(edit_frame(&ctx, &mut value, vec![enter()], false));
            }
            assert!(edit_frame(
                &ctx,
                &mut value,
                vec![Event::Text("Rust".into())],
                false
            ));
            assert_eq!(value, "中Rust");
        }
    }

    #[test]
    fn prompt_enter_only_submits_outside_ime_composition() {
        let ctx = Context::default();
        let mut value = String::new();
        edit_frame(&ctx, &mut value, vec![], true);
        edit_frame(&ctx, &mut value, vec![], true);
        let composing = vec![
            Event::Ime(ImeEvent::Enabled),
            Event::Ime(ImeEvent::Preedit("han".into())),
        ];
        assert!(edit_frame(&ctx, &mut value, composing, true));
        assert!(edit_frame(&ctx, &mut value, vec![enter()], true));
        let commit = vec![
            Event::Ime(ImeEvent::Commit("汉".into())),
            Event::Ime(ImeEvent::Disabled),
        ];
        assert!(edit_frame(&ctx, &mut value, commit, true));
        assert_eq!(value, "汉");
        assert!(!edit_frame(&ctx, &mut value, vec![enter()], true));
    }
}
