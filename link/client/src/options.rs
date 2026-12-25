//! The host advertises model capabilities. Never infer tiers from model names.
use super::*;

// Keep the qualified identifier in prefs and commands for exact routing.
pub(crate) fn model_label(id: &str) -> &str {
    id.strip_prefix("cpx-")
        .and_then(|s| s.split_once('/'))
        .filter(|(key, name)| uuid::Uuid::try_parse(key).is_ok() && !name.is_empty())
        .map_or(id, |(_, name)| name)
}

pub(crate) fn effort(en: bool, id: &str) -> &str {
    match id {
        "" => tr(en, "自动", "Auto"),
        "none" => tr(en, "关闭", "Off"),
        "minimal" => tr(en, "极低", "Min"),
        "low" => tr(en, "低", "Low"),
        "medium" => tr(en, "中", "Med"),
        "high" => tr(en, "高", "High"),
        "xhigh" => tr(en, "极高", "X-high"),
        "ultra" => tr(en, "超高", "Ultra"),
        "max" => tr(en, "最高", "Max"),
        "persistent" => tr(en, "持续", "Pers."),
        s => s,
    }
}

/// Stable by protocol name, independent of the levels offered by a model.
pub fn effort_color(effort: &str, dark: bool) -> Color32 {
    let [r, g, b] = match effort {
        "none" => [179, 179, 187],
        "minimal" => [126, 228, 221],
        "low" => [82, 192, 255],
        "medium" => [67, 229, 142],
        "high" => [255, 192, 64],
        "xhigh" => [196, 143, 255],
        "ultra" => [255, 143, 84],
        "max" => [255, 101, 145],
        "persistent" => [139, 149, 255],
        _ => [158, 189, 230],
    };
    let color = Color32::from_rgb(r, g, b);
    if dark {
        color
    } else {
        color.lerp_to_gamma(Color32::BLACK, 0.46)
    }
}

fn choice<'a>(view: &'a V, prefs: &V) -> Option<&'a V> {
    array(&view["choices"])
        .iter()
        .find(|m| m["id"] == prefs["model"] && m["pool"] == prefs["pool"])
}

fn lightning(ui: &Ui, at: Pos2, lit: bool) {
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
                at.round() + vec2((start as f32 - 3.) * 2., (i as f32 - 4.) * 2.),
                vec2(len as f32 * 2., 2.),
            ),
            0,
            color,
        );
    }
}

