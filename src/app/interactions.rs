use super::*;
use crate::chat::McpForm;
use serde_json::Value;

pub(super) fn mcp_form(ui: &mut Ui, form: &mut McpForm, params: &Value) -> bool {
    if !McpForm::supported(params) {
        ui.label(tr(
            "暂不支持此验证方式，请拒绝本次请求。",
            "This verification method is unavailable. Decline this request.",
        ));
        return false;
    }
    let schema = &params["requestedSchema"];
    ui.weak(tr(
        "请勿填写密码、密钥或验证码。",
        "Do not enter passwords, API keys, or verification codes.",
    ));
    if McpForm::structured(schema) {
        for (name, field) in schema["properties"].as_object().into_iter().flatten() {
            ui.push_id(name, |ui| {
                let required = McpForm::required(schema, name);
                let title = field["title"].as_str().unwrap_or(name);
                ui.strong(format!("{title}{}", if required { " *" } else { "" }));
                if let Some(description) = field["description"].as_str() {
                    ui.small(description);
                }
                if field["type"] == "boolean"
                    || field["enum"].is_array()
                    || field["oneOf"].is_array()
                {
                    ui.horizontal_wrapped(|ui| {
                        let mut choice = |value: &str, caption: &str| {
                            let selected =
                                form.fields.get(name).is_some_and(|answer| answer == value);
                            if ui.pixel_selectable_label(selected, caption).clicked() {
                                if selected {
                                    form.fields.remove(name);
                                } else {
                                    form.fields.insert(name.clone(), value.to_owned());
                                }
                            }
                        };
                        if field["type"] == "boolean" {
                            choice("true", tr("是", "Yes"));
                            choice("false", tr("否", "No"));
                        }
                        for (index, value) in
                            field["enum"].as_array().into_iter().flatten().enumerate()
                        {
                            if let Some(value) = value.as_str() {
                                choice(value, field["enumNames"][index].as_str().unwrap_or(value));
                            }
                        }
                        for option in field["oneOf"].as_array().into_iter().flatten() {
                            if let Some(value) = option["const"].as_str() {
                                choice(value, option["title"].as_str().unwrap_or(value));
                            }
                        }
                    });
                } else {
                    let input = form.fields.entry(name.clone()).or_default();
                    let hint = match field["type"].as_str() {
                        Some("number") => tr("数字", "Number"),
                        Some("integer") => tr("整数", "Integer"),
                        _ => field["format"].as_str().unwrap_or(name),
                    };
                    ui.add(
                        crate::widgets::TextEdit::singleline(input)
                            .hint_text(hint)
                            .desired_width(f32::INFINITY),
                    );
                    if input.is_empty() {
                        form.fields.remove(name);
                    } else if McpForm::parse(field, input).is_none() {
                        ui.colored_label(
                            ui.visuals().error_fg_color,
                            tr(
                                "请检查输入类型、长度或范围。",
                                "Check the type, length, or range.",
                            ),
                        );
                    }
                }
                ui.add_space(5.0);
            });
        }
    } else {
        ui.add(
            crate::widgets::TextEdit::multiline(&mut form.raw)
                .desired_rows(4)
                .desired_width(f32::INFINITY)
                .hint_text(tr("请填写 JSON 对象", "Enter a JSON object")),
        );
    }
    CollapsingHeader::new(tr("字段定义", "Field definitions"))
        .default_open(!McpForm::structured(schema))
        .show(ui, |ui| {
            ui.add(
                Label::new(
                    RichText::new(serde_json::to_string_pretty(schema).unwrap_or_default())
                        .monospace(),
                )
                .wrap(),
            );
        });
    form.content(params).is_some()
}

impl App {
    pub(super) fn questions(&mut self, ui: &mut Ui, request: &Value, height: f32) {
        let groups = request["params"]["questions"]
            .as_array()
            .map_or(&[][..], Vec::as_slice);
        let mut complete = !groups.is_empty();
        let mut clicked = false;
        let mut fixed = true;
        let mut submit = false;
        let mut skip = false;
        ui.push_id(
            ("agent-questions", &self.chat.active.id, &request["id"]),
            |ui| {
                ScrollArea::vertical()
                    .max_height(height)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        for question in groups {
                            let id = question["id"].as_str().unwrap_or_default();
                            ui.push_id(id, |ui| {
                                ui.add_space(4.0);
                                if let Some(header) =
                                    question["header"].as_str().filter(|s| !s.is_empty())
                                {
                                    ui.small(header);
                                }
                                ui.add(
                                    Label::new(
                                        RichText::new(
                                            question["question"].as_str().unwrap_or_default(),
                                        )
                                        .strong(),
                                    )
                                    .wrap(),
                                );
                                let answer =
                                    self.chat.question_answers.entry(id.to_owned()).or_default();
                                let options = question["options"].as_array();
                                let secret = question["isSecret"] == true;
                                for (j, option) in options.into_iter().flatten().enumerate() {
                                    let label = option["label"].as_str().unwrap_or_default();
                                    if codex_link::questions::option_button(
                                        ui,
                                        ui.id().with(j),
                                        label,
                                        answer == label,
                                        false,
                                        (!secret && groups.len() == 1).then_some(j),
                                    ) {
                                        *answer = label.to_owned();
                                        clicked = true;
                                    }
                                    if let Some(description) =
                                        option["description"].as_str().filter(|s| !s.is_empty())
                                    {
                                        ui.small(description);
                                    }
                                }
                                fixed &= !secret
                                    && options.is_some_and(|list| {
                                        list.iter().any(|o| o["label"] == *answer)
                                    });
                                if options.is_none_or(Vec::is_empty) || question["isOther"] == true
                                {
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
                ui.horizontal_wrapped(|ui| {
                    if !fixed {
                        submit = ui
                            .add_enabled(
                                complete,
                                crate::widgets::Button::new(crate::i18n::text("提交回答"))
                                    .selected(true),
                            )
                            .clicked();
                    }
                    skip = ui.pixel_button(crate::i18n::text("跳过")).clicked();
                });
            },
        );
        if skip || complete && (submit || clicked && fixed) {
            self.chat.answer_questions(skip);
            ui.ctx().request_repaint();
        }
    }
}
