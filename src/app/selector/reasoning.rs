//! Model-specific effort stops and service tiers share a single popover.
//! Only advertised protocol values ever enter the chat state.
use super::*;
use crate::widgets::Notch;
use eframe::egui::emath::GuiRounding;

// Each protocol level has a stable identity regardless of which other stops
// the model advertises. The shape carries the same information without color.
const LEVELS: [&str; 10] = [
    "",
    "none",
    "minimal",
    "low",
    "medium",
    "high",
    "xhigh",
    "ultra",
    "max",
    "persistent",
];
const SIGNS: [[u8; 7]; 10] = [
    [28, 34, 65, 127, 65, 65, 65], // automatic
    [0, 0, 62, 62, 62, 0, 0],      // off
    [0, 0, 8, 28, 8, 0, 0],        // minimal
    [0, 6, 6, 54, 54, 54, 0],      // low
    [0, 3, 3, 27, 27, 123, 123],
    [1, 1, 5, 5, 21, 21, 85],
    [8, 28, 54, 99, 8, 28, 54],   // double chevron
    [8, 28, 62, 119, 34, 42, 8],  // rocket
    [8, 73, 107, 127, 62, 0, 62], // crown
    [0, 34, 85, 73, 85, 34, 0],   // infinity
];

fn rank(name: &str) -> usize {
    LEVELS.iter().position(|level| *level == name).unwrap_or(0)
}

fn tone(ui: &Ui, level: usize) -> Color32 {
    let [r, g, b] = [
        [158, 189, 230],
        [179, 179, 187],
        [126, 228, 221],
        [82, 192, 255],
        [67, 229, 142],
        [255, 192, 64],
        [196, 143, 255],
        [255, 143, 84],
        [255, 101, 145],
        [139, 149, 255],
    ][level];
    let color = Color32::from_rgb(r, g, b);
    if ui.visuals().dark_mode {
        color
    } else {
        color.lerp_to_gamma(Color32::BLACK, 0.46)
    }
}

fn sprite(p: &Painter, at: Pos2, bits: &[u8; 7], pitch: f32, tint: Color32) {
    let mut mesh = Mesh::default();
    let ppp = p.pixels_per_point();
    let pitch = pitch.max(1. / ppp);
    for (y, mask) in bits.iter().enumerate() {
        let mut x = 0;
        while x < 7 {
            if mask & (64 >> x) == 0 {
                x += 1;
                continue;
            }
            let start = x;
            while x < 7 && mask & (64 >> x) != 0 {
                x += 1;
            }
            let pos = at + vec2(start as f32 - 3.5, y as f32 - 3.5) * pitch;
            let run = Rect::from_min_size(pos, vec2((x - start) as f32 * pitch, pitch));
            mesh.add_colored_rect(run.round_to_pixels(ppp), tint);
        }
    }
    p.add(mesh);
}

pub(super) fn badge(ui: &Ui, at: Pos2, level: usize, boost: u8, tint: Color32, energy: f32) {
    let center = at - vec2(if boost > 0 { 4. } else { 0. }, (energy * 2.).round());
    let pitch = if boost > 0 { 1.5 } else { 2. };
    sprite(ui.painter(), center, &SIGNS[level], pitch, tint);
    if boost > 0 {
        let bolt = if boost == 2 {
            [9, 18, 36, 54, 18, 36, 72]
        } else {
            [12, 24, 48, 60, 12, 24, 16]
        };
        sprite(ui.painter(), at + vec2(6., 0.), &bolt, 1.5, color(ui, 3));
    }
}

// One bounded pass of light on a change or deliberate hover. No timer,
// steady-state animation, delayed queue or replay on the first paint.
fn charge(ui: &Ui, id: Id, mode: (usize, u8), hover: bool) -> f32 {
    let motion = ui.style().animation_time > 0.;
    let now = ui.input(|i| i.time);
    let phase = ui.data_mut(|d| {
        let state =
            d.get_temp_mut_or_insert_with(id.with("charge"), || (mode, hover, f64::NEG_INFINITY));
        if !motion {
            state.2 = f64::NEG_INFINITY;
        } else if state.0 != mode || (!state.1 && hover) {
            state.2 = now;
        }
        state.0 = mode;
        state.1 = hover;
        ((now - state.2) / 0.34).clamp(0., 1.) as f32
    });
    if phase < 1. {
        ui.ctx().request_repaint();
    }
    phase
}