fn chip(
    ui: &mut Ui,
    rect: Rect,
    salt: &str,
    text: &str,
    active: bool,
    enabled: bool,
    tone: Option<Color32>,
) -> Response {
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
    let fg = if let Some(tone) = tone {
        tone
    } else if !enabled {
        ui.visuals().weak_text_color()
    } else if active {
        tint(ui)
    } else {
        ui.visuals().text_color()
    };
    let p = ui.painter();
    desktop::frame(
        p,
        rect.shrink(1.),
        fg.gamma_multiply(if active {
            0.13 + k * 0.08
        } else {
            0.045 + k * 0.08
        }),
        Stroke::new(
            1_f32,
            fg.gamma_multiply(if tone.is_some() {
                0.52 + k * 0.28
            } else {
                0.18 + k * 0.24
            }),
        ),
    );
    let arrow = matches!(salt, "model" | "effort") && rect.width() >= 48.;
    let icon_width = if salt == "model" && rect.width() >= 136. {
        23.
    } else {
        0.
    };
    if icon_width > 0. {
        pixel::paint(ui, Art::Chip, rect.left_center() + vec2(17., 0.), 19., k);
    }
    let pad = if arrow { 13. } else { 0. };
    if !text.is_empty() {
        let galley = WidgetText::from(RichText::new(text).size(13.)).into_galley(
            ui,
            Some(TextWrapMode::Truncate),
            (rect.width() - 9. - pad - icon_width).max(1.),
            TextStyle::Body,
        );
        p.galley(
            rect.center() - 0.5 * galley.size() - vec2(0.5 * (pad - icon_width), 0.),
            galley,
            fg,
        );
    }
    if arrow && enabled {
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

// Drag locally. Commit just the final detent so a slow connection never
// queues a series of intermediate settings for the model.
fn effort_slider<'a>(
    ui: &mut Ui,
    en: bool,
    levels: &'a [V],
    current: &str,
    dark: bool,
) -> Option<&'a str> {
    let steps = levels.len();
    let id = |i: usize| if i == 0 { "" } else { txt(&levels[i - 1]) };
    let selected = (0..=steps).find(|&i| id(i) == current).unwrap_or_default();
    let (bounds, resp) =
        ui.allocate_exact_size(vec2(ui.available_width(), 94.), Sense::click_and_drag());
    let track = bounds.shrink2(vec2(15., 0.));
    let x = |i: usize| track.left() + track.width() * i as f32 / steps.max(1) as f32;
    let at = resp
        .interact_pointer_pos()
        .filter(|_| resp.is_pointer_button_down_on() || resp.clicked() || resp.drag_stopped())
        .map_or(selected, |pos| {
            (((pos.x - track.left()) / track.width()).clamp(0., 1.) * steps as f32).round() as usize
        });
    let tone = effort_color(id(at), dark);
    let p = ui.painter();
    p.text(
        bounds.left_top() + vec2(6., 5.),
        Align2::LEFT_TOP,
        tr(en, "推理强度", "Reasoning"),
        FontId::proportional(15.),
        ui.visuals().text_color(),
    );
    p.text(
        bounds.right_top() + vec2(-6., 5.),
        Align2::RIGHT_TOP,
        effort(en, id(at)),
        FontId::proportional(15.),
        tone,
    );
    let y = bounds.center().y + 3.;
    p.rect_filled(
        Rect::from_min_max(pos2(x(0), y - 3.), pos2(x(steps), y + 3.)),
        0,
        ui.visuals().weak_text_color().gamma_multiply(0.32),
    );
    p.rect_filled(
        Rect::from_min_max(pos2(x(0), y - 3.), pos2(x(at), y + 3.)),
        0,
        tone,
    );
    for i in 0..=steps {
        let dot = pos2(x(i), y);
        p.rect_filled(
            Rect::from_center_size(dot, Vec2::splat(9.)),
            0,
            effort_color(id(i), dark),
        );
        if i == 0 || i == steps || track.width() / steps.max(1) as f32 >= if en { 52. } else { 35. }
        {
            p.text(
                pos2(
                    x(i).clamp(bounds.left() + 22., bounds.right() - 22.),
                    y + 26.,
                ),
                Align2::CENTER_CENTER,
                effort(en, id(i)),
                FontId::proportional(11.),
                if i == at {
                    tone
                } else {
                    ui.visuals().weak_text_color()
                },
            );
        }
    }
    let knob = Rect::from_center_size(pos2(x(at), y), vec2(19., 26.));
    panel(p, knob, tone, Stroke::new(1_f32, ui.visuals().text_color()));
    p.rect_filled(knob.shrink2(vec2(7., 6.)), 0, Color32::BLACK);
    let released =
        resp.clicked() || (resp.drag_stopped() && ui.input(|i| i.pointer.primary_released()));
    (released
        && resp
            .interact_pointer_pos()
            .is_some_and(|p| bounds.expand(12.).contains(p)))
    .then(|| id(at))
}

