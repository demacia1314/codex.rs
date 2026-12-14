//! Composer controls share pixel marks and focus/hover feedback. No animation
//! runs between interactions. A provider hover only changes the preview.
use super::*;
use crate::engine::Access;
use crate::i18n::text;

mod reasoning;

#[derive(Default)]
pub(super) struct Picker {
    pub confirm: Option<(String, bool, String)>,
    provider: String,
    search: String,
    cursor: Option<usize>,
    entered: Option<Instant>,
    hovering: Option<(Id, Instant)>,
}

#[derive(Clone, Copy)]
enum Mark {
    Art(Art),
    Power(usize),
    Bolt(bool),
    Model,
}
fn color(ui: &Ui, level: usize) -> Color32 {
    let tint = match level {
        0 => Color32::from_rgb(142, 184, 223),
        1 => Color32::from_rgb(88, 205, 255),
        2 => accent(ui),
        3 => Color32::from_rgb(255, 199, 85),
        4 => Color32::from_rgb(203, 147, 255),
        _ => Color32::from_rgb(255, 125, 149),
    };
    if !ui.visuals().dark_mode && level != 2 {
        tint.lerp_to_gamma(Color32::BLACK, 0.44)
    } else {
        tint
    }
}
fn rank(level: &str) -> usize {
    match level {
        "minimal" | "low" => 1,
        "medium" => 2,
        "high" => 3,
        "xhigh" => 4,
        "persistent" | "ultra" | "max" => 5,
        _ => 0,
    }
}
fn glyph(ui: &Ui, at: Pos2, mark: Mark, tint: Color32, energy: f32) {
    let p = ui.painter();
    match mark {
        Mark::Art(art) => pixel::paint(ui, art, at, 19., energy),
        Mark::Power(level) => {
            for i in 0..5 {
                let h = 4. + i as f32 * 2.5;
                let pos = at + vec2(i as f32 * 3.5 - 8., 7. - h - (energy * 2.).round());
                let active = if level == 0 { i % 2 == 0 } else { i < level };
                let col = if active {
                    tint
                } else {
                    tint.gamma_multiply(0.22)
                };
                p.rect_filled(Rect::from_min_size(pos, vec2(2.5, h)), 0, col);
            }
        }
        Mark::Bolt(ultra) => {
            for k in 0..=usize::from(ultra) {
                let origin = at
                    + vec2(
                        if ultra { -9. + 7. * k as f32 } else { -6. },
                        -9. - 2. * energy,
                    );
                for (y, (x, n)) in [
                    (3, 3),
                    (2, 3),
                    (1, 3),
                    (0, 6),
                    (0, 6),
                    (3, 2),
                    (2, 2),
                    (2, 1),
                    (1, 1),
                ]
                .into_iter()
                .enumerate()
                {
                    p.rect_filled(
                        Rect::from_min_size(
                            origin + vec2(x as f32 * 2., y as f32 * 2.),
                            vec2(n as f32 * 2., 2.),
                        ),
                        0,
                        tint,
                    );
                }
            }
        }
        Mark::Model => {
            for (i, j) in [(-1., -1.), (1., -1.), (-1., 1.), (1., 1.)] {
                p.rect_filled(
                    Rect::from_center_size(at + vec2(i, j) * (3.5 + energy), Vec2::splat(5.)),
                    0,
                    tint,
                );
            }
        }
    }
}
fn label(ui: &Ui, value: &str, width: f32) -> std::sync::Arc<Galley> {
    WidgetText::from(value).into_galley(
        ui,
        Some(TextWrapMode::Truncate),
        width.max(1.),
        TextStyle::Body,
    )
}
fn launch(
    ui: &mut Ui,
    title: &str,
    mark: Mark,
    tint: Color32,
    active: bool,
    limit: f32,
) -> Response {
    let room = ui.available_width().min(limit);
    // Keep text clear of the chevron even when the chip depresses.
    let sides = 51.;
    let size = (TextStyle::Body.resolve(ui.style()).size - 1.).clamp(13., 16.);
    let text = (!title.is_empty() && room > 65.).then(|| {
        WidgetText::from(RichText::new(title).size(size)).into_galley(
            ui,
            Some(TextWrapMode::Truncate),
            room - sides,
            TextStyle::Body,
        )
    });
    let width = text.as_ref().map_or(28., |galley| galley.size().x + sides);
    let (hit, r) = ui.allocate_exact_size(vec2(width, 28.), Sense::click());
    let press = ui.ctx().animate_bool_with_time(
        r.id.with("press"),
        r.is_pointer_button_down_on(),
        ui.style().animation_time * 0.35,
    );
    let rect = hit.shrink2(vec2(0., 1.)).shrink(press);
    #[cfg(test)]
    {
        let key = match mark {
            Mark::Art(Art::Shield) => "access-picker",
            Mark::Art(Art::Chip) => "model-picker",
            _ => "effort-picker",
        };
        let probe = (r.rect.center(), Popup::default_response_id(&r));
        ui.data_mut(|d| d.insert_temp(Id::new(key), probe));
    }
    let opened = Popup::is_id_open(ui.ctx(), Popup::default_response_id(&r));
    let hover = ease(
        ui.ctx()
            .animate_bool(r.id, r.hovered() || r.has_focus() || opened),
    );
    let bg = ui.visuals().panel_fill;
    let level = if active { 0.18 } else { 0.055 };
    let stroke = if active { 0.64 } else { 0.22 };
    crate::widgets::panel(
        ui.painter(),
        rect,
        bg.lerp_to_gamma(tint, level + 0.08 * hover),
        Stroke::new(1.0_f32, bg.lerp_to_gamma(tint, stroke + 0.35 * hover)),
    );
    let at = rect.left_center() + vec2(14., 0.);
    if let Mark::Art(art) = mark {
        pixel::paint(ui, art, at, 16., hover);
    } else {
        glyph(ui, at, mark, tint, hover * 0.55);
    }
    if let Some(text) = text {
        let pos = rect.left_center() + vec2(26., -text.size().y / 2.);
        ui.painter()
            .galley(pos, text, if active { tint } else { ink(ui) });
        let sign = 1.
            - 2. * ease(ui.ctx().animate_bool_with_time(
                r.id.with("opening"),
                opened,
                ui.style().animation_time * 0.6,
            ));
        for n in -2i32..=2 {
            let c =
                rect.right_center() + vec2(-12. + 2. * n as f32, sign * (1. - n.abs() as f32) * 2.);
            ui.painter()
                .rect_filled(Rect::from_center_size(c, Vec2::splat(2.)), 0, tint);
        }
    }
    r.on_hover_cursor(CursorIcon::PointingHand)
}
fn row(ui: &mut Ui, name: &str, mark: Mark, tint: Color32, selected: bool, tag: &str) -> Response {
    option_row(ui, name, mark, tint, selected, tag, false)
}

