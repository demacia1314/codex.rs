//! Non-blocking questions arrive as agent messages, separately from the
//! request/response approval protocol. They only edit the current composer.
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
            .map(|q| json!({"title":q["title"],"options":array(&q["options"])}))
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
            let hint = if self.input.is_none() {
                tr(en, "当前不可回复", "Reply unavailable")
            } else if en {
                "Pick to edit your reply, or type your own"
            } else {
                "点选填入输入框，也可以直接输入"
            };
            ui.add(
                Label::new(RichText::new(hint).size(12.).weak())
                    .wrap()
                    .selectable(false),
            );
        });
        true
    }
}

fn option_button(ui: &mut Ui, id: Id, text: &str, selected: bool, touch: bool) -> bool {
    let dark = ui.visuals().dark_mode;
    let mint = if dark {
        Color32::from_rgb(99, 232, 178)
    } else {
        Color32::from_rgb(0, 111, 75)
    };
    let face = if dark {
        Color32::from_rgb(21, 28, 35)
    } else {
        Color32::from_rgb(240, 246, 248)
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
        (width - 46.).max(1.),
    );
    let height = (label.size().y + 14.).max(if touch { 44. } else { 35. });
    let (_, rect) = ui.allocate_space(vec2(width, height));
    let response = ui
        .interact(rect, id, Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    response.widget_info(|| {
        WidgetInfo::selected(WidgetType::RadioButton, ui.is_enabled(), selected, text)
    });
    if ui.is_rect_visible(rect) {
        let hover = response.hovered() || response.has_focus();
        let active = ui.ctx().animate_bool(id.with("select"), selected);
        let fill = if response.is_pointer_button_down_on() {
            0.21
        } else if hover {
            0.10
        } else {
            0.
        };
        let border = if hover { 0.72 } else { 0.19 + active * 0.54 };
        let p = ui.painter();
        panel(
            p,
            rect,
            face.lerp_to_gamma(mint, fill + active * 0.07),
            Stroke::new(1_f32, face.lerp_to_gamma(mint, border)),
        );
        let c = rect.left_center() + vec2(18., 0.);
        let frame = Rect::from_center_size(c, Vec2::splat(13.));
        p.rect_stroke(
            frame,
            1,
            Stroke::new(
                1.4_f32,
                if selected || hover {
                    mint
                } else {
                    ui.visuals().weak_text_color()
                },
            ),
            StrokeKind::Inside,
        );
        if active > 0. {
            p.rect_filled(Rect::from_center_size(c, Vec2::splat(7. * active)), 0, mint);
        }
        let y = rect.center().y - label.size().y / 2.;
        p.galley(pos2(rect.left() + 34., y), label, ink);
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
