use super::*;

type Point = (u16, u16);

#[derive(Default)]
pub(super) struct View {
    selection: Option<(Point, Point)>,
    preedit: String,
    wheel: f32,
}

pub(super) fn id() -> Id {
    Id::new("terminal-input")
}

impl View {
    pub fn show(
        &mut self,
        ui: &mut Ui,
        session: &mut Session,
        enabled: bool,
        focus: bool,
        notice: &mut String,
    ) {
        let font = TextStyle::Name("terminal".into()).resolve(ui.style());
        let cell = ui.fonts_mut(|fonts| {
            let advance = fonts
                .glyph_width(&font, '0')
                .max(fonts.glyph_width(&font, '汉') / 2.0);
            vec2(
                advance.ceil(),
                fonts.row_height(&font).ceil().max(font.size * 1.35),
            )
        });
        let rect = ui.available_rect_before_wrap().shrink2(vec2(14.0, 4.0));
        let size = Size::new(
            (rect.height() / cell.y) as u16,
            (rect.width() / cell.x) as u16,
        );
        if session.size != size && session.exit.is_none() {
            session.resize(size);
            self.selection = None;
        }
        session.update();
        let response = ui
            .interact(rect, id(), Sense::click_and_drag())
            .on_hover_cursor(CursorIcon::Text);
        if enabled && (focus || response.clicked() || response.drag_started()) {
            response.request_focus();
        }
        if response.clicked() {
            self.selection = None;
        }
        if response.hovered() {
            self.wheel += ui.input(|input| input.smooth_scroll_delta.y) / cell.y;
            if self.wheel.abs() >= 1.0 {
                session.scroll(
                    session
                        .screen
                        .scroll
                        .saturating_add_signed(self.wheel.trunc() as isize),
                );
                self.wheel = self.wheel.fract();
                self.selection = None;
            }
        }
        if response.dragged()
            && let Some((origin, pos)) = ui.input(|input| {
                input
                    .pointer
                    .press_origin()
                    .zip(input.pointer.interact_pos())
            })
        {
            let coord = |pos: Pos2| {
                (
                    ((pos.y - rect.top()) / cell.y).clamp(0.0, (size.rows - 1) as f32) as u16,
                    ((pos.x - rect.left()) / cell.x).clamp(0.0, (size.cols - 1) as f32) as u16,
                )
            };
            let start = coord(origin);
            let end = coord(pos);
            self.selection = Some((start.min(end), start.max(end)));
        }
        let focused = enabled && response.has_focus();
        if focused {
            ui.memory_mut(|memory| {
                memory.set_focus_lock_filter(
                    id(),
                    EventFilter {
                        tab: true,
                        vertical_arrows: true,
                        horizontal_arrows: true,
                        escape: true,
                    },
                )
            });
            if !focus {
                self.keyboard(ui, session, notice);
            }
        } else {
            self.preedit.clear();
        }
        let painter = ui.painter_at(rect);
        let screen = &session.screen;
        let palette = current(ui.ctx());
        let foreground = palette.terminal_text.color();
        let background = palette.terminal.color();
        let dark = background.intensity() < foreground.intensity();
        let origin = |row: u16, col: u16| rect.min + vec2(col as f32 * cell.x, row as f32 * cell.y);
        for (index, glyph) in screen.cells.iter().enumerate() {
            let point = (
                (index / screen.cols as usize) as u16,
                (index % screen.cols as usize) as u16,
            );
            if glyph.is_wide_continuation() {
                continue;
            }
            let selected = self
                .selection
                .is_some_and(|(start, end)| (start..=end).contains(&point));
            if !selected
                && !glyph.has_contents()
                && glyph.bgcolor() == vt100::Color::Default
                && !glyph.inverse()
            {
                continue;
            }
            let position = origin(point.0, point.1);
            let bounds = Rect::from_min_size(
                position,
                vec2(cell.x * if glyph.is_wide() { 2.0 } else { 1.0 }, cell.y),
            );
            let mut fg = color(glyph.fgcolor(), foreground, dark);
            let mut bg = color(glyph.bgcolor(), background, dark);
            if glyph.inverse() {
                std::mem::swap(&mut fg, &mut bg);
            }
            if selected {
                bg = ui.visuals().selection.bg_fill;
                fg = foreground;
            }
            if bg != background {
                painter.rect_filled(bounds, 0, bg);
            }
            if glyph.has_contents() && glyph.contents() != " " {
                if glyph.dim() {
                    fg = fg.gamma_multiply(0.65);
                }
                let mut galley =
                    painter.layout_no_wrap(glyph.contents().to_owned(), font.clone(), fg);
                if galley.size().x > bounds.width() {
                    let size = font.size * bounds.width() / galley.size().x;
                    galley = painter.layout_no_wrap(
                        glyph.contents().to_owned(),
                        FontId::monospace(size),
                        fg,
                    );
                }
                painter.galley(bounds.center() - galley.size() * 0.5, galley, fg);
            }
            if glyph.underline() {
                painter.hline(
                    bounds.x_range(),
                    bounds.bottom() - 1.0,
                    Stroke::new(1.0_f32, fg),
                );
            }
        }
        if let Some((row, col)) = screen.cursor
            && session.exit.is_none()
        {
            let caret = Rect::from_min_size(origin(row, col.min(size.cols - 1)), vec2(2.0, cell.y));
            let energy = ui.ctx().animate_bool(id().with("focus"), focused);
            painter.rect_filled(caret, 0, accent(ui).gamma_multiply(0.32 + 0.68 * energy));
            if focused {
                ui.output_mut(|output| {
                    output.ime = Some(output::IMEOutput {
                        rect,
                        cursor_rect: caret,
                    })
                });
                if !self.preedit.is_empty() {
                    painter.text(
                        caret.right_center(),
                        Align2::LEFT_CENTER,
                        &self.preedit,
                        font,
                        accent(ui),
                    );
                }
            }
        }
        if screen.scroll > 0 {
            let ratio = screen.scroll as f32 / screen.history.max(1) as f32;
            let top = rect.bottom() - ratio * (rect.height() - 32.0) - 32.0;
            painter.vline(
                rect.right() - 1.0,
                top..=top + 32.0,
                Stroke::new(2.0_f32, accent(ui)),
            );
        }
    }