fn option_row(
    ui: &mut Ui,
    name: &str,
    mark: Mark,
    tint: Color32,
    selected: bool,
    tag: &str,
    flip: bool,
) -> Response {
    let (rect, r) = ui.allocate_exact_size(
        vec2(ui.available_width(), ui.spacing().interact_size.y.max(32.)),
        Sense::click(),
    );
    if !ui.is_rect_visible(rect) {
        return r;
    }
    let h = ease(
        ui.ctx()
            .animate_bool(r.id.with("hover"), r.hovered() || r.has_focus()),
    );
    let k = ease(ui.ctx().animate_bool(r.id.with("active"), selected));
    let bg = ui.visuals().panel_fill;
    let p = ui.painter();
    if h + k > 0. {
        crate::widgets::panel(
            p,
            rect,
            bg.lerp_to_gamma(tint, 0.11 * h + 0.14 * k),
            Stroke::new(1.0_f32, tint.gamma_multiply(0.24 * h + 0.48 * k)),
        );
    }
    let pos = rect.left_center() + vec2(18. + h * 2., 0.);
    glyph(ui, pos, mark, tint, h);
    let right = if tag.is_empty() { 32. } else { 49. };
    let galley = label(ui, name, rect.width() - 37. - right);
    p.galley(
        pos + vec2(17., -galley.size().y / 2.),
        galley,
        if selected { tint } else { ink(ui) },
    );
    if !tag.is_empty() {
        p.text(
            rect.right_center() - vec2(22., 0.),
            Align2::RIGHT_CENTER,
            tag,
            FontId::monospace(12.),
            muted(ui),
        );
        for i in -2_i32..=2 {
            let at = rect.right_center()
                + vec2(
                    if flip {
                        -14. + i.abs() as f32 * 2.
                    } else {
                        -10. - i.abs() as f32 * 2.
                    },
                    i as f32 * 2.,
                );
            p.rect_filled(
                Rect::from_center_size(at, Vec2::splat(2.)),
                0,
                if selected { tint } else { muted(ui) },
            );
        }
    } else if selected {
        for (x, y) in [(-2, 0), (-1, 1), (0, 2), (1, 1), (2, 0), (3, -1), (4, -2)] {
            let at = rect.right_center() + vec2(-18. + x as f32 * 2., y as f32 * 2.);
            p.rect_filled(Rect::from_center_size(at, Vec2::splat(2.5)), 0, tint);
        }
    }
    r.on_hover_cursor(CursorIcon::PointingHand)
}
// Keep the provider rail over the button, expanding toward the free edge.
fn provider_anchor(screen: Rect, center: f32, width: f32) -> (f32, bool) {
    let half = width * 0.365 * 0.5;
    let left = center - half - 11.;
    let right = center + half - width - 11.;
    let min = screen.left() + 8.;
    let max = (screen.right() - width - 30.).max(min);
    let flip = (left.clamp(min, max) - left).abs() > (right.clamp(min, max) - right).abs();
    ((if flip { right } else { left }).clamp(min, max), flip)
}