fn sweep(p: &Painter, strip: Rect, tint: Color32, phase: f32) {
    if phase >= 1. || strip.width() < 12. {
        return;
    }
    let x = strip.left() + ease(phase) * (strip.width() + 23.);
    for i in 0..5 {
        let segment = Rect::from_min_size(
            pos2(x - 5. * i as f32, strip.top()),
            vec2(4., strip.height()),
        )
        .intersect(strip);
        if segment.is_positive() {
            p.rect_filled(
                segment.round_to_pixels(p.pixels_per_point()),
                0,
                tint.gamma_multiply(1. - 0.18 * i as f32),
            );
        }
    }
}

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
    pulse_slot: usize,
    pressure: f32,
    engaged: Option<usize>,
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
            pulse_slot: slot,
            pressure: 0.,
            engaged: Some(slot),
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
            if self.engaged != Some(slot) {
                self.pulse = now;
                self.pulse_slot = slot;
            }
            self.pressure = 0.;
            self.engaged = Some(slot);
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
        let notch = Notch::at(pos, stride);
        // A fast pointer can cross a tick between two frames. A short
        // reversal inside the same notch must not fire a second pulse.
        let crossed = (self.from - nearest as f32) * (pos - nearest as f32) < 0.;
        if self.engaged != Some(nearest) && (notch.seated || crossed) {
            self.engaged = Some(nearest);
            self.pulse_slot = nearest;
            self.pulse = now;
        } else if self.engaged != Some(nearest) || notch.clear {
            self.engaged = None;
        }
        self.held = Some(slot);
        self.from = notch.position;
        self.pressure = notch.pressure;
        slot
    }
}

