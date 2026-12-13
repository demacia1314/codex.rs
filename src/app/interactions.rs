use super::*;

impl App {
    pub(super) fn questions(&mut self, ctx: &Context, request: &serde_json::Value) {
        Modal::new(Id::new("agent-questions")).show(ctx, |ui| {
            ui.set_width(500.0);
            ui.heading(crate::i18n::text("需要你的回答"));
            let mut complete = true;
            ScrollArea::vertical().max_height(430.0).show(ui, |ui| {
                for question in request["params"]["questions"]
                    .as_array()
                    .into_iter()
                    .flatten()
                {
                    let id = question["id"].as_str().unwrap_or_default();
                    ui.push_id(id, |ui| {
                        ui.add_space(12.0);
                        ui.strong(question["header"].as_str().unwrap_or_default());
                        ui.label(question["question"].as_str().unwrap_or_default());
                        let answer = self.chat.question_answers.entry(id.to_owned()).or_default();
                        let options = question["options"].as_array();
                        for option in options.into_iter().flatten() {
                            let label = option["label"].as_str().unwrap_or_default();
                            if ui.pixel_selectable_label(answer == label, label).clicked() {
                                *answer = label.to_owned();
                            }
                            ui.small(option["description"].as_str().unwrap_or_default());
                        }
                        if options.is_none_or(Vec::is_empty) || question["isOther"] == true {
                            ui.add(
                                crate::widgets::TextEdit::singleline(answer)
                                    .password(question["isSecret"] == true)
                                    .desired_width(ui.available_width())
                                    .hint_text(crate::i18n::text("填写回答")),
                            );
                        }
                        complete &= !answer.trim().is_empty();
                    });
                }
            });
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        complete,
                        crate::widgets::Button::new(crate::i18n::text("提交回答")).selected(true),
                    )
                    .clicked()
                {
                    self.chat.answer_questions(false);
                }
                if ui.pixel_button(crate::i18n::text("跳过")).clicked() {
                    self.chat.answer_questions(true);
                }
            });
        });
    }
}
