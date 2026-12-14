//! Link receives bounded, untrusted snapshots. Interpret only code spans and
//! blocks from the assistant. All other text stays inert, including image URLs.
use super::*;
use crate::snippet::{self, Kind};
use pulldown_cmark::{CodeBlockKind, CowStr, Event as Md, Parser, Tag, TagEnd};

#[derive(Debug, PartialEq)]
enum Part<'a> {
    Text(&'a str),
    Inline(CowStr<'a>),
    Block(Option<CowStr<'a>>, String),
}

fn split(source: &str) -> Vec<Part<'_>> {
    if !source.contains(['`', '~', '\t']) && !source.contains("    ") {
        return vec![Part::Text(source)];
    }
    let mut parts = Vec::new();
    let mut events = Parser::new(source).into_offset_iter();
    let mut last = 0;
    while let Some((event, span)) = events.next() {
        let part = match event {
            Md::Code(text) => Part::Inline(text),
            Md::Start(Tag::CodeBlock(kind)) => {
                let language = match kind {
                    CodeBlockKind::Fenced(info) => Some(info),
                    CodeBlockKind::Indented => None,
                };
                let mut code = String::new();
                for (line, offset) in events.by_ref() {
                    match line {
                        Md::End(TagEnd::CodeBlock) => break,
                        Md::Text(s) => {
                            // CRLF is normalized; LF may share the following
                            // text event. Restore CR without restoring indents.
                            if s.starts_with('\n') && source[..offset.start].ends_with('\r') {
                                code.push('\r');
                            }
                            code.push_str(&s);
                        }
                        _ => {}
                    }
                }
                Part::Block(language, code)
            }
            _ => continue,
        };
        let mut prefix = &source[last..span.start];
        if matches!(part, Part::Block(..)) {
            // Don't leave a standalone quote marker above a nested fence.
            let line = prefix.rfind('\n').map_or(0, |i| i + 1);
            if prefix[line..].trim_matches([' ', '\t', '>']).is_empty() {
                prefix = &prefix[..line];
            }
        }
        if !prefix.is_empty() {
            parts.push(Part::Text(prefix));
        }
        parts.push(part);
        last = span.end;
    }
    if last < source.len() {
        parts.push(Part::Text(&source[last..]));
    }
    parts
}

pub(super) fn partial(ui: &mut Ui, en: bool) {
    let warning = tr(
        en,
        "仅同步了消息末尾，完整内容请在原设备查看。",
        "Only the end was shared. View the full message on the host.",
    );
    ui.add(
        Label::new(
            RichText::new(warning)
                .size(13.)
                .color(ui.visuals().warn_fg_color),
        )
        .wrap()
        .selectable(false),
    );
    ui.add_space(5.);
}

// A truncated prefix may have contained an opening fence. Never interpret a
// closing fence in the remaining tail as a new block or offer a full-copy key.
pub(super) fn reply(ui: &mut Ui, row: &V, en: bool, touch: bool) {
    let text = txt(&row["text"]);
    let color = ui.visuals().text_color();
    if row["truncated"] == true {
        partial(ui, en);
        ui.add(
            Label::new(RichText::new(text).monospace().size(14.))
                .wrap()
                .selectable(!touch),
        );
        return;
    }
    match txt(&row["kind"]) {
        "diff" => return snippet::show(ui, text, Kind::Diff, en, touch),
        "output" => return snippet::show(ui, text, Kind::Output, en, touch),
        _ => {}
    }
    let parts = split(text);
    let mut prose = text::LayoutJob::default();
    let flush = |ui: &mut Ui, job: &mut text::LayoutJob| {
        if !job.text.trim().is_empty() {
            ui.add(Label::new(std::mem::take(job)).wrap().selectable(!touch));
        } else {
            *job = Default::default();
        }
    };
    for (i, part) in parts.iter().enumerate() {
        match part {
            Part::Text(text) => {
                let mut t = *text;
                if i > 0 && matches!(parts[i - 1], Part::Block(..)) {
                    t = t.trim_start_matches(['\r', '\n']);
                }
                if matches!(parts.get(i + 1), Some(Part::Block(..))) {
                    t = t.trim_end_matches(['\r', '\n']);
                }
                prose.append(t, 0., TextFormat::simple(FontId::proportional(16.), color));
            }
            Part::Inline(value) => {
                let mut fmt = TextFormat::simple(FontId::monospace(15.), tint(ui));
                fmt.background = tint(ui).gamma_multiply(0.09);
                prose.append(value, 0., fmt);
            }
            Part::Block(info, code) => {
                flush(ui, &mut prose);
                if i != 0 {
                    ui.add_space(6.);
                }
                let language = info.as_deref().and_then(|s| s.split_whitespace().next());
                ui.push_id(("block", i), |ui| {
                    snippet::show(ui, code, Kind::Code(language), en, touch)
                });
                if i + 1 < parts.len() {
                    ui.add_space(6.);
                }
            }
        }
    }
    flush(ui, &mut prose);
}

pub(super) fn approval(ui: &mut Ui, en: bool, touch: bool, request: &str) {
    // A shell command can contain backticks, links, fences and indentation.
    // Pass it verbatim to the same widget in the history and confirmation.
    snippet::show(ui, request, Kind::Command, en, touch);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_preserves_code_boundaries_and_crlf() {
        let source = "前言 `foo()`\n\n~~~~rust title=demo\r\nfn main() {}\r\n~~~\r\n~~~~\r\n尾部";
        let parts = split(source);
        assert!(matches!(&parts[1],Part::Inline(s) if s.as_ref()=="foo()"));
        assert!(
            matches!(&parts[3],Part::Block(Some(lang),code) if lang.as_ref()=="rust title=demo" && code=="fn main() {}\r\n~~~\r\n"),
            "{parts:?}"
        );
        assert!(matches!(parts.last(), Some(Part::Text(s)) if s.trim()=="尾部"));
    }

    #[test]
    fn split_distinguishes_nested_indents_and_an_open_fence() {
        let parts = split(
            "    alpha\n      beta\n\nbody\n\n> ~~~js\n> one()\n> ~~~\n\n```sh\necho partial",
        );
        assert!(
            !parts
                .iter()
                .any(|part| matches!(part, Part::Text(s) if s.ends_with("> ")))
        );
        let code: Vec<_> = parts
            .iter()
            .filter_map(|part| match part {
                Part::Block(_, body) => Some(body.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(code, ["alpha\n  beta\n", "one()\n", "echo partial"]);
    }

    #[test]
    fn inline_json_and_back_to_back_fences_do_not_consume_indented_text() {
        let parts = split(concat!(
            "Send `{\"key\":1}` now\n",
            "```json\n{\"list\":[]}\n```\n",
            "~~~ps1\r\nGet-Date\r\n~~~\r\n",
            "\n    final line\n",
        ));
        let rendered: Vec<_> = parts
            .iter()
            .filter_map(|p| match p {
                Part::Text(_) => None,
                Part::Inline(s) => Some(("inline", s.as_ref())),
                Part::Block(lang, code) => {
                    Some((lang.as_deref().unwrap_or("indent"), code.as_str()))
                }
            })
            .collect();
        assert_eq!(
            rendered,
            [
                ("inline", "{\"key\":1}"),
                ("json", "{\"list\":[]}\n"),
                ("ps1", "Get-Date\r\n"),
                ("indent", "final line\n"),
            ]
        );
    }

    #[test]
    fn desktop_tool_output_stays_literal_and_copies_once_in_both_themes() {
        for (visuals, kind, title) in [
            (Visuals::dark(), "output", "Output"),
            (Visuals::light(), "diff", "Diff"),
        ] {
            let source = "~~~sh\r\n- before\r\n+ after  \r\n~~~\r\n";
            let row = json!({"text":source,"kind":kind});
            let ctx = Context::default();
            ctx.set_visuals(visuals);
            let draw = |events| {
                ctx.run(
                    RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(348., 420.))),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        CentralPanel::default().show(ctx, |ui| reply(ui, &row, true, false));
                    },
                )
            };
            let out = draw(vec![]);
            let label = |s: &str| {
                out.shapes
                    .iter()
                    .find_map(|item| match &item.shape {
                        Shape::Text(t) if t.galley.text() == s => Some(t.visual_bounding_rect()),
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("missing {s} in {kind}"))
            };
            let copy = label("Copy");
            assert!(label(title).right() < copy.left());
            assert!(copy.bottom() < label(source).top());
            let pos = copy.center();
            let mut commands = Vec::new();
            for pressed in [true, false] {
                let frame = draw(vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        pressed,
                        button: PointerButton::Primary,
                        modifiers: Modifiers::NONE,
                    },
                ]);
                commands.extend(frame.platform_output.commands);
            }
            assert!(matches!(&commands[..], [OutputCommand::CopyText(s)] if s == source));
        }
    }
}
