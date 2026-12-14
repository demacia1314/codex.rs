//! Model-specific effort stops and service tiers share a single popover.
//! Only advertised protocol values ever enter the chat state.
use super::*;

fn effort_scale(ui: &mut Ui, levels: &[String], current: &str) -> Option<usize> {
    let last = levels.len().checked_sub(1)?;
    let slot = levels.iter().position(|s| s == current).unwrap_or(0);
    let mut index = slot;
    let width = ui.available_width();
    let pad = (width / (2. * levels.len() as f32)).min(37.);
    let stride = (width - pad * 2.) / last.max(1) as f32;
    let (rect, mut r) = ui.allocate_exact_size(vec2(width, 60.), Sense::click_and_drag());
    let from = rect.left() + pad;
    let at = |value: f32| pos2(from + stride * value, rect.top() + 18.);
    let mut held = None;
    if (r.is_pointer_button_down_on() || r.clicked() || r.drag_stopped())
        && let Some(pos) = r.interact_pointer_pos()
    {
        let v = ((pos.x - from) / stride).clamp(0., last as f32);
        index = v.round() as usize;
        if r.dragged() {
            held = Some(v);
        }
        r.request_focus();
    }
    if r.has_focus() {
        ui.input_mut(|i| {
            for key in [Key::ArrowLeft, Key::ArrowRight, Key::Home, Key::End] {
                if i.consume_key(Modifiers::NONE, key) {
                    index = match key {
                        Key::ArrowLeft => index.saturating_sub(1),
                        Key::ArrowRight => (index + 1).min(last),
                        Key::Home => 0,
                        _ => last,
                    };
                }
            }
        });
    }
    if index != slot {
        r.mark_changed();
    }
    r.widget_info(|| {
        WidgetInfo::slider(
            ui.is_enabled(),
            index as f64,
            format!(
                "{} · {}",
                text("推理强度"),
                slash::effort_name(&levels[index])
            ),
        )
    });
    let r = r.on_hover_cursor(CursorIcon::ResizeHorizontal);
    if let Some(pos) = r.hover_pos() {
        let hovered = ((pos.x - from) / stride).round().clamp(0., last as f32) as usize;
        r.clone()
            .on_hover_text(slash::effort_name(&levels[hovered]));
    }
    let tint = color(ui, rank(&levels[index]));
    let active = ease(ui.ctx().animate_bool(
        r.id.with("lit"),
        r.hovered() || r.dragged() || r.has_focus(),
    ));
    let duration = if held.is_some() {
        0.
    } else {
        ui.style().animation_time * 0.68
    };
    let v = ui.ctx().animate_value_with_time(
        r.id.with("position"),
        held.unwrap_or(index as f32),
        duration,
    );
    let pointer = at(held.unwrap_or(v));
    let p = ui.painter();
    let bg = ui.visuals().panel_fill;
    let track = Rect::from_two_pos(at(0.) - vec2(5., 5.), at(last as f32) + vec2(5., 5.));
    crate::widgets::panel(
        p,
        track.expand(2.),
        bg.lerp_to_gamma(tint, 0.06),
        Stroke::new(1.0_f32, bg.lerp_to_gamma(tint, 0.32 + active * 0.28)),
    );
    let blocks = (track.width() / 7.).round().max(1.) as usize;
    let pitch = track.width() / blocks as f32;
    for i in 0..blocks {
        let x = track.left() + (i as f32 + 0.5) * pitch;
        let base = if x <= pointer.x {
            tint.lerp_to_gamma(ink(ui), (1. - (pointer.x - x) / 46.).max(0.) * 0.34)
        } else {
            bg.lerp_to_gamma(tint, 0.16)
        };
        p.rect_filled(
            Rect::from_center_size(pos2(x, pointer.y), vec2(pitch - 1.5, 8.)),
            0,
            base,
        );
    }
    let font =
        FontId::proportional((TextStyle::Body.resolve(ui.style()).size - 2.).clamp(12., 15.));
    for (i, name) in levels.iter().enumerate() {
        let stop = at(i as f32);
        let selected = i == index;
        let col = if selected { tint } else { muted(ui) };
        p.rect_filled(
            Rect::from_center_size(stop, vec2(2., 14.)),
            0,
            if i <= index { tint } else { col },
        );
        let full = slash::effort_name(name);
        let room = (stride.min(2. * pad) - 3.).max(1.);
        let mut galley = p.layout_no_wrap(full.to_owned(), font.clone(), col);
        if galley.size().x > room {
            // Model-specific names must remain recognizable even on a dense scale.
            let short = match name.as_str() {
                "minimal" => tr("最低", "Min"),
                "medium" => tr("中", "Med"),
                "xhigh" => tr("极高", "X-high"),
                "persistent" => tr("持续", "Pers."),
                _ => full,
            };
            let mut job = text::LayoutJob::simple(short.to_owned(), font.clone(), col, room);
            job.wrap.max_rows = 1;
            job.wrap.break_anywhere = true;
            galley = p.layout_job(job);
        }
        let pos = stop + vec2(0., 26.);
        p.galley(pos - galley.size() * 0.5, galley, col);
    }
    // A pixel-cut thumb tracks the pointer directly and eases onto the selected stop on release.
    let size = 18. + 4. * active;
    p.rect_filled(
        Rect::from_center_size(pointer, Vec2::splat(size + 9.)),
        4,
        tint.gamma_multiply(0.09 + 0.09 * active),
    );
    crate::widgets::panel(
        p,
        Rect::from_center_size(pointer, Vec2::splat(size)),
        tint,
        Stroke::new(2.0_f32, bg),
    );
    p.rect_filled(Rect::from_center_size(pointer, Vec2::splat(7.)), 0, bg);
    (index != slot).then_some(index)
}

