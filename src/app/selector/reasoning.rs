//! Model-specific effort stops and service tiers share a single popover.
//! Only advertised protocol values ever enter the chat state.
use super::*;

// Positions are in model stops. Follow the pointer synchronously. Only a click,
// key press or release runs the short, critically damped return to a stop.
#[derive(Clone, Copy)]
struct Detent {
    from: f32,
    target: usize,
    start: f64,
    held: Option<usize>,
    grab: f32,
    pulse: f64,
}

impl Detent {
    fn new(slot: usize) -> Self {
        Self {
            from: slot as f32,
            target: slot,
            start: 0.,
            held: None,
            grab: 0.,
            pulse: f64::NEG_INFINITY,
        }
    }

    fn sample(&self, now: f64, motion: bool) -> f32 {
        let end = self.target as f32;
        if self.held.is_some() {
            return self.from;
        }
        if !motion || self.from == end {
            return end;
        }
        let t = ((now - self.start).max(0.) as f32) * 52.;
        if t >= 9. {
            end
        } else {
            end + (self.from - end) * (1. + t) * (-t).exp()
        }
    }

    fn settle(&mut self, slot: usize, now: f64, motion: bool) {
        if self.held.is_some() || slot != self.target {
            self.from = self.sample(now, motion);
            self.held = None;
            self.target = slot;
            self.start = now;
            self.grab = 0.;
        }
    }

    fn drag(&mut self, raw: f32, stride: f32, last: usize, now: f64) -> usize {
        let pos = (raw - self.grab).clamp(0., last as f32);
        // Keep about 2.5 points of hysteresis on either side of the midpoint.
        // A quick swipe can skip arbitrary stops without accumulating lag.
        let nearest = pos.round() as usize;
        let slot = match self.held {
            Some(old) if (pos - old as f32).abs() <= 0.5 + (2.5 / stride).min(0.085) => old,
            _ => nearest,
        };
        if self.held.unwrap_or(self.target) != slot {
            self.pulse = now;
        }
        self.held = Some(slot);
        // A monotonic soft detent, with no delay or overshoot at the ends.
        let u = pos.fract();
        self.from = pos + 0.42 * (ease(u) - u);
        slot
    }
}