fn menu(ui: &Ui, r: &Response, w: f32, scene: &str) -> Popup<'static> {
    #[cfg(feature = "ui-smoke")]
    if ui.ctx().cumulative_frame_nr() == 34
        && (std::env::var("VIEW").as_deref() == Ok(scene)
            || (scene == "model-picker"
                && matches!(
                    std::env::var("VIEW").as_deref(),
                    Ok("selector-small" | "model-short")
                ))
            || (scene == "effort-picker"
                && matches!(
                    std::env::var("VIEW").as_deref(),
                    Ok("effort-small" | "effort-light")
                )))
    {
        Popup::open_id(ui.ctx(), Popup::default_response_id(r));
    }
    // A real pointer release makes Response::clicked read Context input.
    // Never query it inside data_mut, which holds the same non-reentrant lock.
    let clicked = r.clicked();
    let opening = clicked || Popup::is_id_open(ui.ctx(), Popup::default_response_id(r));
    if opening
        && ui.input(|i| {
            i.key_pressed(Key::Escape) && !i.events.iter().any(|e| matches!(e, Event::Ime(_)))
        })
    {
        ui.memory_mut(|m| m.request_focus(Id::new("draft")));
    }
    let rise = if opening && ui.style().animation_time > 0. {
        let now = ui.input(|i| i.time);
        let id = r.id.with("popup-rise");
        let start = ui.ctx().data_mut(|d| {
            if clicked {
                d.insert_temp(id, now);
            }
            *d.get_temp_mut_or_insert_with(id, || now)
        });
        let t = ((now - start) as f32 / 0.175).clamp(0., 1.);
        if t < 1. {
            ui.ctx().request_repaint();
        }
        (1. - t).powi(3) * if scene == "effort-picker" { 7. } else { 14. }
    } else {
        0.
    };
    let mut anchor = r.rect.translate(vec2(0., rise));
    let align = if scene == "model-picker" {
        let (x, _) = provider_anchor(ui.ctx().content_rect(), r.rect.center().x, w - 20.);
        anchor.set_left(x);
        anchor.set_right(x + w);
        eframe::emath::RectAlign::TOP_START
    } else {
        eframe::emath::RectAlign::TOP_END
    };
    let bg = ui.visuals().panel_fill.lerp_to_gamma(color(ui, 1), 0.04);
    Popup::menu(r)
        .layout(Layout::top_down(Align::Min))
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .width(w)
        .anchor(anchor)
        .align(align)
        .align_alternatives(&[])
        .gap(7.)
        .frame(
            Frame::popup(ui.style())
                .fill(bg)
                .corner_radius(7)
                .inner_margin(Margin::symmetric(
                    10,
                    if scene == "effort-picker" { 7 } else { 10 },
                ))
                .stroke(Stroke::new(1.0_f32, bg.lerp_to_gamma(accent(ui), 0.46))),
        )
}
fn heading(ui: &mut Ui, title: &str, tint: Color32) {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(4., 14.), Sense::hover());
        ui.painter().rect_filled(r, 0, tint);
        ui.label(RichText::new(title).strong().color(tint));
    });
    ui.add_space(2.);
}