// winit 0.30 maps both Grab and Grabbing to IDC_SIZEALL (four arrows)
// on Windows. Use the native hand there and show the press on the grip.
fn effort_cursor(held: bool) -> CursorIcon {
    if cfg!(windows) {
        CursorIcon::PointingHand
    } else if held {
        CursorIcon::Grabbing
    } else {
        CursorIcon::Grab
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
            if offset.x.abs() < (0.5 * stride).min(14.) && offset.y.abs() <= 13. {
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
    let wave = if motion {
        ((now - slider.pulse) as f32 / 0.235).clamp(0., 1.)
    } else {
        1.
    };
    let pulse = if motion {
        (1. - (now - slider.pulse) as f32 / 0.115).clamp(0., 1.)
    } else {
        0.
    };
    if motion && (wave < 1. || (slider.held.is_none() && value != index as f32)) {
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
    // Hover alone drops out when a drag crosses the widget boundary.
    // Hold the hand until release, including the initial press frame.
    let held = slider.held.is_some();
    if held || r.hovered() || (release && r.contains_pointer()) {
        ui.ctx().set_cursor_icon(effort_cursor(held));
    }
    let hovered = r
        .hover_pos()
        .filter(|_| !held)
        .map(|pos| ((pos.x - from) / stride).round().clamp(0., last as f32) as usize);
    if let Some(hovered) = hovered {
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
    let pointer = at(value).round_to_pixels(ui.painter().pixels_per_point());
    let tone = |i: usize| tone(ui, rank(&levels[i]));
    let tint = tone(value.floor() as usize)
        .lerp_to_gamma(tone(value.ceil() as usize), ease(value.fract()));
    let active = ease(ui.ctx().animate_bool(
        r.id.with("lit"),
        r.hovered() || r.dragged() || r.has_focus(),
    ));
    let grip = ease(ui.ctx().animate_bool_with_time(
        r.id.with("held"),
        held,
        ui.style().animation_time * 0.4,
    ));
    let p = ui.painter();
    let bg = ui.visuals().panel_fill;
    // Fill a recessed 16 pt rail with 12 pt cells. Rounded physical edges
    // and a single mesh keep the separators crisp at fractional DPI.
    let ppp = p.pixels_per_point();
    let track = Rect::from_two_pos(at(0.) - vec2(6., 6.), at(last as f32) + vec2(6., 6.));
    let bed = bg.lerp_to_gamma(tint, 0.08);
    crate::widgets::panel(
        p,
        track.expand(2.),
        bed,
        Stroke::new(1.0_f32, bg.lerp_to_gamma(tint, 0.34 + active * 0.24)),
    );
    let blocks = (track.width() / 8.).round().max(1.) as usize;
    let pitch = track.width() / blocks as f32;
    let mut rail = Mesh::default();
    let rim = bg.lerp_to_gamma(tint, 0.21);
    for i in 0..blocks {
        let left = track.left() + i as f32 * pitch;
        let cell = Rect::from_min_size(
            pos2(left + 0.5, track.top()),
            vec2(pitch - 1., track.height()),
        )
        .round_to_pixels(ppp);
        let lit = cell.center().x <= pointer.x;
        let face = if lit {
            let shine = (1. - (pointer.x - cell.center().x) / 48.).max(0.);
            tint.lerp_to_gamma(Color32::WHITE, shine * (0.13 + grip * 0.10))
        } else {
            rim
        };
        // A short wave travels out from the actual crossed tick, leaving
        // the grip, stops, and hit geometry untouched.
        let crest = if wave < 1. {
            let distance = (cell.center().x - at(slider.pulse_slot as f32).x).abs();
            let reach = (stride * 1.5).clamp(32., 80.);
            let envelope = (1. - (distance - reach * ease(wave)).abs() / 15.).max(0.);
            envelope * (1. - wave) * 0.75
        } else {
            0.
        };
        let flash = if lit { Color32::WHITE } else { tint };
        let face = face.lerp_to_gamma(flash, crest);
        rail.add_colored_rect(cell, face);
        if lit {
            let mut bevel = cell;
            bevel.set_height(2.);
            rail.add_colored_rect(bevel, face.lerp_to_gamma(Color32::WHITE, 0.3));
            rail.add_colored_rect(
                bevel.translate(vec2(0., cell.height() - 2.)),
                face.lerp_to_gamma(Color32::BLACK, 0.2),
            );
        }
    }
    p.add(rail);
    let room = (stride.min(2. * pad) - 2.).max(1.);
    let font = FontId::proportional(
        (TextStyle::Body.resolve(ui.style()).size - 2.)
            .clamp(12., 13.)
            .min((room / 2.).max(11.)),
    );
    for (i, name) in levels.iter().enumerate() {
        let stop = at(i as f32);
        let selected = i == index;
        let preview = hovered == Some(i);
        let col = if selected {
            tone(index)
        } else if preview {
            ink(ui)
        } else {
            muted(ui).lerp_to_gamma(ink(ui), 0.28)
        };
        let notch = if preview || selected {
            tone(i)
        } else {
            bg.lerp_to_gamma(tone(i), 0.78)
        };
        for dy in [-7.5, 7.5] {
            let tick = Rect::from_center_size(
                stop + vec2(0., dy),
                vec2(if preview { 6. } else { 4. }, if preview { 5. } else { 3. }),
            );
            p.rect_filled(tick.round_to_pixels(ppp), 0, notch);
        }
        let full = slash::effort_name(name);
        let mut galley = p.layout_no_wrap(full.to_owned(), font.clone(), col);
        if galley.size().x > room {
            // Model-specific names must remain recognizable even on a dense scale.
            let short = match name.as_str() {
                "" if room < 24. => tr("自", "A"),
                "none" if room < 24. => tr("关", "–"),
                "minimal" if room < 24. => tr("微", "M−"),
                "low" if room < 24. => tr("低", "L"),
                "medium" if room < 24. => tr("中", "M"),
                "high" if room < 24. => tr("高", "H"),
                "xhigh" if room < 24. => tr("极", "X"),
                "max" if room < 24. => tr("满", "M+"),
                "minimal" => tr("最低", "Min"),
                "medium" => tr("中", "Med"),
                "xhigh" if room < 38. => tr("极高", "XH"),
                "xhigh" => tr("极高", "X-high"),
                "high" => tr("高", "Hi"),
                "ultra" => tr("超高", "U"),
                "persistent" if room < 32. => tr("持续", "P"),
                "persistent" => tr("持续", "Pers."),
                _ => full,
            };
            let mut job = text::LayoutJob::simple(short.to_owned(), font.clone(), col, room);
            job.wrap.max_rows = 1;
            job.wrap.break_anywhere = true;
            galley = p.layout_job(job);
        }
        let pos = stop + vec2(0., 21.5);
        p.galley(pos - galley.size() * 0.5, galley, col);
    }
    // Compress the grip and lean its glyph toward the pointer as it
    // pulls free. Leave the hit target and the tick labels stationary.
    let pressure = if motion { slider.pressure } else { 0. };
    let squeeze = pressure.abs();
    let width = (25. + 2. * active + grip - 3. * squeeze).min(pad * 2.);
    let thumb = Rect::from_center_size(pointer, vec2(width, 22. - 2. * grip + 2. * squeeze))
        .round_to_pixels(ppp);
    let pulse_width = 2. + pulse * 3. + squeeze * 2.;
    let halo = thumb.expand2(vec2(pulse_width, 2.)).intersect(rect);
    crate::widgets::panel(
        p,
        halo,
        tint.gamma_multiply(0.08 + 0.10 * active + 0.12 * pulse + 0.08 * squeeze),
        Stroke::NONE,
    );
    let face = tint.lerp_to_gamma(Color32::WHITE, 0.08 + 0.08 * active + 0.20 * pulse);
    crate::widgets::panel(p, thumb, face, Stroke::new(2_f32, bg));
    let highlight =
        Rect::from_center_size(pos2(pointer.x, thumb.top() + 3.), vec2(width - 12., 2.));
    p.rect_filled(
        highlight.round_to_pixels(ppp),
        0,
        face.lerp_to_gamma(Color32::WHITE, 0.55),
    );
    let shadow = highlight.translate(vec2(0., thumb.height() - 6.));
    p.rect_filled(
        shadow.round_to_pixels(ppp),
        0,
        face.lerp_to_gamma(Color32::BLACK, 0.32),
    );
    let grooves = if ui.visuals().dark_mode {
        bg
    } else {
        Color32::WHITE
    };
    sprite(
        p,
        pointer + vec2(pressure * 1.5, 0.),
        &SIGNS[rank(&levels[index])],
        1.5,
        grooves,
    );
    changed.then_some(index)
}

/// Keep the protocol IDs from the model. A Fast tier can be called
/// "priority", and some models only advertise Ultrafast.
#[derive(Clone, Copy)]
struct Speeds<'a> {
    fast: Option<&'a str>,
    ultra: Option<&'a str>,
    current: Option<&'a str>,
}

impl<'a> Speeds<'a> {
    fn for_chat(chat: &'a Chat) -> Self {
        Self {
            fast: chat.offered_tier(false),
            ultra: chat.offered_tier(true),
            current: chat.tier.as_deref(),
        }
    }

    fn available(self) -> bool {
        self.fast.is_some() || self.ultra.is_some()
    }

    fn ultrafast(self) -> bool {
        self.ultra.is_some() && self.ultra == self.current
    }

    fn active(self) -> bool {
        self.ultrafast() || (self.fast.is_some() && self.fast == self.current)
    }

    fn boost(self) -> u8 {
        u8::from(self.active()) + u8::from(self.ultrafast())
    }

    fn label(self) -> &'static str {
        if self.ultrafast() {
            tr("超快", "Ultrafast")
        } else if self.active() {
            tr("快速", "Fast")
        } else {
            tr("标准", "Standard")
        }
    }

    fn tooltip(self) -> String {
        if !self.available() {
            return tr(
                "当前账号或模型不支持加速",
                "Speed boost isn’t available for this account or model",
            )
            .into();
        }
        let next = if self.active() {
            tr("恢复标准速度", "Return to standard speed")
        } else if self.fast.is_some() {
            tr("开启快速模式", "Enable Fast")
        } else {
            tr("开启超快模式", "Enable Ultrafast")
        };
        let mut tip = format!(
            "{} · {next}\n{}",
            self.label(),
            tr("单击或按空格", "Click or press Space")
        );
        if self.fast.is_some() && self.ultra.is_some() {
            tip.push_str(tr(
                "\n右键、Shift + 单击或 Shift + 空格切换超快模式",
                "\nRight-click, Shift+click or Shift+Space to toggle Ultrafast",
            ));
        }
        tip.push_str(tr(
            "\n加速可能增加用量",
            "\nFaster tiers may increase usage",
        ));
        tip
    }

    // Space and Enter become a primary click in egui. Ignore auto-repeat
    // regardless of Shift so holding either key can't cycle service tiers.
    fn activate(self, response: &Response) -> Option<&'a str> {
        if !response.enabled() || !self.available() {
            return None;
        }
        let secondary = response.secondary_clicked();
        if !secondary && !response.clicked() {
            return None;
        }
        let (shift, repeat) = response.ctx.input(|i| {
            (
                i.modifiers.shift,
                i.events.iter().any(|e| {
                    matches!(
                        e,
                        Event::Key {
                            key: Key::Space | Key::Enter,
                            pressed: true,
                            repeat: true,
                            ..
                        }
                    )
                }),
            )
        });
        if !secondary && repeat && !response.clicked_by(PointerButton::Primary) {
            return None;
        }
        if secondary || (shift && self.ultra.is_some()) {
            let ultra = self.ultra?;
            return Some(if self.ultrafast() { "default" } else { ultra });
        }
        if self.active() {
            Some("default")
        } else {
            self.fast.or(self.ultra)
        }
    }
}

fn speed_id(ui: &Ui) -> Id {
    ui.make_persistent_id("reasoning-boost")
}

fn speed_toggle<'a>(ui: &mut Ui, mut tiers: Speeds<'a>) -> Option<&'a str> {
    let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.), Sense::hover());
    let hit = Rect::from_center_size(bar.right_center() - vec2(18., 0.), vec2(36., bar.height()));
    let available = tiers.available();
    let mut r = ui.interact(
        hit,
        speed_id(ui),
        if available {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let changed = tiers.activate(&r);
    if let Some(next) = changed {
        tiers.current = Some(next);
        r.mark_changed();
    }
    let enabled = available && r.enabled();
    let focused = enabled && r.has_focus();
    let lit = ease(ui.ctx().animate_bool(r.id.with("boost"), tiers.active()));
    let hover = ease(
        ui.ctx()
            .animate_bool(r.id.with("over"), focused || (enabled && r.hovered())),
    );
    let down = ui.ctx().animate_bool_with_time(
        r.id.with("press"),
        enabled && r.is_pointer_button_down_on(),
        ui.style().animation_time * 0.35,
    );
    let charge = charge(ui, r.id, (0, tiers.boost()), false);
    let pulse = if tiers.active() {
        4. * charge * (1. - charge)
    } else {
        0.
    };
    let p = ui.painter();
    let ppp = p.pixels_per_point();
    let bg = ui.visuals().panel_fill;
    let idle = if available {
        muted(ui).lerp_to_gamma(ink(ui), 0.3 * hover)
    } else {
        bg.lerp_to_gamma(muted(ui), 0.55)
    };
    let tint = idle.lerp_to_gamma(color(ui, 3), lit);
    let label = p.layout_no_wrap(
        text("推理强度").to_owned(),
        FontId::proportional(13.),
        ink(ui),
    );
    let left = bar.left_center() + vec2(10., 0.);
    let end = left.x + label.size().x;
    if end < hit.left() - 6. {
        p.rect_filled(
            Rect::from_center_size(bar.left_center() + vec2(2., 0.), vec2(3., 13.))
                .round_to_pixels(ppp),
            0,
            accent(ui),
        );
        p.galley(left - vec2(0., label.size().y * 0.5), label, ink(ui));
        if end + 24. < hit.left() {
            let left = end + 10.;
            let right = hit.left() - 10.;
            p.hline(
                left..=right,
                bar.center().y,
                Stroke::new(1_f32, bg.lerp_to_gamma(muted(ui), 0.17)),
            );
            if tiers.active() {
                let strip = Rect::from_min_max(
                    pos2(left, bar.center().y - 1.),
                    pos2(right, bar.center().y + 1.),
                );
                sweep(p, strip, color(ui, 3), (charge * 1.8).min(1.));
            }
        }
    }

    let face = hit.shrink(1. + down).round_to_pixels(ppp);
    let edge = if focused {
        accent(ui)
    } else {
        bg.lerp_to_gamma(tint, 0.17 + 0.33 * hover + 0.42 * lit)
    };
    crate::widgets::panel(
        p,
        face,
        bg.lerp_to_gamma(tint, 0.04 + 0.11 * lit + 0.07 * hover + 0.12 * pulse),
        Stroke::new(1_f32, edge),
    );
    let center = (hit.center() + vec2(0., down - hover - pulse)).round_to_pixels(ppp);
    glyph(ui, center, Mark::Bolt(tiers.ultrafast()), tint, 0.);
    // A short spark on the transition. No idle repaint, no layout shifts.
    if pulse > 0. {
        for sign in [-1., 1.] {
            let at = hit.center() + vec2(sign * (9. + pulse * 4.), sign * -5.);
            p.rect_filled(
                Rect::from_center_size(at, Vec2::splat(2.)).round_to_pixels(ppp),
                0,
                tint.gamma_multiply(pulse),
            );
        }
    }
    let tip = tiers.tooltip();
    r.widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, enabled, tiers.active(), &tip));
    // Keep the help above the switch so the slider remains reachable.
    let mut help = if focused && !r.hovered() {
        Tooltip::for_widget(&r)
    } else {
        Tooltip::for_enabled(&r)
    };
    help.popup = help.popup.align(eframe::emath::RectAlign::TOP_END);
    help.width(bar.width()).gap(8.).show(|ui| {
        ui.label(tip);
    });
    r.on_hover_cursor(if enabled {
        CursorIcon::PointingHand
    } else {
        CursorIcon::NotAllowed
    });
    changed
}

