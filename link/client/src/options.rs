//! The host advertises model capabilities. Never infer tiers from model names.
use super::*;

fn effort(en: bool, id: &str) -> &str {
    match id {
        "" => tr(en, "自动", "Auto"),
        "minimal" => tr(en, "极低", "Min"),
        "low" => tr(en, "低", "Low"),
        "medium" => tr(en, "中", "Med"),
        "high" => tr(en, "高", "High"),
        "xhigh" => tr(en, "极高", "X-high"),
        "max" => tr(en, "最高", "Max"),
        s => s,
    }
}

fn choice<'a>(view: &'a V, prefs: &V) -> Option<&'a V> {
    array(&view["choices"])
        .iter()
        .find(|m| m["id"] == prefs["model"] && m["pool"] == prefs["pool"])
}

fn chip(ui: &mut Ui, rect: Rect, salt: &str, text: &str, active: bool, enabled: bool) -> Response {
    let res = ui.interact(
        rect,
        ui.id().with(salt),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let k = ui.ctx().animate_bool_with_time(
        res.id.with("hot"),
        enabled && (res.hovered() || res.is_pointer_button_down_on()),
        ui.style().animation_time.min(0.105),
    );
    let fg = if !enabled {
        ui.visuals().weak_text_color()
    } else if active {
        tint(ui)
    } else {
        ui.visuals().text_color()
    };
    let p = ui.painter();
    panel(
        p,
        rect.shrink(1.),
        fg.gamma_multiply(if active {
            0.13 + k * 0.08
        } else {
            0.045 + k * 0.08
        }),
        Stroke::new(1_f32, fg.gamma_multiply(0.14 + k * 0.24)),
    );
    let arrow = matches!(salt, "model" | "effort") && rect.width() >= 48. && enabled;
    let pad = if arrow { 13. } else { 0. };
    let galley = WidgetText::from(RichText::new(text).size(13.)).into_galley(
        ui,
        Some(TextWrapMode::Truncate),
        (rect.width() - 9. - pad).max(1.),
        TextStyle::Body,
    );
    p.galley(
        rect.center() - 0.5 * galley.size() - vec2(0.5 * pad, 0.),
        galley,
        fg,
    );
    if arrow {
        let at = (rect.right_center() - vec2(11., 1.)).round();
        for x in -2i32..=2 {
            p.rect_filled(
                Rect::from_center_size(
                    at + vec2(x as f32 * 1.6, (1 - x.abs()) as f32 * 1.6),
                    Vec2::splat(1.75),
                ),
                0,
                fg,
            );
        }
    }
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, text));
    if enabled {
        res.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        res
    }
}

fn menu(trigger: &Response, width: f32, rows: impl FnOnce(&mut Ui)) {
    let bounds = trigger.ctx.content_rect();
    let w = width.min((bounds.width() - 28.).max(75.));
    Popup::menu(trigger)
        .align(RectAlign::TOP_START)
        .width(w)
        .show(|ui| {
            ui.set_width(w);
            ui.spacing_mut().item_spacing.y = 3.;
            ui.visuals_mut().selection.bg_fill = tint(ui).gamma_multiply(0.16);
            ScrollArea::vertical()
                .max_height((bounds.height() * 0.48).min(350.))
                .show(ui, rows);
        });
}
fn item(ui: &mut Ui, label: &str, selected: bool) -> bool {
    let text = RichText::new(label).size(14.);
    let text = if selected { text.color(tint(ui)) } else { text };
    let res = ui.add_sized(
        [ui.available_width(), 36.],
        Button::selectable(selected, text).truncate(),
    );
    if res.clicked() {
        ui.close();
        true
    } else {
        false
    }
}

