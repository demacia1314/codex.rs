//! Non-blocking questions arrive as agent messages, separately from the
//! request/response approval protocol. Live quick replies stay outside the draft.
use super::*;
use std::{collections::VecDeque, hash::Hash};

fn valid(questions: &[V]) -> bool {
    if questions.is_empty() || questions.len() > 16 {
        return false;
    }
    let mut options = 0;
    let mut bytes = 0usize;
    for q in questions {
        let title = txt(&q["title"]);
        let opts = &q["options"];
        if title.trim().is_empty() || !opts.is_null() && !opts.is_array() || array(opts).len() > 32
        {
            return false;
        }
        bytes += title.len();
        for option in array(opts) {
            if txt(option).trim().is_empty() {
                return false;
            }
            bytes += txt(option).len();
            options += 1;
        }
    }
    options > 0 && options <= 64 && bytes <= 32_000
}

/// Forward only fields intended for display, never arbitrary item metadata.
pub fn from_core(item: &V) -> Option<Box<V>> {
    if item["type"] != "agentMessage" || item["delivery"] != "async" {
        return None;
    }
    let questions = array(&item["questions"]);
    if !valid(questions) {
        return None;
    }
    Some(Box::new(V::Array(
        questions
            .iter()
            .map(|q| {
                let mut clean = json!({"title":q["title"],"options":array(&q["options"])});
                if let Some(many) = q["multiple"]
                    .as_bool()
                    .or_else(|| q["multiSelect"].as_bool())
                {
                    clean["multiple"] = many.into();
                }
                clean
            })
            .collect(),
    )))
}

// Replace only Core's exact plain-text fallback. If content is missing or a
// provider adds other instructions we must not hide or reinterpret that text.
fn fallback(mut text: &str, questions: &[V]) -> bool {
    for (i, q) in questions.iter().enumerate() {
        if i > 0 {
            let Some(rest) = text.strip_prefix("\n\n") else {
                return false;
            };
            text = rest;
        }
        let Some(rest) = text.strip_prefix(txt(&q["title"])) else {
            return false;
        };
        text = rest;
        for option in array(&q["options"]) {
            let Some(rest) = text
                .strip_prefix("\n- ")
                .and_then(|s| s.strip_prefix(txt(option)))
            else {
                return false;
            };
            text = rest;
        }
    }
    text.is_empty()
}

/// A plain Markdown list, a clipped result and a historical approval must
/// never become a one-tap send. Require the exact public Core fallback.
pub fn actionable(text: &str, questions: &V) -> bool {
    let list = array(questions);
    valid(list) && fallback(text, list) && list.iter().all(|q| !array(&q["options"]).is_empty())
}

// A receipt can arrive while the last transcript containing the question
// is still on the wire. Keep its full text readable, but never re-arm its
// buttons. A later user row also makes older choices historical.
pub(super) fn retire(view: &mut V, answered: Option<&(String, String)>) {
    let Some(rows) = view.get_mut("rows").and_then(V::as_array_mut) else {
        return;
    };
    let mut replied = false;
    for row in rows.iter_mut().rev() {
        replied |= row["user"] == true;
        if row.get("questions").is_some()
            && (replied
                || answered
                    .is_some_and(|(turn, id)| row["turnId"] == *turn && row["questionId"] == *id))
            && let Some(obj) = row.as_object_mut()
        {
            obj.remove("questions");
            obj.remove("answerable");
        }
    }
}

pub(super) fn pending(view: &V) -> Option<(usize, &V)> {
    let turn = txt(&view["turn"]);
    if turn.is_empty() || view["busy"] != true || view["approval"].is_string() {
        return None;
    }
    let (index, row) = array(&view["rows"])
        .iter()
        .enumerate()
        .rev()
        .find(|(_, r)| r["user"] == true || r["answerable"] == true)?;
    (row["user"] != true
        && row["turnId"] == turn
        && !txt(&row["questionId"]).is_empty()
        && actionable(txt(&row["text"]), &row["questions"]))
    .then_some((index, row))
}

pub fn assemble(questions: &V, picks: &[usize]) -> Option<String> {
    let groups = array(questions);
    if !valid(groups) || picks.is_empty() || picks.len() > 32 {
        return None;
    }
    if let [group] = groups {
        if picks.len() > 1 && (panel::single_only(group) || picks.windows(2).any(|p| p[0] >= p[1]))
        {
            return None;
        }
        let options = array(&group["options"]);
        let mut text = String::new();
        for &index in picks {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(options.get(index)?.as_str()?);
        }
        return (text.len() <= 16000).then_some(text);
    }
    if groups.len() != picks.len() {
        return None;
    }
    let mut reply = String::new();
    for (i, (q, &choice)) in groups.iter().zip(picks).enumerate() {
        let text = array(&q["options"]).get(choice)?.as_str()?;
        if i > 0 {
            reply.push('\n');
        }
        if groups.len() > 1 {
            reply.push_str(&format!("{}. ", i + 1));
        }
        reply.push_str(text);
    }
    (reply.len() <= 16000).then_some(reply)
}