impl App {
    pub(in crate::app) fn effort_button(&mut self, ui: &mut Ui, compact: bool) {
        let power = rank(&self.chat.effort);
        let tiers = Speeds::for_chat(&self.chat);
        let name = slash::effort_name(&self.chat.effort);
        let mut tip = format!("{} · {name} · {}", text("推理强度"), tiers.label());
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
            if compact { "" } else { name },
            Mark::Power(power, tiers.boost()),
            tone(ui, power),
            power > 0 || tiers.active(),
            210.,
        );
        let energized = power >= rank("high") || tiers.active();
        if ui.is_rect_visible(r.rect) {
            let flash = charge(ui, r.id, (power, tiers.boost()), energized && r.hovered());
            let glow = if tiers.active() {
                color(ui, 3)
            } else {
                tone(ui, power)
            };
            let strip = Rect::from_min_max(
                r.rect.min + vec2(5., 1.),
                r.rect.right_top() + vec2(-5., 3.),
            );
            sweep(ui.painter(), strip, glow, flash);
        }
        r.widget_info(|| WidgetInfo::labeled(WidgetType::Button, r.enabled(), &tip));
        let r = r.on_hover_text(tip);
        let focus_boost = tiers.available() && r.clicked() && !r.clicked_by(PointerButton::Primary);
        let width = (ui.ctx().content_rect().width() - 60.).clamp(180., 488.);
        menu(ui, &r, width + 20., "effort-picker").show(|ui| {
            ui.set_width(width);
            self.effort_picker(ui);
            if focus_boost {
                let id = speed_id(ui);
                ui.memory_mut(|m| m.request_focus(id));
            }
        });
    }

    pub(in crate::app) fn effort_picker(&mut self, ui: &mut Ui) {
        let mut levels = self.chat.levels();
        levels.retain(|s| !s.is_empty());
        levels.sort_by_key(|s| {
            LEVELS
                .iter()
                .position(|name| name == s)
                .unwrap_or(LEVELS.len())
        });
        levels.dedup();
        levels.insert(0, String::new());
        let previous = ui.spacing().item_spacing.y;
        ui.spacing_mut().item_spacing.y = 4.;
        if let Some(tier) = speed_toggle(ui, Speeds::for_chat(&self.chat)) {
            self.chat.tier = Some(tier.to_owned());
            self.adjust_reasoning();
            ui.ctx().request_repaint();
        }
        if levels.len() > 1 {
            if let Some(i) = effort_scale(ui, &levels, &self.chat.effort) {
                self.chat.effort = levels.swap_remove(i);
                self.adjust_reasoning();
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
}

#[test]
fn level_glyphs_and_ink_are_distinct_in_both_themes() {
    let ctx = Context::default();
    for theme in [Visuals::light(), Visuals::dark()] {
        ctx.set_visuals(theme);
        let _ = ctx.run(RawInput::default(), |ctx| {
            CentralPanel::default().show(ctx, |ui| {
                for (i, name) in LEVELS.iter().enumerate() {
                    assert_eq!(rank(name), i);
                    assert!(!SIGNS[..i].contains(&SIGNS[i]));
                    assert!((0..i).all(|j| tone(ui, i) != tone(ui, j)));
                }
            });
        });
    }
}

#[test]
fn animated_tier_feedback_is_short_interruptible_and_never_idle() {
    let ctx = Context::default();
    let frame = |t, boost, hover, motion| {
        ctx.style_mut(|s| s.animation_time = if motion { 0.2 } else { 0. });
        let mut phase = 0.;
        let _ = ctx.run(
            RawInput {
                time: Some(t),
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    phase = charge(ui, Id::new("trigger"), (5, boost), hover);
                });
            },
        );
        phase
    };
    assert_eq!(frame(0., 0, false, true), 1.);
    assert_eq!(frame(0.1, 1, false, true), 0.);
    assert!((0.45..0.55).contains(&frame(0.27, 1, false, true)));
    assert_eq!(frame(0.28, 2, false, true), 0.);
    assert_eq!(frame(0.65, 2, false, true), 1.);
    assert_eq!(frame(0.7, 2, true, true), 0.);
    assert_eq!(frame(1.2, 2, true, true), 1.);
    assert_eq!(frame(2.1, 2, true, true), 1.);
    assert_eq!(frame(3., 0, true, false), 1.);
    assert_eq!(frame(3.1, 1, true, false), 1.);
    assert_eq!(frame(3.11, 1, true, true), 1.);
}