fn menu(trigger: &Response, width: f32, edge: Option<Color32>, rows: impl FnOnce(&mut Ui)) {
    let bounds = trigger.ctx.content_rect();
    let w = width.min((bounds.width() - 28.).max(75.));
    let mut popup = Popup::menu(trigger);
    if let Some(color) = edge {
        let style = trigger.ctx.style();
        let stroke = style.visuals.panel_fill.lerp_to_gamma(color, 0.62);
        popup = popup.frame(Frame::popup(&style).stroke(Stroke::new(1.0_f32, stroke)));
    }
    popup.align(RectAlign::TOP_START).width(w).show(|ui| {
        ui.set_width(w);
        ui.spacing_mut().item_spacing.y = 3.;
        ui.visuals_mut().selection.bg_fill = tint(ui).gamma_multiply(0.16);
        ScrollArea::vertical()
            .max_height((bounds.height() * 0.48).min(350.))
            .show(ui, rows);
    });
}
fn item(ui: &mut Ui, label: &str, selected: bool, tone: Option<Color32>) -> bool {
    let text = RichText::new(label).size(14.);
    let text = if let Some(c) = tone {
        text.color(c)
    } else if selected {
        text.color(tint(ui))
    } else {
        text
    };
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
    pub fn composer_color(&self, dark: bool) -> Option<Color32> {
        self.view["prefs"]["effort"]
            .as_str()
            .map(|id| effort_color(id, dark))
    }
    pub fn watchers(&self) -> &[V] {
        if self.online {
            array(&self.data["watchers"])
        } else {
            &[]
        }
    }
    pub(super) fn draft_pin(&self) -> String {
        self.draft_from(txt(&self.view["thread"]))
    }

    pub(super) fn project_pin(&self, id: &str) -> Option<String> {
        (id.len() == 32
            && id.bytes().all(|c| c.is_ascii_hexdigit())
            && array(&self.view["projects"])
                .iter()
                .take(64)
                .any(|p| p["id"] == id && !txt(&p["name"]).is_empty()))
        .then(|| self.draft_from(&format!("p-{id}")))
    }

    fn draft_from(&self, parent: &str) -> String {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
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
        if pin == self.pin {
            self.retry_view(ctx);
            return;
        }
        if pin.len() > 96
            || !pin
                .bytes()
                .all(|x| x.is_ascii_alphanumeric() || matches!(x, b'-' | b'_'))
        {
            return;
        }
        if self.send(ctx, json!({"op":"watch","device":self.target,"pin":pin})) {
            self.pin = pin;
            self.sync_wait = None;
            if !retain {
                self.loading_pin();
            }
        }
    }
    pub(super) fn synced_view(&mut self, ctx: &Context, mut view: V, can_control: bool) {
        #[cfg(any(target_os = "android", test))]
        if can_control
            && let Some((device, id, _)) = &self.deleting
            && *device == self.target
            && view["deleteAck"]["id"] == *id
        {
            let id = id.clone();
            self.deleting = None;
            if view["deleteAck"]["ok"] == true {
                self.forget_mobile_chat(&id);
                if id == self.pin {
                    let next = self.draft_from("");
                    self.select_remote(ctx, &next, false);
                    return;
                }
            } else {
                self.error(&format!("Delete failed · {}", view["deleteAck"]["code"]));
            }
        }
        // The relay can omit the conversation list on an interim view.
        // Keep the picker usable only within this same authorized device.
        if can_control
            && !self.pin.is_empty()
            && (view["loading"] == true || view["unavailable"] == true)
            && !view["threads"].is_array()
            && self.view["threads"].is_array()
        {
            view["threads"] = self.view["threads"].take();
        }
        let id = txt(&view["thread"]);
        if self.binding_pin()
            && can_control
            && view["unavailable"] != true
            && (view["loading"] == true || self.pin != id || view["independent"] != true)
        {
            // Keep the assigned thread visible until its private subscription
            // is confirmed. Empty relay placeholders cannot authorize a send.
            return;
        }
        if !self.pin.is_empty()
            && !self.pin.starts_with("draft-")
            && view.is_object()
            && view["loading"] != true
            && view["unavailable"] != true
            && self.pin != id
        {
            // An obsolete envelope must not re-enable controls for a different
            // chat, even though the poller has already consumed its revision.
            if self.view["loading"] != true {
                self.loading_pin();
            }
            return;
        }
        if view["independent"] == true
            && can_control
            && view["mobile"] != true
            && view["unavailable"] != true
            && view["loading"] != true
        {
            if self.fork_ack(ctx, &view) {
                return;
            }
            if self.pin.is_empty() {
                let id = id.to_owned();
                self.change_view(view);
                // The authorized public snapshot already contains this chat.
                // Keep it readable (and allow drafting) while binding, but
                // never use it to send or approve an action.
                self.select_remote(ctx, &id, !id.is_empty());
                if self.pin.is_empty() {
                    self.loading_pin();
                } else if !id.is_empty() {
                    self.sync_wait = Some(remote_sync::Wait::default());
                }
                return;
            }
            if self.pin.starts_with("draft-") && !id.is_empty() {
                self.text_ack(&view);
                if self.text_receipt.is_some() {
                    return;
                }
                #[cfg(any(target_os = "android", test))]
                {
                    // The receipt belongs to the draft pin; never drop the
                    // subscription while its desktop download is still active.
                    self.upload_ack(&view);
                    if self.delivery_id().is_some() {
                        return;
                    }
                }
                let old = self.pin.clone();
                self.select_remote(ctx, id, true);
                if self.pin != id {
                    self.loading_pin();
                    return;
                }
                if let Some(dest) = self.destination.as_mut()
                    && dest.device == self.target
                    && dest.thread == old
                {
                    // Draft and assigned id identify the same conversation.
                    // Keep edits made after pressing Send in the new chat.
                    if let Some(edit) = &mut self.edit
                        && edit.multiline()
                        && edit.value == self.inputs[5]
                        && let Some(key) = &mut edit.destination
                        && *key == *dest
                    {
                        key.thread = id.to_owned();
                    }
                    dest.thread = id.to_owned();
                }
                self.change_view(view);
                self.sync_wait = Some(remote_sync::Wait::default());
                return;
            }
        }
        self.change_view(view);
    }

    pub(super) fn codex_unsigned(&self) -> bool {
        self.view["codexSignedIn"] == false && self.view["prefs"]["pool"] != true
    }

    pub(super) fn first_routed_choice(&self) -> Option<V> {
        array(&self.view["choices"])
            .iter()
            .find(|m| m["pool"] == true && !txt(&m["id"]).is_empty())
            .cloned()
    }

    pub(super) fn switch_to_choice(&mut self, ctx: &Context, entry: &V, connected_to_pc: bool) {
        if !self.view["prefs"].is_object() {
            return;
        }
        let mut prefs = self.view["prefs"].clone();
        prefs["model"] = entry["id"].clone();
        prefs["pool"] = entry["pool"].clone();
        prefs["effort"] = entry["saved"].clone();
        prefs["tier"] = entry["tier"].clone();
        if prefs != self.view["prefs"] {
            self.view["prefs"] = prefs;
            if connected_to_pc {
                self.action(ctx, "settings", "");
            }
        }
    }

    pub(super) fn remote_preferences(&mut self, ui: &mut Ui, en: bool) {
        self.preferences(ui, en, true);
    }

    pub(super) fn preferences(&mut self, ui: &mut Ui, en: bool, connected_to_pc: bool) {
        if !self.view["prefs"].is_object() {
            return;
        }
        let mut prefs = self.view["prefs"].clone();
        let current = choice(&self.view, &prefs);
        let enabled = ui.is_enabled()
            && self.online
            && !self.binding_pin()
            && !self.pin.is_empty()
            && self.view["adjustable"] != false;
        let w = ui.available_width().max(1.);
        let (r, _) = ui.allocate_exact_size(vec2(w, 42.), Sense::hover());
        let r = r.shrink2(vec2(0., 4.));
        let compact = w < 293.;
        let gap = 4.;
        let plan = if compact { 42. } else { 56. };
        let level = if compact { 74. } else { 94. };
        let model_w = (r.width() - plan - level - 2. * gap).max(1.);
        let model_rect = Rect::from_min_size(r.min, vec2(model_w, r.height()));
        let level_rect = Rect::from_min_size(
            pos2(model_rect.right() + gap, r.top()),
            vec2(level, r.height()),
        );
        let plan_rect = Rect::from_min_size(
            pos2(level_rect.right() + gap, r.top()),
            vec2((r.right() - (level_rect.right() + gap)).max(1.), r.height()),
        );
        let pool = prefs["pool"] == true;
        let unsigned = self.view["codexSignedIn"] == false;
        let has_both = array(&self.view["choices"])
            .iter()
            .any(|m| m["pool"] == true)
            && array(&self.view["choices"])
                .iter()
                .any(|m| m["pool"] != true);
        let base_model = match model_label(txt(&prefs["model"])) {
            "" => tr(en, "默认模型", "Default"),
            v => v,
        };
        let model = if pool {
            format!("{} · {base_model}", tr(en, "路由", "Routed"))
        } else if unsigned {
            format!("Codex · {base_model} · {}", tr(en, "未登录", "Unsigned"))
        } else if has_both {
            format!("Codex · {base_model}")
        } else {
            base_model.to_owned()
        };
        let model_tone = (!pool && unsigned).then_some(ui.visuals().warn_fg_color);
        let trigger = chip(ui, model_rect, "model", &model, true, enabled, model_tone);
        if enabled {
            menu(&trigger, 295., None, |ui| {
                let mut last = None;
                for entry in array(&self.view["choices"]) {
                    let pool = entry["pool"] == true;
                    if last != Some(pool) {
                        if pool {
                            ui.weak(tr(en, "服务商路由", "Routed models"));
                        } else if unsigned {
                            ui.colored_label(
                                ui.visuals().warn_fg_color,
                                tr(en, "Codex · 未登录", "Codex · Not signed in"),
                            );
                        } else {
                            ui.weak("Codex");
                        }
                        last = Some(pool);
                    }
                    let label = match model_label(txt(&entry["id"])) {
                        "" => tr(en, "默认模型", "Default"),
                        s => s,
                    };
                    let selected = entry["id"] == prefs["model"] && entry["pool"] == prefs["pool"];
                    if item(ui, label, selected, None) && !selected {
                        prefs["model"] = entry["id"].clone();
                        prefs["pool"] = entry["pool"].clone();
                        prefs["effort"] = entry["saved"].clone();
                        prefs["tier"] = entry["tier"].clone();
                    }
                }
            });
        }
        let levels = current.map_or(&[][..], |m| array(&m["levels"]));
        let speed = current.filter(|m| m["fast"] == true || m["ultra"] == true);
        let lit = matches!(txt(&prefs["tier"]), "fast" | "ultra");
        let can_reason = enabled && (!levels.is_empty() || speed.is_some());
        let label = effort(en, txt(&prefs["effort"]));
        let dark = ui.visuals().dark_mode;
        let color = effort_color(txt(&prefs["effort"]), dark);
        let trigger = chip(
            ui,
            level_rect,
            "effort",
            label,
            true,
            can_reason,
            Some(color),
        );
        if can_reason {
            let width = (ui.ctx().content_rect().width() - 66.).clamp(136., 340.);
            let screen = ui.ctx().content_rect();
            let x = if screen.width() < 540. {
                screen.center().x
            } else {
                trigger.rect.center().x.clamp(
                    screen.left() + width / 2. + 12.,
                    screen.right() - width / 2. - 12.,
                )
            };
            Popup::menu(&trigger)
                .anchor(Rect::from_center_size(
                    pos2(x, trigger.rect.center().y),
                    trigger.rect.size(),
                ))
                .align(RectAlign::TOP)
                .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
                .frame(Frame::popup(ui.style()).stroke(Stroke::new(1_f32, color)))
                .width(width)
                .show(|ui| {
                    ui.set_width(width);
                    if !levels.is_empty()
                        && let Some(next) =
                            effort_slider(ui, en, levels, txt(&prefs["effort"]), dark)
                    {
                        prefs["effort"] = json!(next);
                        ui.close();
                    }
                    if let Some(model) = speed {
                        if !levels.is_empty() {
                            ui.separator();
                        }
                        let (row, rsp) = ui.allocate_exact_size(vec2(width, 44.), Sense::click());
                        let on = ui.ctx().animate_bool_with_time(
                            rsp.id.with("toggle"),
                            lit,
                            ui.style().animation_time,
                        );
                        let tint = tint(ui);
                        lightning(ui, row.left_center() + vec2(12., 0.), lit);
                        let title = tr(en, "快速模式", "Fast mode");
                        rsp.widget_info(|| {
                            WidgetInfo::selected(WidgetType::Checkbox, true, lit, title)
                        });
                        ui.painter().text(
                            row.left_center() + vec2(28., 0.),
                            Align2::LEFT_CENTER,
                            title,
                            FontId::proportional(14.),
                            ui.visuals().text_color(),
                        );
                        let rail = Rect::from_center_size(
                            row.right_center() - vec2(25., 0.),
                            vec2(40., 20.),
                        );
                        panel(
                            ui.painter(),
                            rail,
                            ui.visuals().faint_bg_color.lerp_to_gamma(tint, on * 0.4),
                            Stroke::new(
                                1_f32,
                                ui.visuals().weak_text_color().lerp_to_gamma(tint, on),
                            ),
                        );
                        let dot = rail.left_center() + vec2(10. + 20. * on, 0.);
                        ui.painter().rect_filled(
                            Rect::from_center_size(dot, Vec2::splat(12.)),
                            1,
                            ui.visuals().weak_text_color().lerp_to_gamma(tint, on),
                        );
                        if rsp.clicked() {
                            prefs["tier"] = json!(if lit {
                                "default"
                            } else if model["fast"] == true {
                                "fast"
                            } else {
                                "ultra"
                            });
                        }
                        ui.weak(tr(
                            en,
                            "快速模式可能增加用量",
                            "Fast mode may increase usage",
                        ));
                    }
                });
        }
        let planned = prefs["plan"] == true;
        if chip(
            ui,
            plan_rect,
            "plan",
            tr(en, "计划", "Plan"),
            planned,
            enabled,
            None,
        )
        .clicked()
        {
            prefs["plan"] = json!(!planned);
        }
        if enabled && prefs != self.view["prefs"] {
            self.view["prefs"] = prefs;
            if connected_to_pc {
                self.action(ui.ctx(), "settings", "");
            }
        }
    }
    pub(super) fn remote_stats(&self, ui: &mut Ui, en: bool) {
        use egui::emath::GuiRounding;
        let (r, response) =
            ui.allocate_exact_size(vec2(ui.available_width(), STATS_HEIGHT), Sense::hover());
        if !ui.is_rect_visible(r) {
            return;
        }
        let s = &self.view["stats"];
        let width = r.width() / 4.;
        let m = metrics(s, en, width < 88., self.online);
        let faint = ui.visuals().weak_text_color();
        let accent = tint(ui);
        let gold = ui.visuals().warn_fg_color;
        let mut colors = [
            ui.visuals().text_color(),
            accent,
            accent,
            ui.visuals().text_color(),
        ];
        colors[2] = match m.context {
            Some(v) if v >= 0.95 => ui.visuals().error_fg_color,
            Some(v) if v >= 0.8 => gold,
            _ => ui.visuals().text_color(),
        };
        if !self.online {
            colors[3] = gold;
        } else if s["elapsed"].is_number() {
            colors[3] = match txt(&s["phase"]) {
                "Thinking" | "Waiting" | "Writing" | "Answer" => accent,
                "Stopping" => ui.visuals().error_fg_color,
                _ => gold,
            };
        }
        let p = ui.painter();
        let ppp = p.pixels_per_point();
        let ink = |at: Pos2, size: Vec2, color: Color32| {
            p.rect_filled(Rect::from_min_size(at, size).round_to_pixels(ppp), 0, color);
        };
        for (i, ((label, value), color)) in m.fields.iter().zip(colors).enumerate() {
            let left = r.left() + i as f32 * width;
            if i > 0 {
                ink(
                    pos2(left, r.top() + 9.),
                    vec2(1., STATS_HEIGHT - 18.),
                    faint.gamma_multiply(0.19),
                );
            }
            let max = (width - 5.).max(1.);
            let mid = pos2(left + width * 0.5, r.center().y);
            let text = |s: &str, size: f32, color: Color32| {
                WidgetText::from(RichText::new(s).color(color).size(size)).into_galley(
                    ui,
                    Some(TextWrapMode::Truncate),
                    max,
                    TextStyle::Body,
                )
            };
            let small = if width < 69. { 10.5 } else { 11.5 };
            let size = if width < 69. { 12.5 } else { 14. };
            let mut title = text(label, small, faint);
            let mut g = text(value, size, if value == "—" { faint } else { color });
            if i == 2 {
                if let Some(ratio) = m.context {
                    let both = text(&format!("{label} {value}"), small, faint);
                    title = if both.elided {
                        text(&format!("{} {value}", tr(en, "上下文", "Ctx")), 10., faint)
                    } else {
                        both
                    };
                    // Underline the count. A meter alongside it would squeeze
                    // the actual context length out on the smallest phones.
                    let step = ((max.min(78.) / 12.) * ppp).floor() / ppp;
                    if step >= 2. {
                        for n in 0..12 {
                            let x = mid.x - 6. * step + n as f32 * step;
                            let filled = (12. * ratio - n as f64).clamp(0., 1.) as f32;
                            let fill = if ratio < 0.8 { accent } else { color };
                            ink(
                                pos2(x, r.bottom() - 3.),
                                vec2(step - 1. / ppp, 1.5),
                                faint.gamma_multiply(0.19).lerp_to_gamma(fill, filled),
                            );
                        }
                    }
                }
                if m.tokens != Tokens::default() {
                    for (terse, fs) in [
                        (false, size),
                        (true, size.min(13.)),
                        (true, 11.),
                        (true, 9.5),
                    ] {
                        let pair = text(&m.tokens.pair(terse), fs, color);
                        if !pair.elided {
                            g = pair;
                            break;
                        }
                    }
                }
            }
            p.galley(mid - vec2(0., 8.5) - title.size() * 0.5, title, faint);
            p.galley(mid + vec2(0., 7.0) - g.size() * 0.5, g, color);
        }
        response.on_hover_ui(|ui| {
            ui.set_max_width(260.);
            ui.label(tr(
                en,
                "首字等待从提交算到正文出现。平均生成速度按输出 Token 和总用时计算，包含等待和执行工具的时间。",
                "First token measures the wait for visible text. Average output per second includes waits and tool time.",
            ));
            if let Some(n) = s["count"].as_u64().filter(|&n| n > 0) {
                ui.weak(format!("{}  {n}", tr(en, "已统计轮次", "Measured turns")));
            }
            if m.tokens != Tokens::default() {
                ui.weak(format!("{}  {}",tr(en, "已用上下文", "Context used"),m.tokens.exact()));
            }
        });
    }
}