mod panel;
pub use panel::Choices;

#[derive(Clone)]
struct Selection {
    source: Id,
    result: Id,
    original: usize,
    answers: Vec<Option<usize>>,
}

impl Selection {
    fn current(&self, source: Id, draft: &str) -> bool {
        self.source == source
            && draft.is_char_boundary(self.original)
            && self.result == Id::new(draft)
    }

    fn choose(&mut self, draft: &str, questions: &[V], group: usize, option: usize) -> String {
        self.answers[group] = (self.answers[group] != Some(option)).then_some(option);
        let mut next = draft[..self.original].to_owned();
        for (index, choice) in self.answers.iter().enumerate() {
            let Some(choice) = choice else { continue };
            if !next.is_empty() && !next.ends_with('\n') {
                next.push('\n');
            }
            if questions.len() > 1 {
                next.push_str(&format!("{}. ", index + 1));
            }
            next.push_str(txt(&questions[index]["options"][*choice]));
        }
        self.result = Id::new(&next);
        next
    }
}

/// Only the last generated draft can be replaced. Manual edits are never
/// removed, and neither drafts nor answers are cached as plain text here.
#[derive(Default)]
pub struct ReplyDraft<'a> {
    input: Option<(Id, &'a str)>,
    pub picked: Option<String>,
}

impl<'a> ReplyDraft<'a> {
    pub fn new(scope: impl Hash, text: &'a str) -> Self {
        Self {
            input: Some((Id::new(scope), text)),
            picked: None,
        }
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        message: impl Hash,
        text: &str,
        questions: &V,
        en: bool,
        touch: bool,
    ) -> bool {
        let (scope, draft) = self.input.unwrap_or((ui.id(), ""));
        let list = array(questions);
        if !valid(list) || !fallback(text, list) {
            return false;
        }
        let source = scope.with((message, questions));
        let key = Id::new("codex-question-selection");
        let mut state = ui
            .data_mut(|d| {
                d.get_temp_mut_or_default::<VecDeque<(Id, Selection)>>(key)
                    .iter()
                    .find(|(id, s)| *id == scope && s.current(source, draft))
                    .map(|(_, s)| s.clone())
            })
            .unwrap_or_else(|| Selection {
                source,
                result: Id::NULL,
                original: draft.len(),
                answers: vec![None; list.len()],
            });
        ui.push_id(source, |ui| {
            if self.input.is_none() {
                ui.disable();
            }
            ui.set_max_width(ui.available_width().min(580.));
            ui.spacing_mut().item_spacing.y = 5.;
            for (i, q) in list.iter().enumerate() {
                if i != 0 {
                    ui.add_space(9.);
                }
                ui.add(
                    Label::new(RichText::new(txt(&q["title"])).size(16.).strong())
                        .wrap()
                        .selectable(!touch),
                );
                for (j, choice) in array(&q["options"]).iter().enumerate() {
                    if option_button(
                        ui,
                        source.with((i, j)),
                        txt(choice),
                        state.answers[i] == Some(j),
                        touch,
                        None,
                    ) {
                        self.picked = Some(state.choose(draft, list, i, j));
                        ui.data_mut(|d| {
                            let recent =
                                d.get_temp_mut_or_default::<VecDeque<(Id, Selection)>>(key);
                            recent.retain(|(id, _)| *id != scope);
                            recent.push_front((scope, state.clone()));
                            recent.truncate(24);
                        });
                        ui.ctx().request_repaint();
                    }
                }
            }
            if self.input.is_none() {
                ui.weak(tr(en, "当前不可回复", "Reply unavailable"));
            }
        });
        true
    }
}

