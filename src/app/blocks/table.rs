//! Content-sized GFM tables. Leave nested blocks and rich inlines to CommonMark.
use super::*;

pub(super) fn show(ui: &mut Ui, cache: &mut CommonMarkCache, text: &str) {
    let mut start = 0;
    for block in CommonMarkCache::table_blocks(text) {
        let before = &text[start..block.span.start];
        if !before.trim().is_empty() {
            CommonMarkViewer::new().show(ui, cache, before);
        }
        start = block.span.end;
        let available = ui.available_width();
        // Reclaim the side padding of every column on compact screens.
        // This is often enough for one more CJK glyph in the result cell.
        let per_column = available / block.alignment.len().max(1) as f32;
        let pad = (7. + (per_column - 160.) / 12.).clamp(7., 14.);
        let widths = columns(ui, &block.rows, block.alignment.len(), available, pad);
        let width = widths.iter().sum::<f32>();
        let mut draw = |ui: &mut Ui| {
            paint(ui, cache, &block.rows, &block.alignment, &widths, pad);
        };
        if width > available + 0.5 {
            ScrollArea::horizontal()
                .id_salt(ui.next_auto_id().with(block.span.start))
                .auto_shrink([false, true])
                .show(ui, draw);
        } else {
            draw(ui);
        }
    }
    if start == 0 || !text[start..].trim().is_empty() {
        CommonMarkViewer::new().show(ui, cache, &text[start..]);
    }
}

// Cap sampling effort on streaming and very large tables. Measure the label
// of a link rather than its (often much longer) hidden URL.
fn columns(ui: &Ui, rows: &[Vec<&str>], count: usize, available: f32, pad: f32) -> Vec<f32> {
    let body = TextStyle::Body.resolve(ui.style());
    let mono = TextStyle::Monospace.resolve(ui.style());
    // In a docked document, let compact columns (IDs, scores, flags)
    // use just their measured width to leave room for prose.
    let docked = ui
        .stack()
        .iter()
        .any(|node| node.tags().get_any("preview-document").is_some());
    let min = if docked {
        body.size * 2. + 2. * pad
    } else {
        (body.size * 5.2).max(64.) + 2. * pad
    };
    let mut widths = vec![min; count];
    for row in rows.iter().take(32) {
        for (w, value) in widths.iter_mut().zip(row) {
            let (mark, value) = status(value);
            let code = inline_code(value);
            let (sample, font, extra) = if let Some(code) = code {
                (code, &mono, 10.)
            } else {
                let label = value.split_once("](").map_or(value, |(s, _)| s);
                (label, &body, 0.)
            };
            let width = ui
                .painter()
                .layout_no_wrap(sample.chars().take(56).collect(), font.clone(), ink(ui))
                .size()
                .x;
            let width = width
                + extra
                + 2. * pad
                + 3.
                + if mark.is_some() {
                    ui.text_style_height(&TextStyle::Body)
                } else {
                    0.
                };
            *w = w.max(width.min(body.size * 26.));
        }
    }
    // Preserve short identifiers before letting long prose wrap. A very
    // narrow viewport gets an independent horizontal scroll area instead.
    let wanted = widths.iter().sum::<f32>();
    if available >= wanted {
        let scale = (available / wanted).min(1.24);
        for w in &mut widths {
            *w *= scale;
        }
    } else {
        let mut order = widths.clone();
        order.sort_unstable_by(f32::total_cmp);
        let mut remaining = available;
        for (i, w) in order.into_iter().enumerate() {
            let floor = if docked && w > body.size * 7. {
                body.size * 6. + 2. * pad
            } else {
                min
            };
            let cap = (remaining / (count - i) as f32).max(floor);
            if w > cap {
                for width in &mut widths {
                    *width = width.min(cap);
                }
                break;
            }
            remaining -= w;
        }
    }
    widths
}

