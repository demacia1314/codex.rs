use super::*;

/// The editable suffix never contains a synthetic placeholder. Rejoin the
/// original bytes before queueing, persisting, syncing or sending the draft.
pub(super) fn chip(ui: &mut Ui, chat: &mut Chat) -> Option<String> {
    let draft = chat.draft.trim_start();
    let start = draft.find("codex://threads/")?;
    let (id, rest) = crate::chat::thread_reference(draft)
        .or_else(|| crate::chat::thread_reference(&draft[start..]))?;
    let leading = crate::chat::thread_reference(draft).is_some();
    let split = chat.draft.len() - rest.trim_start_matches(' ').len();
    let name = chat
        .history
        .iter()
        .chain(std::iter::once(&chat.active))
        .find(|t| t.id == id)
        .map(|t| t.title.as_str())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            draft
                .strip_prefix('[')?
                .split_once("](codex://threads/")
                .map(|(t, _)| t)
        })
        .unwrap_or(tr("关联对话", "Linked chat"));
    let url = format!("codex://threads/{id}");
    let tone = accent(ui);
    let width = ui.available_width().min(312.);
    let (rect, response) = ui.allocate_exact_size(vec2(width, 32.), Sense::hover());
    let remove = rect.with_min_x(rect.right() - 30.);
    let body = rect.with_max_x(if leading { remove.left() } else { rect.right() });
    let link = ui
        .interact(body, response.id.with("link"), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    let fill = ui
        .visuals()
        .panel_fill
        .lerp_to_gamma(tone, if link.hovered() { 0.17 } else { 0.09 });
    crate::widgets::panel(
        ui.painter(),
        rect,
        fill,
        Stroke::new(1_f32, tone.gamma_multiply(0.52)),
    );
    pixel::paint(ui, Art::Chat, rect.left_center() + vec2(17., 0.), 20., 0.);
    let mut job = text::LayoutJob::simple_singleline(
        format!(
            "{}  ·  {}",
            name.chars().take(28).collect::<String>(),
            &id[..8]
        ),
        FontId::proportional(14.),
        ink(ui),
    );
    job.wrap = text::TextWrapping::truncate_at_width((body.width() - 42.).max(1.));
    let g = ui.painter().layout_job(job);
    ui.painter().galley(
        body.left_center() + vec2(34., -g.size().y * 0.5),
        g,
        ink(ui),
    );
    files::links::interact(&link, name, &url);
    link.on_hover_ui(|ui| {
        ui.set_max_width(350.);
        ui.strong(name);
        ui.label(&url);
        ui.weak(tr(
            "打开对话 · 右键更多操作",
            "Open chat · Right-click for options",
        ));
    });
    if !leading {
        return None;
    }
    let close = ui
        .interact(remove, response.id.with("remove"), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    ui.painter().text(
        remove.center(),
        Align2::CENTER_CENTER,
        char::from(Icon::X),
        FontId::new(14., FontFamily::Name("icons".into())),
        if close.hovered() {
            ui.visuals().error_fg_color
        } else {
            tone
        },
    );
    let head = chat.draft.drain(..split).collect();
    (!close
        .on_hover_text(tr("移除对话引用", "Remove reference"))
        .clicked())
    .then_some(head)
}

pub(super) fn show(ui: &mut Ui, value: &str) {
    let body = body(ui, value);
    let r = ui.add(Label::new(body.clone()).selectable(true));
    codex_link::plain_links(ui, &body, r.rect.min, r.id, |hit, label, url| {
        files::links::interact(&hit, label, url)
    });
}

/// Keep a right-anchored bubble but typeset its text left-to-right. A narrow
/// retry accommodates full-width punctuation not covered by egui's CJK rules.
pub(super) fn body(ui: &Ui, value: &str) -> std::sync::Arc<Galley> {
    let mut width = ui.available_width();
    let layout =
        |w| WidgetText::from(value).into_galley(ui, Some(TextWrapMode::Wrap), w, TextStyle::Body);
    let mut g = layout(width);
    for _ in 0..2 {
        if !g.rows.windows(2).any(|pair| {
            !pair[0].ends_with_newline
                && pair[1]
                    .glyphs
                    .first()
                    .is_some_and(|glyph| "，。？！：；、）】》".contains(glyph.chr))
        }) {
            break;
        }
        width -= ui.text_style_height(&TextStyle::Body) * 0.82;
        if width < 84. {
            break;
        }
        g = layout(width);
    }
    g
}

#[test]
fn uri_requires_a_complete_id_and_preserves_prose() {
    use crate::chat::thread_reference;
    let id = "01234567-89ab-4cde-8fed-123456789abc";
    let url = format!("codex://threads/{id}");
    for text in [format!("{url} 接管"), format!("[标题]({url}) 接管")] {
        assert_eq!(thread_reference(&text), Some((id, " 接管")));
    }
    for text in [
        "codex://threads/1".into(),
        format!("{url}x"),
        format!("{url}/etc"),
    ] {
        assert_eq!(thread_reference(&text), None);
    }
}