impl App {
    pub(super) fn access_button(&mut self, ui: &mut Ui, compact: bool) {
        let name = text(self.chat.access.label());
        let tint = match self.chat.access {
            Access::ReadOnly => color(ui, 1),
            Access::Workspace => accent(ui),
            Access::Full => color(ui, 5),
        };
        let trigger = launch(
            ui,
            if compact { "" } else { name },
            Mark::Art(Art::Shield),
            tint,
            self.chat.access == Access::Full,
            174.,
        )
        .on_hover_text(format!("{} · {name}", text("沙箱权限")));
        menu(ui, &trigger, 224., "access-picker").show(|ui| {
            ui.set_width(206.);
            heading(ui, text("沙箱权限"), accent(ui));
            for (value, level) in [
                (Access::ReadOnly, 1),
                (Access::Workspace, 2),
                (Access::Full, 5),
            ] {
                if row(
                    ui,
                    text(value.label()),
                    Mark::Art(Art::Shield),
                    color(ui, level),
                    self.chat.access == value,
                    "",
                )
                .clicked()
                {
                    self.choose_access(value);
                    if !self.chat.confirm_full_access {
                        ui.memory_mut(|m| m.request_focus(Id::new("draft")));
                    }
                    ui.close();
                }
            }
        });
    }
}

const DIRECT: &str = "direct";
const AUTO: &str = "pool";
impl App {
    pub(super) fn route_dialog(&mut self, ctx: &Context) {
        let Some((source, pool, model)) = &self.picker.confirm else {
            return;
        };
        if *source != self.chat.active.id || !self.chat.adjustable() {
            self.picker.confirm = None;
            return;
        }
        let mut proceed = false;
        let mut cancel = false;
        let title = self
            .settings
            .scoped_model(model)
            .map(|(p, m)| format!("{}  /  {m}", p.name))
            .unwrap_or_else(|| {
                format!(
                    "{}  /  {}",
                    if *pool {
                        tr("聚合", "Aggregate")
                    } else {
                        "Codex"
                    },
                    if model.is_empty() {
                        text("默认模型")
                    } else {
                        model
                    }
                )
            });
        let modal=crate::app::overlay(ctx,Id::new("change-engine")).show(ctx,|ui|{
            ui.set_width(396.);
            heading(ui,tr("在分支中切换线路","Switch routes in a new branch"),accent(ui));
            ui.label(title);
            if self.chat.busy {
                ui.colored_label(ui.visuals().warn_fg_color, tr("原任务将在后台继续执行。","The original task keeps running in the background."));
            }
            ui.label(tr("原对话会保留。新分支继承历史和草稿，权限重置为只读。下次发送时，新供应商将收到对话上下文。","The original stays intact. The new branch keeps history and your draft, with read-only access. Your next message will share context with the selected provider."));
            ui.add_space(8.);
            ui.horizontal(|ui|{
                cancel=ui.pixel_button(text("取消")).clicked();
                proceed=primary(ui,tr("创建分支并切换","Branch and switch")).clicked();
            });
        });
        if proceed && let Some((_, pool, model)) = self.picker.confirm.take() {
            self.chat.fork_route(pool, model);
        } else if cancel || modal.should_close() {
            self.picker.confirm = None;
        }
    }