pub fn option_button(
    ui: &mut Ui,
    id: Id,
    text: &str,
    selected: bool,
    touch: bool,
    number: Option<usize>,
) -> bool {
    let dark = ui.visuals().dark_mode;
    let mint = if dark {
        Color32::from_rgb(99, 232, 178)
    } else {
        Color32::from_rgb(0, 111, 75)
    };
    let face = if dark {
        Color32::from_rgb(27, 28, 35)
    } else {
        Color32::from_rgb(245, 246, 251)
    };
    let ink = if selected {
        mint
    } else {
        ui.visuals().text_color()
    };
    let width = ui.available_width();
    let label = ui.painter().layout(
        text.to_owned(),
        FontId::proportional(15.),
        ink,
        (width - 48.).max(1.),
    );
    let height = (label.size().y + 12.).max(if touch { 44. } else { 34. });
    let (_, rect) = ui.allocate_space(vec2(width, height));
    let response = ui
        .interact(rect, id, Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    response.widget_info(|| {
        if number.is_some() {
            WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), text)
        } else {
            WidgetInfo::selected(WidgetType::RadioButton, ui.is_enabled(), selected, text)
        }
    });
    if ui.is_rect_visible(rect) {
        let hover = response.hovered() || response.has_focus();
        let active = ui.ctx().animate_bool(id.with("select"), selected);
        let hot = ui
            .ctx()
            .animate_bool_with_time(id.with("over"), hover, 0.12);
        let accent = if dark {
            Color32::from_rgb(197, 172, 255)
        } else {
            Color32::from_rgb(98, 65, 163)
        };
        let accent = accent.lerp_to_gamma(mint, active.max(hot));
        let fill = if response.is_pointer_button_down_on() {
            0.20
        } else {
            0.067 * hot + active * 0.07
        };
        let border = 0.19 + 0.52 * hot.max(active);
        let p = ui.painter();
        panel(
            p,
            rect,
            face.lerp_to_gamma(accent, fill),
            Stroke::new(1_f32, face.lerp_to_gamma(accent, border)),
        );
        if let Some(index) = number {
            let c = rect.left_center() + vec2(18., 0.);
            let badge = Rect::from_center_size(c, Vec2::splat(20.));
            p.rect_filled(badge, 4, face.lerp_to_gamma(accent, 0.15 + 0.08 * hot));
            p.text(
                c,
                Align2::CENTER_CENTER,
                (index + 1).to_string(),
                FontId::monospace(12.),
                accent,
            );
        } else {
            let c = rect.left_center() + vec2(18., 0.);
            p.circle_stroke(
                c,
                6.,
                Stroke::new(
                    1.4_f32,
                    if selected || hover {
                        mint
                    } else {
                        ui.visuals().weak_text_color()
                    },
                ),
            );
            if active > 0. {
                p.circle_filled(c, 3.5 * active, mint);
            }
        }
        let y = rect.center().y - label.size().y / 2.;
        p.galley(pos2(rect.left() + 36., y), label, ink);
    }
    response.clicked()
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Event;

    fn fixture() -> V {
        json!({"type":"agentMessage","delivery":"async","questions":[
            {"title":"View?", "options":["Compact","Detailed"],"unrelated":"not public"},
            {"title":"Theme?", "options":["Light","Dark"]}],
            "text":"View?\n- Compact\n- Detailed\n\nTheme?\n- Light\n- Dark"})
    }

    #[test]
    fn choices_put_the_second_column_after_the_first_and_keep_touch_targets() {
        let questions = json!([{"title":"Sizes?","multiple":true, "options":["Small","Automatic","Large","Other"]}]);
        for (width, touch) in [(720., false), (395., true), (236., true)] {
            let ctx = Context::default();
            let raw = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 680.))),
                ..Default::default()
            };
            let frame = ctx.run(raw, |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    assert_eq!(
                        Choices::new(touch, true, 520., true).show(ui, 7, &questions),
                        None
                    );
                    assert!(ui.min_rect().right() <= width);
                });
            });
            let mut found = std::collections::HashMap::new();
            for shape in frame.shapes {
                if let Shape::Text(t) = shape.shape {
                    found.insert(t.galley.text().to_owned(), t.pos);
                }
            }
            assert!(found.contains_key("Send") && found.contains_key("Clear"));
            if touch {
                for pair in ["Small", "Automatic", "Large", "Other"].windows(2) {
                    assert!(found[pair[1]].y - found[pair[0]].y >= 44.);
                }
            } else {
                assert_eq!(found["Small"].y, found["Large"].y);
                assert_eq!(found["Small"].x, found["Automatic"].x);
                assert!(found["Other"].x > found["Automatic"].x);
            }
        }
    }

    #[test]
    fn require_structured_choices_and_preserve_non_question_content() {
        let item = fixture();
        let parsed = from_core(&item).unwrap();
        assert!(!parsed.to_string().contains("unrelated"));
        assert!(fallback(txt(&item["text"]), array(&parsed)));
        assert!(!fallback("Pick a view", array(&parsed)));
        assert!(!fallback(
            &format!("{}\nExtra text", txt(&item["text"])),
            array(&parsed)
        ));
        for (key, value) in [
            ("type", json!("plan")),
            ("delivery", V::Null),
            ("questions", json!([])),
            ("questions", json!([{"title":"test","options":["x",null]}])),
            (
                "questions",
                json!([{"title":"View?", "options":[{"label":"OK"}]}]),
            ),
            (
                "questions",
                json!([{"title":"test","options":["x".repeat(32_000)]}]),
            ),
        ] {
            let mut v = fixture();
            v[key] = value;
            assert!(from_core(&v).is_none());
        }
    }

    struct Screen {
        ctx: Context,
        draft: String,
        thread: usize,
        touch: bool,
        width: f32,
    }
    impl Screen {
        fn frame(&mut self, events: Vec<Event>, find: &str) -> Pos2 {
            let input = RawInput {
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(self.width, 720.))),
                ..Default::default()
            };
            let q = fixture();
            let mut result = None;
            let out = self.ctx.run(input, |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    let mut answer = ReplyDraft::new(self.thread, &self.draft);
                    assert!(answer.show(
                        ui,
                        "row",
                        txt(&q["text"]),
                        &q["questions"],
                        true,
                        self.touch
                    ));
                    if answer.picked.is_some() {
                        result = answer.picked;
                    }
                    assert!(ui.min_rect().right() <= self.width);
                });
            });
            if let Some(s) = result {
                self.draft = s;
            }
            out.shapes
                .iter()
                .find_map(|s| match &s.shape {
                    Shape::Text(t) if t.galley.text() == find => {
                        Some(t.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .unwrap()
        }
        fn click(&mut self, name: &str) {
            let pt = self.frame(vec![], name);
            for pressed in [true, false] {
                self.frame(
                    vec![
                        Event::PointerMoved(pt),
                        Event::PointerButton {
                            pos: pt,
                            button: PointerButton::Primary,
                            pressed,
                            modifiers: Modifiers::NONE,
                        },
                    ],
                    name,
                );
            }
        }
    }

    #[test]
    fn tap_replaces_only_this_question_and_preserves_draft_edits_and_other_chats() {
        for (width, touch) in [(270., true), (320., true), (800., false)] {
            let mut s = Screen {
                ctx: Context::default(),
                draft: "My note".into(),
                thread: 1,
                width,
                touch,
            };
            s.frame(vec![], "Light");
            assert_eq!(s.draft, "My note");
            s.click("Dark");
            assert_eq!(s.draft, "My note\n2. Dark");
            s.click("Compact");
            s.click("Detailed");
            assert_eq!(s.draft, "My note\n1. Detailed\n2. Dark");
            s.click("Dark");
            assert_eq!(s.draft, "My note\n1. Detailed");
            s.click("Detailed");
            assert_eq!(s.draft, "My note");
            s.click("Compact");
            s.draft.push_str(" with changes");
            s.click("Light");
            assert_eq!(s.draft, "My note\n1. Compact with changes\n2. Light");
            s.thread = 2;
            s.click("Dark");
            assert_eq!(
                s.draft,
                "My note\n1. Compact with changes\n2. Light\n2. Dark"
            );
            s.thread = 1;
            s.draft = "My note\n1. Compact with changes\n2. Light".into();
            s.click("Dark");
            assert_eq!(s.draft, "My note\n1. Compact with changes\n2. Dark");
        }
    }
}

#[test]
fn one_tap_only_accepts_exact_complete_option_groups() {
    let items = json!([{"title":"Size?","options":["S","L"]},{"title":"Color?","options":["Black","白色"]}]);
    assert!(actionable(
        "Size?\n- S\n- L\n\nColor?\n- Black\n- 白色",
        &items
    ));
    assert!(!actionable("Size?\n- S", &items));
    assert_eq!(assemble(&items, &[0, 1]).unwrap(), "1. S\n2. 白色");
    assert!(assemble(&items, &[1]).is_none());
    assert!(assemble(&items, &[1, 3]).is_none());
    assert!(assemble(&items, &[1, 1, 0]).is_none());
    assert!(assemble(&json!([]), &[]).is_none());
    let many = json!([{"title":"Choose any","options":["A","B","C"]}]);
    assert_eq!(assemble(&many, &[0, 2]).as_deref(), Some("A\nC"));
    for invalid in [&[][..], &[1, 1], &[1, 0], &[0, 3]] {
        assert!(assemble(&many, invalid).is_none());
    }
    assert!(
        assemble(
            &json!([{"title":"One","multiple":false,"options":["A","B"]}]),
            &[0, 1]
        )
        .is_none()
    );
    assert!(!actionable(
        "Text?\n\nWhich?\n- Here",
        &json!([{"title":"Text?"},{"title":"Which?","options":["Here"]}])
    ));
}