#[test]
fn single_bolt_respects_model_tiers_and_click_modifiers() {
    for (fast, ultra, primary) in [
        (Some("priority"), Some("boost"), Some("priority")),
        (None, Some("boost"), Some("boost")),
        (Some("priority"), None, Some("priority")),
        (None, None, None),
    ] {
        let ctx = Context::default();
        ctx.set_visuals(Visuals::light());
        ctx.style_mut(|s| s.animation_time = 0.);
        let pos = pos2(222., 14.);
        let frame = |current, modifiers, change: Option<(PointerButton, bool)>| {
            let mut events = vec![Event::PointerMoved(pos)];
            if let Some((button, pressed)) = change {
                events.push(Event::PointerButton {
                    pos,
                    pressed,
                    button,
                    modifiers,
                });
            }
            let mut result = None;
            let _ = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(240., 110.))),
                    events,
                    modifiers,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                        result = speed_toggle(
                            ui,
                            Speeds {
                                fast,
                                ultra,
                                current,
                            },
                        )
                        .or(result);
                    });
                },
            );
            result
        };
        let click = |current, button, modifiers| {
            assert_eq!(frame(current, modifiers, Some((button, true))), None);
            frame(current, modifiers, Some((button, false)))
        };
        frame(None, Modifiers::NONE, None);
        assert_eq!(
            click(None, PointerButton::Primary, Modifiers::NONE),
            primary
        );
        if primary.is_some() {
            assert_eq!(
                click(primary, PointerButton::Primary, Modifiers::NONE),
                Some("default")
            );
        }
        assert_eq!(
            click(None, PointerButton::Secondary, Modifiers::NONE),
            ultra
        );
        assert_eq!(
            click(None, PointerButton::Primary, Modifiers::SHIFT),
            ultra.or(fast)
        );
    }
}