    pub(super) fn model_picker(&mut self, ui: &mut Ui, compact: bool) {
        let (source, title, provider) = if !self.chat.pool {
            (
                DIRECT,
                if self.chat.model.is_empty() {
                    text("默认模型")
                } else {
                    &self.chat.model
                },
                "Codex",
            )
        } else if let Some((p, alias)) = self.settings.scoped_model(&self.chat.model) {
            (p.id.as_str(), alias, p.name.as_str())
        } else {
            (
                AUTO,
                crate::config::split_model(&self.chat.model)
                    .map_or(self.chat.model.as_str(), |(_, alias)| alias),
                tr("自动路由", "Auto route"),
            )
        };
        let trigger = launch(
            ui,
            title,
            Mark::Art(Art::Chip),
            accent(ui),
            false,
            if compact { 185. } else { 237. },
        )
        .on_hover_text(format!("{provider}  /  {title}"));
        let open = Popup::is_id_open(ui.ctx(), Popup::default_response_id(&trigger));
        let changes = (open || trigger.clicked()) && self.providers_changed();
        if !open {
            if !trigger.clicked() && !cfg!(feature = "ui-smoke") {
                return;
            }
            self.picker.hovering = None;
            self.picker.cursor = None;
            self.picker.provider.clear();
            self.picker.search.clear();
        }
        if self.picker.provider.is_empty() {
            self.picker.provider = source.into();
            self.picker.entered = Some(Instant::now());
        }
        let width = (ui.ctx().content_rect().width() - 56.).min(534.);
        let (_, flip) = provider_anchor(ui.ctx().content_rect(), trigger.rect.center().x, width);
        // Size against the longest *available* list. Moving between providers,
        // searching, or scrolling cannot move the panel under the pointer.
        let mut rails = 1 + usize::from(!self.cache_models.is_empty());
        let mut longest = self.cache_models.len().max(self.chat.models.len() + 1);
        for p in self.settings.providers.iter().filter(|p| p.enabled) {
            let n = p.mappings().take(8).count();
            if n > 0 {
                rails += 1;
                longest = longest.max(n);
            }
        }
        let natural = (rails.max(longest).min(8) as f32 * 36. + 3.).clamp(80., 262.);
        let height =
            (trigger.rect.top() - ui.ctx().content_rect().top() - 134.).clamp(80., natural);
        let mut selection = None;
        let mut manage = false;
        menu(ui, &trigger, width + 20., "model-picker").show(|ui| {
            ui.set_width(width);
            let tint = accent(ui);
            let left = width * 0.365;
            let pad = 11.;
            let right = width - left - pad * 2.;
            let mid = ui.cursor().min.x + if flip { right } else { left } + pad;
            let top = ui.cursor().min.y;
            let rect = Rect::from_min_size(ui.cursor().min, vec2(width, height + 40.));
            ui.allocate_rect(rect, Sense::hover());
            ui.painter().vline(mid, top..=rect.bottom(), line(ui));
            let rail_x = if flip { mid + pad } else { rect.left() };
            let rail = Rect::from_min_size(pos2(rail_x, top), vec2(left, rect.height()));
            // A short model list must never move the parent cursor (and footer)
            // into the provider rail. Both children own independent clips.
            let mut hovering = false;
            {
                let ui =
                    &mut ui.new_child(UiBuilder::new().id_salt("provider-rail").max_rect(rail));
                ui.shrink_clip_rect(rail);
                ui.set_width(left);
                heading(ui, tr("供应商", "Providers"), tint);
                ui.add_space(5.);
                ScrollArea::vertical()
                    .id_salt("providers")
                    .max_height(height)
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 4.;
                        let mut option = |id: &str, name: &str, count: usize, art: Art| {
                            let selected = self.picker.provider == id;
                            let response = option_row(
                                ui,
                                name,
                                Mark::Art(art),
                                if selected { tint } else { color(ui, 1) },
                                selected,
                                &count.to_string(),
                                flip,
                            );
                            if id == source {
                                let rect = response.rect;
                                ui.painter().rect_filled(
                                    Rect::from_center_size(
                                        rect.left_center() + vec2(2., 0.),
                                        vec2(3., 16.),
                                    ),
                                    0,
                                    tint,
                                );
                            }
                            let dwell = if response.hovered() && !selected {
                                hovering = true;
                                let pending = &mut self.picker.hovering;
                                if pending.as_ref().map(|v| v.0) != Some(response.id) {
                                    *pending = Some((response.id, Instant::now()));
                                }
                                let elapsed = pending.as_ref().unwrap().1.elapsed();
                                let threshold = std::time::Duration::from_millis(95);
                                if elapsed < threshold {
                                    ui.ctx().request_repaint_after(threshold - elapsed);
                                }
                                elapsed >= threshold
                            } else {
                                false
                            };
                            if !selected && (response.clicked() || dwell || response.gained_focus())
                            {
                                self.picker.provider = id.into();
                                self.picker.entered = Some(Instant::now());
                                self.picker.search.clear();
                                self.picker.cursor = None;
                                ui.ctx().request_repaint();
                            }
                            response.on_hover_text(name);
                        };
                        option(DIRECT, "Codex", self.chat.models.len() + 1, Art::Bot);
                        if !self.cache_models.is_empty() {
                            option(
                                AUTO,
                                tr("自动路由", "Auto route"),
                                self.cache_models.len(),
                                Art::Network,
                            );
                        }
                        for p in self
                            .settings
                            .providers
                            .iter()
                            .filter(|p| p.enabled && uuid::Uuid::try_parse(&p.id).is_ok())
                        {
                            let count = p.mappings().count();
                            if count > 0 {
                                option(
                                    &p.id,
                                    &p.name,
                                    count,
                                    if p.id == source {
                                        Art::MintFolder
                                    } else {
                                        Art::Folder
                                    },
                                );
                            }
                        }
                    });
            }
            if !hovering {
                self.picker.hovering = None;
            }
            #[cfg(feature = "ui-smoke")]
            if std::env::var("VIEW").as_deref() == Ok("model-short")
                && ui.ctx().cumulative_frame_nr() > 40
            {
                self.picker.provider = self.settings.providers[1].id.clone();
            }
            let id = &self.picker.provider;
            let elapsed = self
                .picker
                .entered
                .map_or(1., |t| t.elapsed().as_secs_f32());
            let phase = if ui.style().animation_time == 0. {
                1.
            } else {
                ease((elapsed / 0.145).min(1.))
            };
            if phase < 1. {
                ui.ctx().request_repaint();
            }
            let motion = (1. - phase) * 7.;
            let model_x = if flip { rect.left() } else { mid + pad };
            let pane = Rect::from_min_size(pos2(model_x, top), vec2(right, rect.height()));
            {
                let ui = &mut ui.new_child(UiBuilder::new().id_salt("model-list").max_rect(pane));
                ui.shrink_clip_rect(pane);
                ui.set_width(right);
                let filter = ui
                    .horizontal(|ui| {
                        heading(ui, tr("模型", "Models"), color(ui, 1));
                        let edit = crate::widgets::TextEdit::singleline(&mut self.picker.search)
                            .hint_text(tr("搜索模型", "Filter models"))
                            .desired_width((ui.available_width() - 4.).max(1.))
                            .submit_on_enter(ui.ctx());
                        ui.add(edit)
                    })
                    .inner;
                if trigger.clicked() {
                    filter.request_focus();
                }
                let entered = filter.lost_focus()
                    && ui.input(|i| {
                        i.key_pressed(Key::Enter)
                            && !i.events.iter().any(|e| matches!(e, Event::Ime(_)))
                    });
                ui.add_space(5.);
                let provider = self.settings.providers.iter().find(|p| p.id == *id);
                let query = self.picker.search.trim().to_lowercase();
                let pool = id != DIRECT;
                let mut models: Vec<(&str, bool)> = if let Some(provider) = provider {
                    provider
                        .models
                        .iter()
                        .filter(|m| m.enabled)
                        .map(|m| (m.alias.trim(), m.preferred))
                        .collect()
                } else if pool {
                    self.cache_models
                        .iter()
                        .map(|m| (m.as_str(), false))
                        .collect()
                } else {
                    std::iter::once(("", false))
                        .chain(self.chat.models.iter().map(|m| (m.as_str(), false)))
                        .collect()
                };
                if !query.is_empty() {
                    models.retain(|(alias, _)| {
                        let name = if alias.is_empty() {
                            text("默认模型")
                        } else {
                            alias
                        };
                        name.to_lowercase().contains(&query)
                    });
                }
                if filter.changed() {
                    self.picker.cursor = (!query.is_empty()).then_some(0);
                }
                let mut stepped = false;
                if filter.has_focus() {
                    ui.input_mut(|input| {
                        if !input.events.iter().any(|e| matches!(e, Event::Ime(_))) {
                            if input.consume_key(Modifiers::NONE, Key::ArrowDown) {
                                self.picker.cursor = Some(self.picker.cursor.map_or(0, |i| i + 1));
                                stepped = true;
                            }
                            if input.consume_key(Modifiers::NONE, Key::ArrowUp) {
                                self.picker.cursor = Some(
                                    self.picker.cursor.unwrap_or(models.len()).saturating_sub(1),
                                );
                                stepped = true;
                            }
                        }
                    });
                }
                self.picker.cursor = models
                    .len()
                    .checked_sub(1)
                    .and_then(|last| self.picker.cursor.map(|i| i.min(last)));
                if entered && self.picker.cursor.is_none() {
                    filter.request_focus();
                }
                ui.set_opacity(0.78 + 0.22 * phase);
                ScrollArea::vertical()
                    .id_salt(("models", id, &query))
                    .max_height(height)
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 3.;
                        let mut any = false;
                        for (index, (alias, preferred)) in models.into_iter().enumerate() {
                            let name = if alias.is_empty() {
                                text("默认模型")
                            } else {
                                alias
                            };
                            any = true;
                            let checked = id == source
                                && (title == alias
                                    || alias.is_empty() && self.chat.model.is_empty());
                            let mark = if preferred {
                                Mark::Art(Art::Star)
                            } else {
                                Mark::Model
                            };
                            let response = ui
                                .horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 0.;
                                    if !flip {
                                        ui.add_space(motion);
                                    } else {
                                        ui.set_width((right - motion).max(1.));
                                    }
                                    row(
                                        ui,
                                        name,
                                        mark,
                                        if checked { tint } else { color(ui, 1) },
                                        checked,
                                        "",
                                    )
                                })
                                .inner;
                            let cursor = Some(index) == self.picker.cursor;
                            if cursor && filter.has_focus() {
                                ui.painter().rect_stroke(
                                    response.rect.shrink(0.5),
                                    3,
                                    Stroke::new(1_f32, color(ui, 1)),
                                    StrokeKind::Inside,
                                );
                                if stepped {
                                    response.scroll_to_me(None);
                                }
                            }
                            #[cfg(test)]
                            ui.data_mut(|d| {
                                d.insert_temp(
                                    Id::new(("test-model-row", alias)),
                                    response.rect.center(),
                                )
                            });
                            if response.on_hover_text(name).clicked() || (entered && cursor) {
                                let model = if provider.is_some() {
                                    format!("cpx-{id}/{alias}")
                                } else {
                                    alias.into()
                                };
                                selection = Some((pool, model));
                                ui.close();
                            }
                        }
                        if !any {
                            ui.weak(tr("没有匹配的模型", "No matching models"));
                        }
                    });
            }
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                if ui.pixel_button(text("管理供应商")).clicked() {
                    manage = true;
                    ui.close();
                }
                if changes {
                    ui.colored_label(
                        ui.visuals().warn_fg_color,
                        tr("仅显示已保存的供应商", "Showing saved providers"),
                    );
                } else if !self.chat.active.id.is_empty() && self.chat.pool != (id != DIRECT) {
                    ui.small(tr("跨线路将创建分支", "Switching routes creates a branch"));
                } else if id == AUTO {
                    ui.small(tr("遵循已保存的路由策略", "Uses saved routing policy"));
                } else if id != DIRECT {
                    ui.small(tr(
                        "仅使用所选供应商",
                        "Only the selected provider will be used",
                    ));
                }
            });
        });
        if manage {
            self.page = Page::Providers;
        }
        if let Some((pool, model)) = selection {
            self.select_model(pool, model);
            if self.picker.confirm.is_none() {
                ui.memory_mut(|m| m.request_focus(Id::new("draft")));
            }
        }
    }
}