fn paint(
    ui: &mut Ui,
    cache: &mut CommonMarkCache,
    rows: &[Vec<&str>],
    align: &[Align],
    widths: &[f32],
    pad: f32,
) {
    let origin = ui.available_rect_before_wrap().min;
    let width = widths.iter().sum::<f32>();
    let bg = ui.visuals().panel_fill.lerp_to_gamma(surface(ui), 0.54);
    let body_height = ui.text_style_height(&TextStyle::Body);
    let mono_height = ui.text_style_height(&TextStyle::Monospace);
    let border = bg.lerp_to_gamma(ink(ui), 0.16);
    let p = ui.painter().clone();
    let base = p.add(Shape::Noop);
    let mut y = origin.y;
    for (r, row) in rows.iter().enumerate() {
        let header = r == 0;
        let top = pos2(origin.x, y);
        let stripe = p.add(Shape::Noop);
        let mut x = origin.x;
        let line_height = if row.iter().any(|value| value.contains('`')) {
            body_height.max(mono_height)
        } else {
            body_height
        };
        let mut height = line_height;
        let py = if header { 8. } else { 9. };
        for (i, (&value, &w)) in row.iter().zip(widths).enumerate() {
            let (mark, body) = status(value);
            let code = inline_code(body);
            let dx = if code.is_some() {
                ((w - 2. * pad) * 0.04).clamp(2., 5.)
            } else {
                0.
            };
            let left = x + pad;
            let start = left + dx + if mark.is_some() { line_height } else { 0. };
            let right = x + w - pad - dx;
            x += w;
            if body.is_empty() {
                if let Some(symbol) = mark {
                    let offset = (right - left - line_height) * align[i].to_factor();
                    symbol.draw(
                        ui,
                        pos2(
                            left + offset + line_height * 0.5,
                            y + py + line_height * 0.5,
                        ),
                        line_height,
                    );
                }
                continue;
            }
            // Center the first text line without altering the baseline or
            // leading of subsequent wrapped lines at independent font sizes.
            let native = if code.is_some() {
                mono_height
            } else if body.contains('`') {
                line_height
            } else {
                body_height
            };
            let dy = (line_height - native) * 0.5;
            let bounds = Rect::from_min_max(pos2(start, y + py + dy), pos2(right, f32::INFINITY));
            let mut cell = ui.new_child(
                UiBuilder::new()
                    .max_rect(bounds)
                    .layout(Layout::top_down(align[i])),
            );
            cell.set_clip_rect(cell.clip_rect().intersect(bounds.expand(6.)));
            if let Some(code) = code {
                let slot = p.add(Shape::Noop);
                let text = RichText::new(code.replace("\\|", "|"))
                    .monospace()
                    .color(ink(ui).lerp_to_gamma(accent(ui), 0.35));
                let rect = cell
                    .add(Label::new(text).wrap().selectable(true))
                    .rect
                    .expand2(vec2(dx, 2.));
                p.set(
                    slot,
                    pixel::panel_shape(&p, rect, bg.lerp_to_gamma(accent(ui), 0.11), Stroke::NONE),
                );
            } else if body.contains(['[', '*', '_', '`', '~', '<', '\\', '&']) {
                CommonMarkViewer::new().show(&mut cell, cache, body);
            } else {
                let text = RichText::new(body);
                let text = if header { text.strong() } else { text };
                cell.add(Label::new(text).wrap().selectable(true));
            }
            if let Some(symbol) = mark {
                symbol.draw(
                    ui,
                    pos2(
                        cell.min_rect().left() - dx - line_height * 0.63,
                        y + py + line_height * 0.5,
                    ),
                    line_height,
                );
            }
            height = height.max(cell.min_rect().height() + 2. * dy);
        }
        y += height + 2. * py;
        let band = Rect::from_min_max(top, pos2(origin.x + width, y));
        let fill = if header {
            bg.lerp_to_gamma(accent(ui), 0.09)
        } else if ui.rect_contains_pointer(band) {
            bg.lerp_to_gamma(accent(ui), 0.06)
        } else if r.is_multiple_of(2) {
            bg.lerp_to_gamma(ink(ui), 0.025)
        } else {
            bg
        };
        // Clip the top and bottom corners to the same pixel grid as controls.
        let shape = if fill == bg {
            Shape::Noop
        } else if header || r + 1 == rows.len() {
            pixel::panel_shape(&p, band, fill, Stroke::NONE)
        } else {
            Shape::rect_filled(band, 0, fill)
        };
        p.set(stripe, shape);
        if r > 0 {
            let inset = if r == 1 { 0. } else { pad };
            let color = if r == 1 {
                border
            } else {
                bg.lerp_to_gamma(ink(ui), 0.08)
            };
            p.hline(
                band.left() + inset..=band.right() - inset,
                band.top(),
                Stroke::new(1_f32, color),
            );
        }
    }
    let rect = Rect::from_min_max(origin, pos2(origin.x + width, y));
    p.set(base, pixel::panel_shape(&p, rect, bg, Stroke::NONE));
    pixel::panel(&p, rect, Color32::TRANSPARENT, Stroke::new(1_f32, border));
    ui.advance_cursor_after_rect(rect);
}