impl App {
    fn speed(&self) -> usize {
        for i in [1, 2] {
            if let Some(id) = self.chat.offered_tier(i == 2)
                && self.chat.tier.as_deref() == Some(id)
            {
                return i;
            }
        }
        0
    }

    pub(in crate::app) fn effort_button(&mut self, ui: &mut Ui, compact: bool) {
        let power = rank(&self.chat.effort);
        let speed = self.speed();
        let name = slash::effort_name(&self.chat.effort);
        let current = match speed {
            1 => format!("{name} · Fast"),
            2 => format!("{name} · Ultrafast"),
            _ => name.to_string(),
        };
        let mut tip = format!("{} · {current}", text("推理强度"));
        let acknowledged = [&self.chat.actual_effort, &self.chat.actual_tier]
            .into_iter()
            .filter(|v| !v.is_empty())
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(" · ");
        if !acknowledged.is_empty() {
            tip.push_str(&format!(
                "\n{} · {acknowledged}",
                tr("上次引擎确认", "Last acknowledged")
            ));
        }
        let r = launch(
            ui,
            if compact { "" } else { &current },
            if compact && speed > 0 {
                Mark::Bolt(speed == 2)
            } else {
                Mark::Power(power)
            },
            color(ui, power),
            power > 0,
            210.,
        )
        .on_hover_text(tip);
        let width = (ui.ctx().content_rect().width() - 60.).clamp(240., 366.);
        menu(ui, &r, width + 20., "effort-picker").show(|ui| {
            ui.set_width(width);
            self.effort_picker(ui);
        });
    }