#[test]
fn focused_bolt_supports_keyboard_ultrafast_and_ignores_repeat() {
    let ctx = Context::default();
    let frame = |key, modifiers, pressed, repeat| {
        let mut result = None;
        let _ = ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(320., 190.))),
                events: vec![Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat,
                    modifiers,
                }],
                modifiers,
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    let id = speed_id(ui);
                    ui.memory_mut(|m| m.request_focus(id));
                    result = speed_toggle(
                        ui,
                        Speeds {
                            fast: Some("priority"),
                            ultra: Some("boost"),
                            current: Some("default"),
                        },
                    )
                    .or(result);
                });
            },
        );
        result
    };
    for (key, modifiers, expected) in [
        (Key::Enter, Modifiers::NONE, "priority"),
        (Key::Space, Modifiers::SHIFT, "boost"),
    ] {
        assert_eq!(frame(key, modifiers, true, false), Some(expected));
        assert_eq!(frame(key, modifiers, true, true), None);
        assert_eq!(frame(key, modifiers, false, false), None);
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
fn compact_effort_keeps_the_hand_during_capture_and_commits_only_on_release() {
    let levels = [
        "",
        "none",
        "minimal",
        "low",
        "medium",
        "high",
        "xhigh",
        "ultra",
        "max",
        "persistent",
    ]
    .map(String::from);
    for (visuals, motion) in [(Visuals::dark(), true), (Visuals::light(), false)] {
        let ctx = Context::default();
        ctx.set_visuals(visuals);
        ctx.style_mut(|s| s.animation_time = if motion { 0.2 } else { 0. });
        let mut selected = 0;
        let mut frame = |pos: Pos2, change: Option<bool>| {
            let mut events = vec![Event::PointerMoved(pos)];
            if let Some(pressed) = change {
                events.push(Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                });
            }
            let output = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(310., 100.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                        // The central panel has a 310 pt minimum width. Give
                        // the scale its own 240 pt child, as in the popup.
                        ui.scope(|ui| {
                            ui.set_width(240.);
                            assert_eq!(ui.available_width(), 240.);
                            if let Some(i) = effort_scale(ui, &levels, &levels[selected]) {
                                selected = i;
                            }
                        });
                    });
                },
            );
            (selected, output.platform_output.cursor_icon)
        };
        let start = pos2(12., 12.);
        let end = pos2(228., 12.);
        let (hover, drag) = if cfg!(windows) {
            (CursorIcon::PointingHand, CursorIcon::PointingHand)
        } else {
            (CursorIcon::Grab, CursorIcon::Grabbing)
        };
        frame(start, None);
        assert_eq!(frame(start, None), (0, hover));
        assert_eq!(frame(start, Some(true)), (0, drag));
        assert_eq!(frame(pos2(270., 72.), None), (0, drag));
        assert_eq!(frame(end, None), (0, drag));
        assert_eq!(frame(end, Some(false)), (9, hover));
        assert_eq!(frame(end, None), (9, hover));
        assert_eq!(frame(end, Some(true)), (9, drag));
        let outside = pos2(30., 72.);
        assert_eq!(frame(outside, None), (9, drag));
        assert_eq!(frame(outside, Some(false)), (1, CursorIcon::Default));
        assert_eq!(frame(outside, None), (1, CursorIcon::Default));
    }
}

