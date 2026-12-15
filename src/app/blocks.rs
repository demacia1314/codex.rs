//! Shared presentation of Markdown and literal, read-only tool data.
use super::*;
use crate::chat::{Activity, Entry};
use codex_link::snippet::{self, Kind};
use egui_commonmark::CommonMarkViewer;

mod table;

pub(super) fn markdown(ui: &mut Ui, cache: &mut CommonMarkCache, text: &str) {
    cache.render_link = Some(files::links::markdown);
    cache.render_code = Some(|ui, language, job| {
        if matches!(language, Some("diff" | "patch")) {
            literal(ui, &job.text, Kind::Diff);
        } else {
            snippet::highlighted(ui, job, language, crate::i18n::english());
        }
    });
    // Wrapped list items use horizontal_wrapped, whose initial row otherwise
    // comes from the button hit height. Keep bullets, links and body text on
    // the same type line, including when the user changes their font size.
    let old = ui.spacing().interact_size.y;
    let line = ui.text_style_height(&TextStyle::Body);
    ui.spacing_mut().interact_size.y = line;
    let linked = codex_link::hyperlink::decorated(ui, text);
    table::show(ui, cache, linked.as_deref().unwrap_or(text));
    ui.spacing_mut().interact_size.y = old;
}

pub(super) fn literal(ui: &mut Ui, text: &str, kind: Kind<'_>) {
    if !text.is_empty() {
        snippet::show(ui, text, kind, crate::i18n::english(), false);
    }
}

pub(super) fn limited(ui: &mut Ui, text: &str, kind: Kind<'_>, max_height: f32) {
    if !text.is_empty() {
        snippet::limited(ui, text, kind, crate::i18n::english(), false, max_height);
    }
}

// Both transcript rows and subagent previews use the original command as the
// clipboard source. A shortened caption or the exit status is never part of it.
pub(super) fn tool_label(ui: &mut Ui, entry: &Entry) {
    if matches!(
        entry.activity,
        Some(Activity::Command | Activity::Skill | Activity::Instructions)
    ) {
        literal(ui, &entry.label, Kind::Command);
    } else if !entry.label.is_empty() {
        ui.add(
            Label::new(RichText::new(&entry.label).monospace().color(muted(ui)))
                .wrap()
                .selectable(true),
        );
    }
}

pub(super) fn tool_output(ui: &mut Ui, entry: &Entry) {
    let kind = if entry.file_change {
        Kind::Diff
    } else {
        Kind::Output
    };
    if !entry.body.is_empty() {
        limited(ui, &entry.body, kind, 280.);
    }
    if let Some(code) = entry.command.and_then(|result| result.exit) {
        let color = if entry.failed {
            ui.visuals().error_fg_color
        } else {
            muted(ui)
        };
        ui.label(
            RichText::new(format!("{} {code}", tr("退出码", "Exit code")))
                .small()
                .color(color),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(ctx: &Context, text: &str, width: f32, events: Vec<Event>) -> FullOutput {
        ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 900.))),
                events,
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                    markdown(ui, &mut CommonMarkCache::default(), text);
                });
            },
        )
    }
    fn bounds(out: &FullOutput, needle: &str) -> Vec<Rect> {
        out.shapes
            .iter()
            .filter_map(|item| match &item.shape {
                Shape::Text(t) if t.galley.text().contains(needle) => {
                    Some(t.visual_bounding_rect())
                }
                _ => None,
            })
            .collect()
    }
    #[test]
    fn mixed_inline_links_share_the_body_baseline() {
        for prefix in ["", "- ", "1. "] {
            for pixels in [1.0, 1.25, 1.5] {
                let ctx = Context::default();
                ctx.set_pixels_per_point(pixels);
                ctx.style_mut(|style| style.spacing.interact_size.y = 34.);
                let text = format!(
                    "{prefix}[Reference](https://example.org) matches the text **beside** it."
                );
                let out = frame(&ctx, &text, 620., vec![]);
                let links = bounds(&out, "Reference");
                let body = bounds(&out, "matches");
                assert_eq!((links.len(), body.len()), (1, 1));
                let delta = (links[0].center().y - body[0].center().y).abs();
                assert!(delta <= 1.01, "{prefix} at {pixels} scale, offset {delta}");
            }
        }
    }
    fn click(ctx: &Context, text: &str, width: f32, pos: Pos2) -> Vec<String> {
        [true, false]
            .into_iter()
            .flat_map(|pressed| {
                frame(
                    ctx,
                    text,
                    width,
                    vec![
                        Event::PointerMoved(pos),
                        Event::PointerButton {
                            pos,
                            pressed,
                            button: PointerButton::Primary,
                            modifiers: Modifiers::NONE,
                        },
                    ],
                )
                .platform_output
                .commands
            })
            .filter_map(|c| {
                if let OutputCommand::CopyText(text) = c {
                    Some(text)
                } else {
                    None
                }
            })
            .collect()
    }

    #[test]
    fn nested_and_streaming_code_does_not_share_a_row_with_its_list_label() {
        let code = "abcdefghXYZ".repeat(36);
        let source = format!(
            "1. Run this command\n\n    ~~~sh\n    echo {code}\n    ~~~\n\n2. Verify the result\n\n~~~rust\nfn demo() {{"
        );
        for width in [210., 360., 920.] {
            let out = frame(&Context::default(), &source, width, vec![]);
            let label = bounds(&out, "Run this")[0];
            let body = bounds(&out, "echo")[0];
            let next = bounds(&out, "Verify")[0];
            assert!(
                body.top() > label.bottom() && body.bottom() < next.top(),
                "{label:?}, {body:?}, {next:?}"
            );
            assert!(body.right() <= width + 1., "{body:?}");
            assert!(bounds(&out, "demo")[0].top() > next.bottom());
        }
    }

    #[test]
    fn isolated_copy_target_in_short_unnamed_shell_and_indented_code() {
        let command = "-np 4 -c 393216 --kv-unified";
        let source = format!("~~~\n{command}\n~~~\n\n~~~sh\n{command}\n~~~\n\n    echo indented\n");
        for theme in [Visuals::dark(), Visuals::light()] {
            let ctx = Context::default();
            ctx.set_visuals(theme);
            let w = 540.;
            let out = frame(&ctx, &source, w, vec![]);
            let rows = bounds(&out, command);
            assert_eq!(rows.len(), 2);
            assert!(rows[0].bottom() < rows[1].top());
            assert!(click(&ctx, &source, w, rows[0].center()).is_empty());
            for row in rows {
                let pos = pos2(w - 20., row.center().y);
                assert!(row.right() < pos.x - 16.);
                assert_eq!(click(&ctx, &source, w, pos), [command]);
            }
            let row = bounds(&out, "indented")[0];
            assert_eq!(
                click(&ctx, &source, w, pos2(w - 20., row.center().y)),
                ["echo indented"]
            );
        }
    }
}