    pub(in crate::app) fn effort_picker(&mut self, ui: &mut Ui) {
        let mut levels = self.chat.levels();
        levels.retain(|s| !s.is_empty());
        levels.sort_by_key(|s| match s.as_str() {
            "none" => 0,
            "minimal" => 1,
            "low" => 2,
            "medium" => 3,
            "high" => 4,
            "xhigh" => 5,
            "ultra" => 6,
            "max" => 7,
            "persistent" => 8,
            _ => 9,
        });
        levels.dedup();
        levels.insert(0, String::new());
        let power = rank(&self.chat.effort);
        ui.horizontal(|ui| {
            heading(ui, text("推理强度"), accent(ui));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(slash::effort_name(&self.chat.effort))
                        .strong()
                        .color(color(ui, power)),
                );
                let (r, _) = ui.allocate_exact_size(Vec2::splat(20.), Sense::hover());
                glyph(ui, r.center(), Mark::Power(power), color(ui, power), 0.);
            });
        });
        if levels.len() > 1 {
            if let Some(i) = effort_scale(ui, &levels, &self.chat.effort) {
                self.chat.effort = levels.swap_remove(i);
                self.chat.adjust_live();
                ui.ctx().request_repaint();
            }
        } else {
            ui.weak(tr(
                "当前模型未提供可调档位。",
                "No adjustable levels for this model.",
            ));
        }
        if self.chat.effort == "persistent" {
            ui.small(tr(
                "持续模式可能消耗更多用量。",
                "Persistent mode may increase usage.",
            ));
        }
        ui.separator();
        let choices = [
            true,
            self.chat.offered_tier(false).is_some(),
            self.chat.offered_tier(true).is_some(),
        ];
        let count = choices.iter().filter(|v| **v).count();
        if count == 1 {
            ui.small(tr(
                "当前账号或模型未提供 Fast。",
                "Fast is unavailable for this account or model.",
            ));
            return;
        }
        ui.add_space(3.);
        ui.horizontal_wrapped(|ui| {
            heading(ui, tr("响应速度", "Speed"), color(ui, 3));
            ui.weak(
                RichText::new(tr("加速可能增加用量", "Faster tiers may increase usage")).size(12.),
            );
        });
        let current = self.speed();
        ui.horizontal(|ui| {
            let gap = 5.;
            ui.spacing_mut().item_spacing.x = gap;
            let width = (ui.available_width() + gap) / count as f32 - gap;
            for (i, name) in [tr("标准", "Standard"), "Fast", "Ultrafast"]
                .into_iter()
                .enumerate()
            {
                if !choices[i] {
                    continue;
                }
                let selected = current == i;
                let tint = color(ui, [1, 3, 4][i]);
                let (rect, r) = ui.allocate_exact_size(vec2(width, 36.), Sense::click());
                let hover = ease(
                    ui.ctx()
                        .animate_bool(r.id.with("over"), r.hovered() || r.has_focus()),
                );
                let on = ease(ui.ctx().animate_bool(r.id.with("on"), selected));
                let bg = ui.visuals().panel_fill;
                crate::widgets::panel(
                    ui.painter(),
                    rect,
                    bg.lerp_to_gamma(tint, 0.035 + 0.13 * on + 0.06 * hover),
                    Stroke::new(
                        1.0_f32,
                        bg.lerp_to_gamma(tint, 0.21 + 0.55 * on + 0.22 * hover),
                    ),
                );
                let text = ui.painter().layout_no_wrap(
                    name.to_string(),
                    FontId::proportional(14.),
                    if selected { tint } else { ink(ui) },
                );
                let space = if i == 2 { 28. } else { 24. };
                let show_icon = text.size().x + space + 7. < width;
                let center = rect.center() + vec2(if show_icon { space / 2. } else { 0. }, 0.);
                if show_icon {
                    glyph(
                        ui,
                        center - vec2(text.size().x / 2. + space / 2. + 1., 0.),
                        if i == 0 {
                            Mark::Art(Art::Clock)
                        } else {
                            Mark::Bolt(i == 2)
                        },
                        tint,
                        hover,
                    );
                }
                ui.painter().galley(center - text.size() * 0.5, text, tint);
                r.widget_info(|| {
                    WidgetInfo::selected(
                        WidgetType::SelectableLabel,
                        ui.is_enabled(),
                        selected,
                        name,
                    )
                });
                if r.on_hover_cursor(CursorIcon::PointingHand).clicked() && !selected {
                    self.chat.tier = if i == 0 {
                        Some("default".to_owned())
                    } else {
                        self.chat.offered_tier(i == 2).map(str::to_owned)
                    };
                    self.chat.adjust_live();
                    ui.ctx().request_repaint();
                }
            }
        });
    }
}

#[test]
fn dragging_snaps_to_available_model_levels_and_keyboard_steps_work() {
    let ctx = Context::default();
    fonts(&ctx);
    let levels = ["", "low", "high", "max"].map(String::from);
    let mut selected = 0;
    let mut frame = |events: Vec<Event>| {
        let _ = ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400., 100.))),
                events,
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    ui.set_width(366.);
                    if let Some(i) = effort_scale(ui, &levels, &levels[selected]) {
                        selected = i;
                    }
                });
            },
        );
        selected
    };
    frame(vec![]);
    let press = |x, pressed| Event::PointerButton {
        pos: pos2(x, 25.),
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    assert_eq!(
        frame(vec![Event::PointerMoved(pos2(46., 25.)), press(46., true)]),
        0
    );
    assert_eq!(frame(vec![Event::PointerMoved(pos2(237., 25.))]), 2);
    assert_eq!(
        frame(vec![
            Event::PointerMoved(pos2(390., 25.)),
            press(390., false)
        ]),
        3
    );
    assert_eq!(
        frame(vec![Event::Key {
            key: Key::ArrowLeft,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE
        }]),
        2
    );
}