#[test]
fn every_tick_brakes_locally_and_rolls_out_in_both_directions() {
    for stride in [18., 24., 45., 90., 292.] {
        for direction in [-1., 1.] {
            let mut slider = Detent::new(if direction > 0. { 0 } else { 7 });
            for i in 1..=6 {
                let stop = if direction > 0. { i } else { 7 - i };
                let t = stop as f32;
                let at = |points: f32| t + direction * points / stride;
                let start = slider.pulse;
                slider.drag(at(-stride * 0.32), stride, 7, 0.);
                assert_eq!(slider.pulse, start);
                assert_eq!(slider.drag(at(-1.), stride, 7, 1.), stop);
                assert_eq!(slider.pulse, 1.);
                for dx in [-1., 0., 1., -0.5, 0.5] {
                    slider.drag(at(dx), stride, 7, 2.);
                    assert!((slider.from - t).abs() * stride < 0.14);
                    assert_eq!(slider.pulse, 1.);
                }
                let outside = at(stride * 0.45);
                slider.drag(outside, stride, 7, 3.);
                assert_eq!(slider.from, outside);
            }
        }
    }
}

#[test]
fn crossed_tick_flashes_once_without_a_second_pulse_on_release() {
    let mut s = Detent::new(1);
    s.drag(1.8, 45., 7, 0.);
    assert_eq!(s.pulse, f64::NEG_INFINITY);
    s.drag(2.1, 45., 7, 1.);
    assert_eq!(s.pulse, 1.);
    s.drag(2.0, 45., 7, 2.);
    s.settle(2, 3., true);
    assert_eq!(s.pulse, 1.);
    // Reversing just outside the seat still counts as the same arrival.
    s.drag(2.2, 45., 7, 3.5);
    s.drag(2., 45., 7, 3.6);
    assert_eq!(s.pulse, 1.);
    s.drag(2.31, 45., 7, 4.);
    s.drag(2., 45., 7, 5.);
    assert_eq!(s.pulse, 5.);
}