    fn keyboard(&mut self, ui: &Ui, session: &Session, notice: &mut String) {
        let mut bytes = Vec::new();
        let events = ui.input(|input| input.events.clone());
        let composing = events
            .iter()
            .any(|event| matches!(event, Event::Ime(ImeEvent::Commit(_))));
        for event in events {
            match event {
                Event::Text(text) if self.preedit.is_empty() && !composing => {
                    bytes.extend(text.bytes())
                }
                Event::Ime(ImeEvent::Commit(text)) => {
                    self.preedit.clear();
                    bytes.extend(text.bytes());
                }
                Event::Ime(ImeEvent::Preedit(text)) => self.preedit = text,
                Event::Ime(ImeEvent::Disabled) => self.preedit.clear(),
                Event::Paste(text) => {
                    if text.len() > 65536 {
                        *notice = crate::i18n::text("终端单次粘贴不能超过 64 KiB").into();
                        continue;
                    }
                    if text.contains(['\r', '\n']) {
                        *notice = crate::i18n::text("已将粘贴内容的换行替换为空格，请检查后再回车")
                            .into();
                    }
                    bytes.extend(clean_paste(&text).bytes());
                }
                Event::Copy => {
                    if let Some((start, end)) = self.selection.take() {
                        ui.ctx().copy_text(session.copy(start, end));
                    } else {
                        bytes.push(3);
                    }
                }
                Event::Cut => bytes.push(24),
                Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } if self.preedit.is_empty() && !composing => {
                    if modifiers.ctrl && !modifiers.alt {
                        let name = key.name().as_bytes();
                        if name.len() == 1 && name[0].is_ascii_alphabetic() {
                            bytes.push(name[0] & 31);
                            continue;
                        }
                    }
                    let app = session.screen.application_cursor;
                    let seq = match key {
                        Key::Enter => "\r",
                        Key::Tab if modifiers.shift => "\x1b[Z",
                        Key::Tab => "\t",
                        Key::Escape => "\x1b",
                        Key::Backspace => "\x7f",
                        Key::Insert => "\x1b[2~",
                        Key::Delete => "\x1b[3~",
                        Key::PageUp => "\x1b[5~",
                        Key::PageDown => "\x1b[6~",
                        Key::ArrowLeft if modifiers.ctrl => "\x1b[1;5D",
                        Key::ArrowRight if modifiers.ctrl => "\x1b[1;5C",
                        Key::ArrowUp if app => "\x1bOA",
                        Key::ArrowDown if app => "\x1bOB",
                        Key::ArrowRight if app => "\x1bOC",
                        Key::ArrowLeft if app => "\x1bOD",
                        Key::ArrowUp => "\x1b[A",
                        Key::ArrowDown => "\x1b[B",
                        Key::ArrowRight => "\x1b[C",
                        Key::ArrowLeft => "\x1b[D",
                        Key::Home => "\x1b[H",
                        Key::End => "\x1b[F",
                        _ => continue,
                    };
                    bytes.extend(seq.bytes());
                }
                _ => {}
            }
        }
        if !bytes.is_empty() && session.exit.is_none() {
            self.selection = None;
            if session.screen.scroll != 0 {
                session.scroll(0);
            }
            if !session.input(bytes) {
                *notice = crate::i18n::text("终端繁忙，本次输入未发送").into();
            }
        }
    }
}

fn clean_paste(text: &str) -> String {
    text.chars()
        .map(|ch| {
            if ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}') {
                ' '
            } else {
                ch
            }
        })
        .collect()
}

fn color(value: vt100::Color, default: Color32, dark: bool) -> Color32 {
    match value {
        vt100::Color::Default => default,
        vt100::Color::Rgb(red, green, blue) => Color32::from_rgb(red, green, blue),
        vt100::Color::Idx(index @ 0..=15) => {
            let palette = if dark {
                [
                    0x15171a, 0xff7887, 0x6cdb9d, 0xf4d778, 0x87afff, 0xd59aff, 0x77e3ec, 0xd8dce2,
                    0x868f9d, 0xff919d, 0x89ebb6, 0xffe495, 0x9dc0ff, 0xe7bdff, 0x99edf7, 0xffffff,
                ]
            } else {
                [
                    0x14161a, 0x9f2639, 0x0c7540, 0x855a00, 0x1448a0, 0x812a91, 0x006775, 0x252932,
                    0x606873, 0xbd323c, 0x138343, 0x976513, 0x2860c8, 0x933da1, 0x067e8b, 0x3d4350,
                ]
            };
            let rgb = palette[index as usize];
            Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
        }
        vt100::Color::Idx(index @ 16..=231) => {
            let level = |number: u8| if number == 0 { 0 } else { 55 + number * 40 };
            let component = index - 16;
            Color32::from_rgb(
                level(component / 36),
                level(component / 6 % 6),
                level(component % 6),
            )
        }
        vt100::Color::Idx(index) => Color32::from_gray(8 + (index - 232) * 10),
    }
}

#[test]
fn paste_does_not_execute() {
    assert_eq!(
        clean_paste("中文\r\ntext\t\x1b[3~\u{2028}"),
        "中文  text  [3~ "
    );
}