pub(super) const STATS_HEIGHT: f32 = 44.;

fn span(t: u64) -> String {
    let (unit, scale, next) = match t {
        0..=59 => return format!("{t}s"),
        60..=3599 => ("m", 60, "s"),
        3600..=86399 => ("h", 3600, "m"),
        _ if t >= 86_400_000 => return ">999d".into(),
        _ => ("d", 86400, "h"),
    };
    let lower = t % scale / (if scale == 86400 { 3600 } else { scale / 60 });
    if lower == 0 {
        format!("{}{unit}", t / scale)
    } else {
        format!("{}{unit} {lower}{next}", t / scale)
    }
}

struct Metrics {
    fields: [(&'static str, String); 4],
    context: Option<f64>,
    tokens: Tokens,
}

fn metrics(s: &V, en: bool, compact: bool, online: bool) -> Metrics {
    let l = |a, b| tr(en, a, b);
    let number = |key: &str| s[key].as_f64().filter(|&v| v.is_finite() && v >= 0.);
    let first = number("first").map_or_else(
        || "—".into(),
        |n| {
            if n >= 100. {
                span(n as u64)
            } else if n > 0. && n < 0.01 {
                "<0.01s".into()
            } else {
                format!("{n:.2}s")
            }
        },
    );
    let rate = number("speed").map_or_else(
        || "—".into(),
        |n| {
            if n >= 1e6 {
                ">999k".into()
            } else if n >= 1000. {
                format!("{:.1}k", n / 1000.)
            } else {
                format!("{n:.1}")
            }
        },
    );
    let tokens = Tokens {
        used: s["usage"].as_u64().unwrap_or_default(),
        window: s["window"].as_u64().unwrap_or_default(),
    };
    let context = tokens.ratio();
    let usage = tokens.percent();
    let status = if !online {
        (l("连接", "Status"), l("离线", "Offline").into())
    } else if let Some(t) = s["elapsed"].as_u64() {
        let phase = phase_label(txt(&s["phase"]), en);
        let phase = if phase.is_empty() {
            l("工作中", "Working")
        } else {
            phase
        };
        (phase, span(t))
    } else if let Some(n) = s["count"].as_u64().filter(|&n| n > 0) {
        let count = if n > 9999 {
            ">9999".to_owned()
        } else {
            n.to_string()
        };
        (
            l("统计轮次", "Samples"),
            format!("{count} {}", l("轮", if n == 1 { "turn" } else { "turns" })),
        )
    } else {
        (l("状态", "Status"), l("就绪", "Ready").into())
    };
    let delay = if compact {
        l("平均首字", "First token")
    } else {
        l("平均首字等待", "Avg first token")
    };
    let speed = if compact {
        l("每秒 Token", "Tokens/s")
    } else {
        l("平均 Token/秒", "Avg tokens/s")
    };
    Metrics {
        fields: [
            (delay, first),
            (speed, rate),
            (l("上下文", "Context"), usage),
            status,
        ],
        context,
        tokens,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn status_columns_fit_in_both_languages_at_mobile_and_desktop_widths() {
        let ctx = Context::default();
        let mut link = Link::new(V::Null, true);
        link.online = true;
        link.view = json!({"stats":{"first":3.3,"speed":13.4,"usage":9134,"window":10000,
            "count":1,"elapsed":770,"phase":"Thinking"}});
        for en in [false, true] {
            for w in [256., 304., 352., 422., 680.] {
                let screen = Rect::from_min_size(Pos2::ZERO, vec2(w, STATS_HEIGHT));
                let output = ctx.run(
                    RawInput {
                        screen_rect: Some(screen),
                        ..Default::default()
                    },
                    |ctx| {
                        CentralPanel::default()
                            .frame(Frame::NONE)
                            .show(ctx, |ui| link.remote_stats(ui, en));
                    },
                );
                let mut lines = 0;
                for shape in output.shapes {
                    if let Shape::Text(text) = shape.shape {
                        let i = (lines / 2) as f32;
                        let allowed = screen.with_min_x(i * w / 4.).with_max_x((i + 1.) * w / 4.);
                        let bounds = text.visual_bounding_rect();
                        assert!(
                            allowed.expand(0.5).contains_rect(bounds) && !text.galley.elided,
                            "{} {w} {bounds:?} in {allowed:?}",
                            text.galley.text()
                        );
                        lines += 1;
                    }
                }
                assert_eq!(lines, 8);
            }
        }
    }

    #[test]
    fn metrics_use_host_samples_and_scale_elapsed() {
        let s = json!({"first":1.277,"speed":33.13,"usage":222,"window":1000,"count":4,"elapsed":770,"phase":"Thinking"});
        let m = metrics(&s, false, false, true);
        assert_eq!(
            m.fields.map(|(_, v)| v),
            ["1.28s", "33.1", "22%", "12m 50s"]
        );
        assert_eq!(m.context, Some(0.222));
        assert_eq!(metrics(&s, true, true, true).fields[3].0, "Thinking");
        assert_eq!(metrics(&s, true, true, false).fields[3].1, "Offline");
        assert_eq!(
            metrics(&V::Null, false, true, true).fields.map(|(_, v)| v),
            ["—", "—", "—", "就绪"]
        );
        assert_eq!(span(86400), "1d");
        assert_eq!(span(3662), "1h 1m");
        assert_eq!(span(6), "6s");
        assert_eq!(
            metrics(&json!({"count":1}), true, true, true).fields[3].1,
            "1 turn"
        );
        assert_eq!(
            metrics(&json!({"usage":25,"window":0}), true, true, true).context,
            None
        );
    }
}
