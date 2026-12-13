use crate::theme::{UiColor, accent, current, ink, line, surface};
use eframe::egui::*;
use eframe::emath::GuiRounding;

pub fn panel(painter: &Painter, rect: Rect, fill: Color32, stroke: Stroke) {
    let rect = rect.round_to_pixels(painter.pixels_per_point());
    let cut = 3.0_f32.min(rect.width() / 4.0).min(rect.height() / 4.0);
    let points = vec![
        pos2(rect.left() + cut, rect.top()),
        pos2(rect.right() - cut, rect.top()),
        pos2(rect.right() - cut, rect.top() + cut),
        pos2(rect.right(), rect.top() + cut),
        pos2(rect.right(), rect.bottom() - cut),
        pos2(rect.right() - cut, rect.bottom() - cut),
        pos2(rect.right() - cut, rect.bottom()),
        pos2(rect.left() + cut, rect.bottom()),
        pos2(rect.left() + cut, rect.bottom() - cut),
        pos2(rect.left(), rect.bottom() - cut),
        pos2(rect.left(), rect.top() + cut),
        pos2(rect.left() + cut, rect.top() + cut),
    ];
    if fill != Color32::TRANSPARENT {
        painter.rect_filled(rect.shrink2(vec2(0.0, cut)), 0, fill);
        for top in [rect.top(), rect.bottom() - cut] {
            painter.rect_filled(
                Rect::from_min_size(
                    pos2(rect.left() + cut, top),
                    vec2(rect.width() - cut * 2.0, cut),
                ),
                0,
                fill,
            );
        }
    }
    painter.add(Shape::closed_line(points, stroke));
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
        let size = (galley.size() + padding * 2.0 + vec2(8.0, 3.0))
            .max(self.min_size)
            .max(vec2(26.0, ui.spacing().interact_size.y));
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
            let hover = ui
                .ctx()
                .animate_bool(response.id.with("hover"), response.hovered());
            let press = ui.ctx().animate_bool_with_time(
                response.id.with("press"),
                response.is_pointer_button_down_on(),
                ui.style().animation_time * 0.35,
            );
            let tone = accent(ui);
            let fill = self.fill.unwrap_or_else(|| {
                if self.selected {
                    current(ui.ctx()).selection.color()
                } else {
                    surface(ui)
                }
            });
            let fill = Color32::from(
                Rgba::from(fill) * (1.0 - hover * 0.08) + Rgba::from(tone) * (hover * 0.08),
            );
            let border = if self.selected || response.has_focus() {
                Stroke::new(1.0_f32, tone)
            } else {
                line(ui)
            };
            let face = rect
                .shrink2(vec2(0.0, 1.0))
                .translate(vec2(0.0, press.round()));
            if self.framed || self.selected || hover > 0.0 || response.has_focus() {
                panel(ui.painter(), face, fill, border);
                if self.selected {
                    ui.painter().hline(
                        face.left() + 5.0..=face.right() - 5.0,
                        face.bottom() - 2.0,
                        Stroke::new(2.0_f32, tone),
                    );
                } else if press < 0.5 {
                    ui.painter().hline(
                        face.left() + 5.0..=face.right() - 5.0,
                        face.top() + 1.0,
                        Stroke::new(1.0_f32, ink(ui).gamma_multiply(0.08 + hover * 0.05)),
                    );
                }
            }
            let position = face.center() - galley.size() * 0.5;
            ui.painter().galley(position, galley, ink(ui));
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
        let fill = current(ui.ctx()).sidebar.color();
        let border = if output.response.has_focus() {
            Stroke::new(1.0_f32, accent(ui))
        } else if output.response.hovered() {
            Stroke::new(1.0_f32, crate::theme::muted(ui))
        } else {
            line(ui)
        };
        let painter = ui.painter();
        painter.set(
            background,
            Shape::rect_filled(output.response.rect.shrink(1.0), 0, fill),
        );
        panel(painter, output.response.rect, Color32::TRANSPARENT, border);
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