fn effort_scale(ui: &mut Ui, levels: &[String], current: &str) -> Option<usize> {
    let last = levels.len().checked_sub(1)?;
    let slot = levels.iter().position(|s| s == current).unwrap_or(0);
    let width = ui.available_width();
    let pad = (width / (2. * levels.len() as f32)).min(37.);
    let stride = ((width - pad * 2.) / last.max(1) as f32).max(1.);
    let (rect, mut r) = ui.allocate_exact_size(vec2(width, 44.), Sense::click_and_drag());
    let from = rect.left() + pad;
    let at = |value: f32| pos2(from + stride * value, rect.top() + 13.);
    let id = r.id.with(("detent", levels));
    let mut slider = ui
        .data(|d| d.get_temp::<Detent>(id))
        .unwrap_or_else(|| Detent::new(slot));
    let (now, origin, focused) = ui.input(|i| (i.time, i.pointer.press_origin(), i.focused));
    let motion = ui.style().animation_time > 0.;
    let release = r.clicked_by(PointerButton::Primary) || r.drag_stopped_by(PointerButton::Primary);
    let pressed = r.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_down());
    let mut index = slot;
    if ui.is_enabled()
        && focused
        && (pressed || release)
        && let Some(pos) = r
            .interact_pointer_pos()
            .or_else(|| ui.input(|i| i.pointer.interact_pos()))
    {
        if slider.held.is_none() {
            let origin = origin.unwrap_or(pos);
            let thumb = at(slider.sample(now, motion));
            let offset = origin - thumb;
            if offset.x.abs() <= 8. && offset.y.abs() <= 10. {
                slider.grab = offset.x / stride;
            }
            r.request_focus();
        }
        index = slider.drag((pos.x - from) / stride, stride, last, now);
        if release {
            slider.settle(index, now, motion);
        }
    } else {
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
        slider.settle(index, now, motion);
    }
    let changed = index != slot && slider.held.is_none();
    if changed {
        r.mark_changed();
    }
    let value = slider.sample(now, motion).clamp(0., last as f32);
    let pulse = if motion {
        (1. - (now - slider.pulse) as f32 / 0.115).clamp(0., 1.)
    } else {
        0.
    };
    if motion && (pulse > 0. || (slider.held.is_none() && value != index as f32)) {
        ui.ctx().request_repaint();
    }
    ui.data_mut(|d| d.insert_temp(id, slider));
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
        if slider.held.is_none() {
            let name = slash::effort_name(&levels[hovered]);
            let tip = if levels[hovered] == "persistent" {
                format!(
                    "{name} · {}",
                    tr(
                        "持续模式可能消耗更多用量",
                        "Persistent mode may increase usage"
                    )
                )
            } else {
                name.to_string()
            };
            r.clone().on_hover_text(tip);
        }
    }
    let pointer = at(value);
    let tone = |i: usize| color(ui, rank(&levels[i]));
    let tint = tone(value.floor() as usize)
        .lerp_to_gamma(tone(value.ceil() as usize), ease(value.fract()));
    let active = ease(ui.ctx().animate_bool(
        r.id.with("lit"),
        r.hovered() || r.dragged() || r.has_focus(),
    ));
    let grip = ease(ui.ctx().animate_bool_with_time(
        r.id.with("held"),
        slider.held.is_some(),
        ui.style().animation_time * 0.45,
    ));
    let p = ui.painter();
    let bg = ui.visuals().panel_fill;
    let track = Rect::from_two_pos(at(0.) - vec2(4., 3.5), at(last as f32) + vec2(4., 3.5));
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
            Rect::from_center_size(pos2(x, pointer.y), vec2(pitch - 1., 5.)),
            0,
            base,
        );
    }
    let font =
        FontId::proportional((TextStyle::Body.resolve(ui.style()).size - 2.).clamp(12., 13.));
    for (i, name) in levels.iter().enumerate() {
        let stop = at(i as f32);
        let selected = i == index;
        let col = if selected { tone(index) } else { muted(ui) };
        p.rect_filled(
            Rect::from_center_size(stop, vec2(1.5, if selected { 12. } else { 9. })),
            0,
            if i as f32 <= value { tint } else { col },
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
        let pos = stop + vec2(0., 19. - if selected { grip + 0.8 * pulse } else { 0. });
        p.galley(pos - galley.size() * 0.5, galley, col);
    }
    // A pixel-cut thumb tracks the pointer directly and eases onto the selected stop on release.
    let size = 14. + 2. * active + 2. * grip;
    p.rect_filled(
        Rect::from_center_size(pointer, Vec2::splat(size + 6. + pulse * 4.)),
        4,
        tint.gamma_multiply(0.07 + 0.06 * active + 0.08 * pulse),
    );
    crate::widgets::panel(
        p,
        Rect::from_center_size(pointer, Vec2::splat(size)),
        tint,
        Stroke::new(2.0_f32, bg),
    );
    p.rect_filled(Rect::from_center_size(pointer, Vec2::splat(5.)), 0, bg);
    changed.then_some(index)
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
        let previous = ui.spacing().item_spacing.y;
        ui.spacing_mut().item_spacing.y = 4.;
        self.speed_row(ui);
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
        ui.spacing_mut().item_spacing.y = previous;
    }

    fn speed_row(&mut self, ui: &mut Ui) {
        let current = self.speed();
        let fast = self.chat.offered_tier(false).is_some();
        let ultra = self.chat.offered_tier(true).is_some();
        let count = if fast && ultra { 3. } else { 2. };
        let (bar, row) = ui.allocate_exact_size(vec2(ui.available_width(), 28.), Sense::hover());
        let width = ((bar.width() - 68.) / count).clamp(0., 92.);
        let left = bar.right() - count * width;
        let room = left - bar.left();
        let title = if room > 133. {
            text("推理强度")
        } else {
            tr("推理", "Effort")
        };
        let p = ui.painter();
        let font = FontId::proportional(13.);
        let label = p.layout_no_wrap(title.to_owned(), font.clone(), ink(ui));
        if room >= label.size().x + 8. {
            p.rect_filled(
                Rect::from_center_size(bar.left_center() + vec2(2., 0.), vec2(3., 13.)),
                0,
                accent(ui),
            );
            p.galley(
                bar.left_center() + vec2(10., -label.size().y * 0.5),
                label,
                ink(ui),
            );
        }
        let mut x = left;
        for (i, name) in [tr("标准", "Standard"), "Fast", "Ultrafast"]
            .into_iter()
            .enumerate()
        {
            if (i == 2 && !ultra) || (i == 1 && !fast && ultra) {
                continue;
            }
            let hit = Rect::from_min_size(pos2(x, bar.top()), vec2(width, bar.height()));
            x += width;
            let available = i == 0 || fast || ultra;
            let r = ui.interact(
                hit,
                row.id.with(i),
                if available {
                    Sense::click()
                } else {
                    Sense::hover()
                },
            );
            let selected = i == current;
            let over = available && (r.hovered() || r.has_focus());
            let hover = ease(ui.ctx().animate_bool(r.id.with("over"), over));
            let on = ease(ui.ctx().animate_bool(r.id.with("on"), selected));
            let down = ui.ctx().animate_bool_with_time(
                r.id.with("down"),
                available && r.is_pointer_button_down_on(),
                ui.style().animation_time * 0.35,
            );
            let rect = hit.shrink2(vec2(1.5, 1.)).shrink(down);
            let bg = ui.visuals().panel_fill;
            let tint = if available {
                color(ui, [1, 3, 4][i])
            } else {
                muted(ui)
            };
            crate::widgets::panel(
                ui.painter(),
                rect,
                bg.lerp_to_gamma(tint, 0.04 + on * 0.1 + hover * 0.06),
                Stroke::new(
                    1_f32,
                    bg.lerp_to_gamma(tint, 0.2 + on * 0.55 + hover * 0.23),
                ),
            );
            let color = if selected {
                tint
            } else if available {
                ink(ui)
            } else {
                muted(ui)
            };
            let name_galley = ui
                .painter()
                .layout_no_wrap(name.to_owned(), font.clone(), color);
            let space = if i == 2 { 24. } else { 19. };
            let icon = space + name_galley.size().x + 9. <= rect.width();
            let text_only = name_galley.size().x + 6. <= rect.width();
            let center = rect.center();
            if icon || !text_only {
                let at = center - vec2(if icon { name_galley.size().x * 0.5 } else { 0. }, 0.);
                if i == 0 {
                    pixel::paint(ui, Art::Clock, at, 15., hover);
                } else {
                    glyph(ui, at, Mark::Bolt(i == 2), tint, hover * 0.5);
                }
            }
            if text_only {
                let at = center + vec2(if icon { space * 0.5 } else { 0. }, 0.);
                ui.painter()
                    .galley(at - name_galley.size() * 0.5, name_galley, color);
            }
            r.widget_info(|| {
                WidgetInfo::selected(
                    WidgetType::SelectableLabel,
                    ui.is_enabled() && available,
                    selected,
                    name,
                )
            });
            let tip = if !available {
                tr(
                    "当前账号或模型未提供 Fast。",
                    "Fast is unavailable for this account or model.",
                )
                .to_string()
            } else if i == 0 {
                name.to_string()
            } else {
                format!(
                    "{name} · {}",
                    tr("加速可能增加用量", "Faster tiers may increase usage")
                )
            };
            if r.on_hover_text(tip)
                .on_hover_cursor(if available {
                    CursorIcon::PointingHand
                } else {
                    CursorIcon::NotAllowed
                })
                .clicked()
                && available
                && !selected
            {
                self.chat.tier = if i == 0 {
                    Some("default".to_owned())
                } else {
                    self.chat.offered_tier(i == 2).map(str::to_owned)
                };
                self.chat.adjust_live();
                ui.ctx().request_repaint();
            }
        }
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
    assert_eq!(frame(vec![Event::PointerMoved(pos2(237., 25.))]), 0);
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

#[test]
fn detents_ignore_jitter_but_follow_fast_reversals_and_clamp() {
    let mut s = Detent::new(2);
    for x in [2., 2.49, 2.51, 2.5, 2.54] {
        assert_eq!(s.drag(x, 45., 7, 1.), 2);
    }
    for x in [2.57, 2.49, 2.48] {
        assert_eq!(s.drag(x, 45., 7, 1.), 3);
    }
    assert_eq!(s.drag(2.43, 45., 7, 1.), 2);
    assert_eq!(s.drag(25., 45., 7, 1.), 7);
    assert_eq!(s.sample(1., true), 7.);
    assert_eq!(s.drag(-25., 45., 7, 1.), 0);
    assert_eq!(s.sample(1., true), 0.);
    let mut previous = 0.;
    for i in 1..=700 {
        let raw = i as f32 * 0.01;
        s.drag(raw, 45., 7, 1.);
        let current = s.sample(1., true);
        assert!(current > previous && (current - raw).abs() * 45. < 2.);
        previous = current;
    }
}

#[test]
fn release_is_monotonic_frame_independent_and_interruptible() {
    for hz in [30, 60, 90, 120, 144, 240] {
        let mut s = Detent::new(1);
        let slot = s.drag(2.59, 45., 7, 0.);
        let mut prev = s.sample(0., true);
        s.settle(slot, 0., true);
        assert_eq!(s.sample(0., false), 3.);
        assert_eq!(s.sample(0., true), prev);
        for frame in 1..=hz / 5 + 1 {
            let now = frame as f64 / hz as f64;
            let next = s.sample(now, true);
            assert!(next >= prev && next <= 3.);
            prev = next;
        }
        assert_eq!(prev, 3.);
        let current = s.sample(0.02, true);
        s.settle(1, 0.02, true);
        assert!((s.sample(0.02, true) - current).abs() < 0.0001);
        assert_eq!(s.sample(0.22, true), 1.);
    }
}

#[tokio::test]
async fn compact_picker_keeps_height_for_dense_levels_and_three_speeds() {
    let ctx = Context::default();
    let settings = Settings::default();
    let mut app = App::new(&ctx, settings.clone(), Gateway::new(settings).unwrap());
    app.chat.model = "fixture".into();
    app.chat.efforts.insert(
        "fixture".into(),
        [
            "low",
            "medium",
            "high",
            "xhigh",
            "ultra",
            "max",
            "persistent",
        ]
        .map(String::from)
        .to_vec(),
    );
    app.chat.fast_tiers.insert("fixture".into(), "fast".into());
    app.chat
        .ultra_tiers
        .insert("fixture".into(), "ultra".into());
    for width in [240., 292., 366.] {
        for effort in ["high", "persistent"] {
            app.chat.effort = effort.into();
            let _ = ctx.run(RawInput::default(), |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    let rect = ui
                        .scope(|ui| {
                            ui.set_width(width);
                            app.effort_picker(ui)
                        })
                        .response
                        .rect;
                    assert!(
                        rect.height() <= 78. && rect.width() <= width + 0.5,
                        "{rect:?}"
                    );
                });
            });
        }
    }
}