#[test]
fn magnetic_pull_is_bounded_in_points_even_with_only_two_stops() {
    for stride in [22., 45., 90., 292.] {
        let mut slider = Detent::new(0);
        slider.grab = 6. / stride;
        let mut previous = -1.;
        let mut peak = 0_f32;
        for step in 0..=1000 {
            let raw = step as f32 / 1000.;
            slider.drag(raw + slider.grab, stride, 1, 0.);
            let value = slider.sample(0., true);
            assert!(value > previous);
            if step > 0 {
                assert!(value - previous < 0.0026);
            }
            peak = peak.max((value - raw).abs() * stride);
            previous = value;
        }
        assert!(peak >= (0.20 * stride).min(10.) && peak < 11.1);
        slider.settle(1, 0., true);
        assert_eq!(slider.grab, 0.);
        assert_eq!(slider.sample(0.2, true), 1.);
    }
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
        assert!(current > previous && (current - raw).abs() * 45. < 9.6);
        previous = current;
    }
}

#[test]
fn pronounced_resistance_at_every_stop_without_drag_lag_or_backtracking() {
    // Hold most of the first fifth of a step under the grip. At 2x DPI
    // even a full 8 pt pointer pull should move the grip by less than 1 px.
    for stride in [8_f32, 18., 24., 45., 56., 90., 292.] {
        let mut s = Detent::new(0);
        for stop in 1..7 {
            let center = stop as f32;
            for direction in [1., -1.] {
                let dist = (0.18 * stride).min(8.);
                let near = center + direction * dist / stride;
                let outside = center + direction * 0.46;
                s.drag(center, stride, 7, 0.);
                assert_eq!(s.drag(near, stride, 7, 0.004), stop);
                let held = s.sample(0.004, true);
                assert!((held - center).abs() * stride < 0.4);
                assert!(s.pressure * direction > 0.7);
                assert_eq!(s.sample(1., true), held);
                s.drag(outside, stride, 7, 1.);
                assert_eq!(s.sample(1., true), outside);
                assert_eq!(s.pressure, 0.);
                s.drag(near, stride, 7, 1.005);
                assert_eq!(s.sample(1.005, true), held);
                s.settle(stop, 1.006, true);
                assert_eq!(s.pressure, 0.);
            }
        }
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
    app.chat.effort = "high".into();
    let _ = ctx.run(RawInput::default(), |ctx| {
        CentralPanel::default().show(ctx, |ui| {
            for compact in [true, false] {
                let mut sizes = Vec::new();
                for tier in ["default", "fast", "ultra"] {
                    app.chat.tier = Some(tier.into());
                    let rect = ui
                        .scope(|ui| {
                            ui.set_max_width(240.);
                            app.effort_button(ui, compact);
                        })
                        .response
                        .rect;
                    sizes.push(rect.size());
                }
                assert!(sizes.windows(2).all(|s| s[0] == s[1]));
            }
        });
    });
    for width in [180., 240., 292., 366., 488.] {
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