fn inline_code(text: &str) -> Option<&str> {
    text.strip_prefix('`')?
        .strip_suffix('`')
        .filter(|s| !s.contains('`') && !s.is_empty())
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Mark {
    Ok,
    Error,
    Warning,
}

fn status(text: &str) -> (Option<Mark>, &str) {
    let mut chars = text.chars();
    let mark = match chars.next() {
        Some('✓' | '✔' | '✅') => Mark::Ok,
        Some('✗' | '✘' | '❌' | '✖') => Mark::Error,
        Some('⚠') => Mark::Warning,
        _ => return (None, text),
    };
    let rest = chars.as_str().trim_start_matches(['\u{fe0f}', '\u{fe0e}']);
    if rest.is_empty() || rest.starts_with(char::is_whitespace) {
        (Some(mark), rest.trim_start())
    } else {
        (None, text)
    }
}

impl Mark {
    fn draw(self, ui: &Ui, center: Pos2, height: f32) {
        let theme = current(ui.ctx());
        let (color, pixels): (_, &[&str]) = match self {
            Self::Ok => (
                theme.accent.color(),
                &[
                    "      #", "     ##", "#   ## ", "## ##  ", " ###   ", "  #    ",
                ],
            ),
            Self::Error => (
                theme.danger.color(),
                &[
                    "##   ##", " ## ## ", "  ###  ", "   #   ", "  ###  ", " ## ## ", "##   ##",
                ],
            ),
            Self::Warning => (
                if ui.visuals().dark_mode {
                    Color32::from_rgb(255, 196, 79)
                } else {
                    Color32::from_rgb(157, 95, 0)
                },
                &["##", "##", "##", "##", "##", "  ", "##"],
            ),
        };
        let scale = ui.pixels_per_point();
        let d = (height * scale / 11.).round().max(1.) / scale;
        let start = center - vec2(pixels[0].len() as f32, pixels.len() as f32) * d * 0.5;
        let start = pos2(
            (start.x * scale).round() / scale,
            (start.y * scale).round() / scale,
        );
        let mut mesh = Mesh::default();
        for (row, bits) in pixels.iter().enumerate() {
            for (col, _) in bits.match_indices('#') {
                mesh.add_colored_rect(
                    Rect::from_min_size(start + vec2(col as f32, row as f32) * d, Vec2::splat(d)),
                    color,
                );
            }
        }
        ui.painter().add(mesh);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gfm_ranges_preserve_escaped_pipes_and_skip_non_tables() {
        let text = "Before\n\n```\na|b\n---|---\n```\n\nOne | Two | Three\n:--|:--:|--:\n\\| | `a\\|b` | 3\nshort | row\n\nAfter";
        let tables = CommonMarkCache::table_blocks(text);
        assert_eq!(tables.len(), 1);
        let t = &tables[0];
        assert_eq!(t.alignment, [Align::Min, Align::Center, Align::Max]);
        assert_eq!(t.rows[1], ["\\|", "`a\\|b`", "3"]);
        assert_eq!(t.rows[2], ["short", "row", ""]);
        assert!(text[t.span.end..].trim_start().starts_with("After"));
        for source in [
            "> A | B\n> -- | --\n> C | D",
            "A | B\n-- | --\n[a] | b\n\n[a]: https://example.org",
            "a | b - ordinary text",
        ] {
            assert!(CommonMarkCache::table_blocks(source).is_empty());
        }
    }

    #[test]
    fn status_symbols_only_replace_a_standalone_leading_token() {
        assert_eq!(status("✓ completed"), (Some(Mark::Ok), "completed"));
        assert_eq!(status("⚠️ check"), (Some(Mark::Warning), "check"));
        assert_eq!(status("❌"), (Some(Mark::Error), ""));
        for text in ["✓literal", "`✓ test`", "pass ✓", "✔+1"] {
            assert_eq!(status(text), (None, text));
        }
    }

    fn frame(ctx: &Context, width: f32, text: &str, events: Vec<Event>) -> FullOutput {
        ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 1120.))),
                events,
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                    ui.spacing_mut().interact_size.y = ui.text_style_height(&TextStyle::Body);
                    show(ui, &mut CommonMarkCache::default(), text);
                    assert!(ui.min_rect().width() <= width + 1., "{:?}", ui.min_rect());
                });
            },
        )
    }

    fn bounds(out: &FullOutput, label: &str) -> Rect {
        out.shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text() == label => Some(t.visual_bounding_rect()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing {label}"))
    }

    #[test]
    fn rows_follow_wrapped_cells_and_links_remain_clickable() {
        let long = "abcdefgh0123456789".repeat(6);
        let text = format!(
            "Before\n\nKey | Details | State\n---|---|---:\n`name` | {long} | ✓ done\n[docs](https://example.org) | example | ⚠ review\n\nAfter"
        );
        for width in [310., 730.] {
            for visuals in [Visuals::dark(), Visuals::light()] {
                let ctx = Context::default();
                ctx.set_visuals(visuals);
                let out = frame(&ctx, width, &text, vec![]);
                let header = bounds(&out, "Key");
                let code = bounds(&out, "name");
                let body = bounds(&out, &long);
                let link = bounds(&out, "docs");
                assert!(bounds(&out, "Before").bottom() < header.top());
                assert!(header.bottom() + 8. < code.top());
                assert!(code.right() + 8. < body.left());
                assert!(body.right() + 8. < bounds(&out, "done").left());
                assert!(body.bottom() + 8. < link.top());
                assert!(link.bottom() < bounds(&out, "After").top());
                let pos = link.center();
                let mut clicked = false;
                for pressed in [true, false] {
                    let out = frame(
                        &ctx,
                        width,
                        &text,
                        vec![
                            Event::PointerMoved(pos),
                            Event::PointerButton {
                                pos,
                                button: PointerButton::Primary,
                                pressed,
                                modifiers: Modifiers::NONE,
                            },
                        ],
                    );
                    clicked |= out.platform_output.commands.iter().any(
                        |c| matches!(c, OutputCommand::OpenUrl(u) if u.url=="https://example.org"),
                    );
                }
                assert!(clicked);
            }
        }
    }

    #[test]
    fn code_links_and_text_keep_their_first_line_aligned() {
        let text =
            "Package | Link | State\n---|---|---\n`box` | [doc](https://example.org) | old\n";
        for size in [12., 24.] {
            let ctx = Context::default();
            ctx.style_mut(|s| {
                s.text_styles
                    .insert(TextStyle::Monospace, FontId::monospace(size));
            });
            let out = frame(&ctx, 640., text, vec![]);
            let center = |s| bounds(&out, s).center().y;
            assert!((center("box") - center("doc")).abs() <= 2.0);
            assert!((center("old") - center("doc")).abs() <= 1.0);
        }
    }

    #[test]
    fn wide_tables_scroll_inside_their_own_bounds() {
        let ctx = Context::default();
        let text = "A | B | C | D | E\n--|--|--|--|--\n1|2|3|4|5\n\nTail";
        for _ in 0..2 {
            let out = frame(&ctx, 176., text, vec![]);
            assert!(bounds(&out, "Tail").top() > bounds(&out, "1").bottom());
        }
    }
}