impl Link {
    pub fn watchers(&self) -> &[V] {
        if self.online {
            array(&self.data["watchers"])
        } else {
            &[]
        }
    }
    fn draft_pin(&self) -> String {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let parent = txt(&self.view["thread"]);
        let mut id = format!("draft-{nonce:x}");
        if !parent.is_empty() && id.len() + parent.len() < 96 {
            id.push('_');
            id.push_str(parent);
        }
        id
    }
    pub(super) fn select_remote(&mut self, ctx: &Context, requested: &str, retain: bool) {
        let pin = if requested.is_empty() {
            self.draft_pin()
        } else {
            requested.to_owned()
        };
        if (pin == self.pin && self.view["unavailable"] != true)
            || pin.len() > 96
            || !pin
                .bytes()
                .all(|x| x.is_ascii_alphanumeric() || matches!(x, b'-' | b'_'))
        {
            return;
        }
        if self.send(ctx, json!({"op":"watch","device":self.target,"pin":pin})) {
            self.pin = pin;
            if !retain {
                let threads = self.view["threads"].take();
                self.change_view(json!({"independent":true,"loading":true,"threads":threads}));
            }
        }
    }
    pub(super) fn synced_view(&mut self, ctx: &Context, view: V, can_control: bool) {
        let id = txt(&view["thread"]);
        if view["independent"] == true
            && can_control
            && view["mobile"] != true
            && view["unavailable"] != true
            && view["loading"] != true
        {
            if self.pin.is_empty() {
                let id = id.to_owned();
                self.change_view(view);
                self.select_remote(ctx, &id, false);
                return;
            }
            if self.pin.starts_with("draft-") && !id.is_empty() {
                #[cfg(any(target_os = "android", test))]
                {
                    // The receipt belongs to the draft pin; never drop the
                    // subscription while its desktop download is still active.
                    self.upload_ack(&view);
                    if self.delivery_id().is_some() {
                        return;
                    }
                }
                self.select_remote(ctx, id, true);
            } else if !self.pin.starts_with("draft-") && self.pin != id {
                return;
            }
        }
        self.change_view(view);
    }

    pub(super) fn remote_preferences(&mut self, ui: &mut Ui, en: bool) {
        if !self.view["prefs"].is_object() {
            return;
        }
        let mut prefs = self.view["prefs"].clone();
        let current = choice(&self.view, &prefs);
        let enabled = self.online && !self.pin.is_empty() && self.view["adjustable"] != false;
        let w = ui.available_width().max(1.);
        let (r, _) = ui.allocate_exact_size(vec2(w, 42.), Sense::hover());
        let r = r.shrink2(vec2(1., 3.));
        let compact = w < 293.;
        let plan = if compact { 40. } else { 55. };
        let level = if compact { 54. } else { 77. };
        let fast = if compact { 34. } else { 42. };
        let mut x = r.left();
        let mut take = |width: f32| {
            let rect =
                Rect::from_min_size(pos2(x, r.top()), vec2((width - 3.).max(1.), r.height()));
            x += width;
            rect
        };
        let model = match txt(&prefs["model"]) {
            "" => tr(en, "默认模型", "Default"),
            v => v,
        };
        let trigger = chip(
            ui,
            take((r.width() - plan - level - fast).max(1.)),
            "model",
            model,
            true,
            enabled,
        );
        if enabled {
            menu(&trigger, 295., |ui| {
                let mut last = None;
                for entry in array(&self.view["choices"]) {
                    let pool = entry["pool"] == true;
                    if last != Some(pool) {
                        ui.weak(if pool {
                            tr(en, "服务商路由", "Routed models")
                        } else {
                            "Codex"
                        });
                        last = Some(pool);
                    }
                    let label = match txt(&entry["id"]) {
                        "" => tr(en, "默认模型", "Default"),
                        s => s,
                    };
                    let selected = entry["id"] == prefs["model"] && entry["pool"] == prefs["pool"];
                    if item(ui, label, selected) && !selected {
                        prefs["model"] = entry["id"].clone();
                        prefs["pool"] = entry["pool"].clone();
                        prefs["effort"] = entry["saved"].clone();
                        prefs["tier"] = entry["tier"].clone();
                    }
                }
            });
        }
        let levels = current.map_or(&[][..], |m| array(&m["levels"]));
        let can_reason = enabled && !levels.is_empty();
        let label = effort(en, txt(&prefs["effort"]));
        let trigger = chip(ui, take(level), "effort", label, false, can_reason);
        if can_reason {
            menu(&trigger, 150., |ui| {
                ui.weak(tr(en, "推理强度", "Reasoning"));
                for id in std::iter::once("").chain(levels.iter().map(txt)) {
                    if item(ui, effort(en, id), prefs["effort"] == id) {
                        prefs["effort"] = json!(id);
                    }
                }
            });
        }
        let can_fast = enabled && current.is_some_and(|m| m["fast"] == true || m["ultra"] == true);
        let lit = matches!(txt(&prefs["tier"]), "fast" | "ultra");
        let res = chip(ui, take(fast), "fast", "", lit, can_fast);
        let color = if lit {
            Color32::from_rgb(247, 186, 54)
        } else {
            ui.visuals().weak_text_color()
        };
        for (i, (start, len)) in [
            (3, 3),
            (2, 3),
            (1, 3),
            (0, 6),
            (2, 3),
            (2, 2),
            (1, 2),
            (1, 1),
        ]
        .into_iter()
        .enumerate()
        {
            ui.painter().rect_filled(
                Rect::from_min_size(
                    res.rect.center().round()
                        + vec2((start as f32 - 3.) * 2., (i as f32 - 4.) * 2.),
                    vec2(len as f32 * 2., 2.),
                ),
                0,
                color,
            );
        }
        if can_fast
            && res
                .on_hover_text(tr(
                    en,
                    "快速模式，可能增加用量",
                    "Fast mode may increase usage",
                ))
                .clicked()
        {
            prefs["tier"] = json!(if lit {
                "default"
            } else if current.is_some_and(|m| m["fast"] == true) {
                "fast"
            } else {
                "ultra"
            });
        }
        let planned = prefs["plan"] == true;
        if chip(
            ui,
            take(plan),
            "plan",
            tr(en, "计划", "Plan"),
            planned,
            enabled,
        )
        .clicked()
        {
            prefs["plan"] = json!(!planned);
        }
        if enabled && prefs != self.view["prefs"] {
            self.view["prefs"] = prefs;
            self.action(ui.ctx(), "settings", "");
        }
    }
    pub(super) fn remote_stats(&self, ui: &mut Ui, en: bool) {
        let s = &self.view["stats"];
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.), Sense::hover());
        let fields = metrics(s, en, rect.width() < 344.);
        let n = fields.len() as f32;
        for (i, text) in fields.iter().enumerate() {
            let max = rect.width() / n;
            let font = if max < 76. { 10.5 } else { 11.5 };
            let g = WidgetText::from(RichText::new(text).size(font)).into_galley(
                ui,
                Some(TextWrapMode::Truncate),
                (max - 2.).max(1.),
                TextStyle::Body,
            );
            let fg = if i == 1 || (i == 3 && s["elapsed"].is_number()) {
                tint(ui)
            } else {
                ui.visuals().weak_text_color()
            };
            ui.painter().galley(
                rect.left_center() + vec2((i as f32 + 0.5) * max, 0.) - g.size() * 0.5,
                g,
                fg,
            );
        }
    }
}