#[cfg(test)]
mod placement {
    use super::*;
    // Opening by Popup::open_id bypasses the actual mouse release path.
    // Use a bounded worker so a regressed Context lock cannot hang the suite.
    #[test]
    fn composer_popups_open_on_mouse_release() {
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            let _entered = rt.enter();
            let ctx = Context::default();
            let settings = Settings::default();
            let mut app = App::new(&ctx, settings.clone(), Gateway::new(settings).unwrap());
            for (size, running, animated) in [
                (vec2(1000., 720.), false, true),
                (vec2(470., 510.), true, true),
                (vec2(870., 620.), true, false),
            ] {
                ctx.style_mut(|s| s.animation_time = if animated { 0.2 } else { 0. });
                app.chat.busy = running;
                if running {
                    app.chat.active.id = "chat".into();
                    app.chat.turn = "turn".into();
                }
                let mut frame = |events| {
                    let input = RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                        events,
                        ..Default::default()
                    };
                    let _ = ctx.run(input, |ctx| app.conversation(ctx));
                };
                for name in [
                    "access-picker",
                    "effort-picker",
                    "model-picker",
                    "workspace-picker",
                ] {
                    for _ in 0..3 {
                        frame(vec![]);
                    }
                    let (pos, popup) =
                        ctx.data(|d| d.get_temp::<(Pos2, Id)>(Id::new(name)).unwrap());
                    assert!(
                        ctx.content_rect().contains(pos),
                        "{name} {pos:?} @ {size:?}"
                    );
                    tx.send(name).unwrap();
                    let mut click = |pos| {
                        for pressed in [true, false] {
                            frame(vec![
                                Event::PointerMoved(pos),
                                Event::PointerButton {
                                    pos,
                                    button: PointerButton::Primary,
                                    pressed,
                                    modifiers: Modifiers::NONE,
                                },
                            ]);
                        }
                    };
                    click(pos);
                    assert!(Popup::is_id_open(&ctx, popup), "{name} @ {size:?}");
                    click(size.to_pos2() - vec2(2., 2.));
                    assert!(
                        !Popup::is_id_open(&ctx, popup),
                        "{name} didn't dismiss @ {size:?}"
                    );
                }
            }
        });
        let mut last = "init";
        loop {
            match rx.recv_timeout(std::time::Duration::from_secs(8)) {
                Ok(name) => last = name,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                Err(_) => panic!("composer stopped responding at {last}"),
            }
        }
        worker.join().unwrap();
    }

    #[tokio::test]
    async fn keyboard_filter_selects_and_returns_to_the_unchanged_draft() {
        let ctx = Context::default();
        let settings = Settings::default();
        let mut app = App::new(&ctx, settings.clone(), Gateway::new(settings).unwrap());
        app.chat.active.id = "demo".into();
        app.chat.draft = "work in progress".into();
        app.chat.models = vec!["a".into(), "blue".into(), "bluebird".into()];
        let frame = |app: &mut App, events| {
            let _ = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(790., 550.))),
                    events,
                    ..Default::default()
                },
                |ctx| app.conversation(ctx),
            );
        };
        let click = |app: &mut App, pos: Pos2| {
            for pressed in [true, false] {
                frame(
                    app,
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
            }
        };
        let press = |app: &mut App, key: Key| {
            for pressed in [true, false] {
                frame(
                    app,
                    vec![Event::Key {
                        key,
                        physical_key: None,
                        pressed,
                        repeat: false,
                        modifiers: Modifiers::NONE,
                    }],
                );
            }
        };
        let open = |app: &mut App| {
            for _ in 0..3 {
                frame(app, vec![]);
            }
            let (pos, id) =
                ctx.data(|d| d.get_temp::<(Pos2, Id)>(Id::new("model-picker")).unwrap());
            click(app, pos);
            frame(app, vec![]);
            assert!(Popup::is_id_open(&ctx, id));
            id
        };
        let check = |app: &App, id: Id, model: &str| {
            assert_eq!(app.chat.model, model);
            assert!(!Popup::is_id_open(&ctx, id));
            assert!(ctx.memory(|m| m.has_focus(Id::new("draft"))));
            assert_eq!(app.chat.draft, "work in progress");
        };
        let id = open(&mut app);
        frame(&mut app, vec![Event::Text("blue".into())]);
        assert_eq!(app.picker.search, "blue");
        press(&mut app, Key::ArrowDown);
        press(&mut app, Key::Enter);
        check(&app, id, "bluebird");

        // Escape and submitting a query with no results must not silently
        // revert a previous selection to the default model.
        let id = open(&mut app);
        frame(&mut app, vec![Event::Text("absent".into())]);
        press(&mut app, Key::Enter);
        assert!(Popup::is_id_open(&ctx, id));
        press(&mut app, Key::Escape);
        check(&app, id, "bluebird");

        let id = open(&mut app);
        for _ in 0..16 {
            frame(&mut app, vec![]);
        }
        let row = ctx.data(|d| {
            d.get_temp::<Pos2>(Id::new(("test-model-row", "a")))
                .unwrap()
        });
        click(&mut app, row);
        check(&app, id, "a");
        frame(&mut app, vec![Event::Text("!".into())]);
        assert!(app.chat.draft.contains('!'));

        ctx.memory_mut(|m| m.surrender_focus(Id::new("draft")));
        let gap = ctx.data(|d| {
            let x = |key| d.get_temp::<(Pos2, Id)>(Id::new(key)).unwrap().0;
            x("access-picker").lerp(x("model-picker"), 0.5)
        });
        click(&mut app, gap);
        assert!(ctx.memory(|m| m.has_focus(Id::new("draft"))));
    }

    #[test]
    fn providers_align_with_trigger_and_keep_models_onscreen() {
        for (w, x, expected) in [
            (1240., 900., true),
            (1240., 430., false),
            (790., 590., true),
        ] {
            let width = 534.;
            let (start, flip) =
                provider_anchor(Rect::from_min_size(Pos2::ZERO, vec2(w, 600.)), x, width);
            assert_eq!(flip, expected);
            let rail_center = start
                + 11.
                + if flip {
                    width * (1. - 0.365 / 2.)
                } else {
                    width * 0.365 / 2.
                };
            assert!((x - rail_center).abs() < 1.);
            assert!(start >= 8. && start + width + 22. <= w - 8.);
        }
    }
}