fn span(t: u64) -> String {
    match t {
        0..=59 => format!("{t}s"),
        60..=3599 => format!("{}m", t / 60),
        3600..=86399 => format!("{}h", t / 3600),
        _ => format!("{}d", t / 86400),
    }
}
fn metrics(s: &V, en: bool, compact: bool) -> [String; 4] {
    let first = s["first"]
        .as_f64()
        .map_or("—".into(), |n| format!("{n:.2}s"));
    let rate = s["speed"]
        .as_f64()
        .map_or("—".into(), |n| format!("{n:.1}"));
    let usage = match (s["usage"].as_u64(), s["window"].as_u64()) {
        (Some(u), Some(w)) if w > 0 => format!("{:.0}%", 100. * u as f64 / w as f64),
        _ => "—".into(),
    };
    let phase = match txt(&s["phase"]) {
        "Sending" => tr(en, "发送", "Send"),
        "Thinking" => tr(en, "思考", "Think"),
        "Waiting" => tr(en, "等待", "Wait"),
        "Writing" => tr(en, "生成", "Write"),
        "Preparing" => tr(en, "准备", "Start"),
        "Tool" => tr(en, "执行", "Tool"),
        "Approval" => tr(en, "审批", "Review"),
        "Retry" => tr(en, "重试", "Retry"),
        "Stopping" => tr(en, "停止中", "Stop"),
        _ => tr(en, "工作", "Work"),
    };
    [
        format!(
            "{} {first}",
            tr(en, "首字", if compact { "1st" } else { "TTFT" })
        ),
        format!("{rate} t/s"),
        format!("{} {usage}", tr(en, "上下文", "Ctx")),
        s["elapsed"].as_u64().map_or_else(
            || tr(en, "就绪", "Ready").into(),
            |t| format!("{phase} {}", span(t)),
        ),
    ]
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn metrics_use_host_samples_and_scale_elapsed() {
        let s = json!({"first":1.277,"speed":33.13,"usage":222,"window":1000,"elapsed":770,"phase":"Thinking"});
        assert_eq!(
            metrics(&s, false, false),
            ["首字 1.28s", "33.1 t/s", "上下文 22%", "思考 12m"]
        );
        assert_eq!(
            metrics(&V::Null, false, true),
            ["首字 —", "— t/s", "上下文 —", "就绪"]
        );
        assert_eq!(span(86400), "1d");
    }
}
