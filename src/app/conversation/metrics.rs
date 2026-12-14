//! Fixed-height footer. Measure real glyphs before choosing what fits, then
//! paint just one row. The right-hand device control always owns its slot.
use super::*;
use crate::chat::quota::Quota;
use std::sync::Arc;

#[derive(Clone, Copy)]
pub(super) struct Sample {
    pub first: f64,
    pub speed: Option<f64>,
    pub turns: u64,
}

fn wait(seconds: f64) -> String {
    if !seconds.is_finite() || seconds < 0. {
        "—".into()
    } else if seconds < 0.001 {
        "<1 ms".into()
    } else if seconds < 1. {
        format!("{:.0} ms", seconds * 1000.)
    } else if seconds < 60. {
        format!("{seconds:.2} s")
    } else {
        elapsed_label(seconds.round() as u64)
    }
}

fn rate(speed: Option<f64>) -> String {
    match speed.filter(|n| n.is_finite() && *n >= 0.) {
        None => "—".into(),
        Some(v) if v > 0. && v < 0.1 => "<0.1 tokens/s".into(),
        Some(v) if v >= 1e6 => format!("{v:.2e} tokens/s"),
        Some(v) => format!("{v:.1} tokens/s"),
    }
}

fn percent(left: f64) -> String {
    if left > 0. && left < 1. {
        "<1%".into()
    } else if left < 100. && left > 99. {
        ">99%".into()
    } else {
        format!("{left:.0}%")
    }
}

impl Sample {
    fn count(self) -> String {
        let unit = if self.turns == 1 {
            tr("轮", "turn")
        } else {
            tr("轮", "turns")
        };
        format!("{} {unit}", self.turns)
    }

    fn details(self, ui: &mut Ui) {
        ui.set_max_width(320.);
        ui.strong(format!(
            "{} · {}",
            tr("本次会话平均值", "Conversation averages"),
            self.count()
        ));
        ui.label(format!(
            "{}   {}",
            tr("首字等待", "First text"),
            wait(self.first)
        ));
        ui.weak(tr("从提交到首次显示回复正文。只统计本次打开期间收到正文的已完成轮次。", "From sending to the first visible reply. Only completed turns with text since opening this chat count."));
        ui.add_space(4.);
        ui.colored_label(
            accent(ui),
            format!("{}   {}", tr("生成速度", "Output rate"), rate(self.speed)),
        );
        ui.weak(if self.speed.is_some() {
            tr("输出 token 总数除以报告用量的轮次总用时，含等待和工具执行。一个 token 不一定是一个字。", "Output tokens divided by elapsed time for turns reporting usage, including waits and tools. A token can be part of a word.")
        } else {
            tr("引擎尚未报告可用的输出 token 数。", "No output token count has been reported yet.")
        });
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Detail {
    Named,
    NamedShort,
    Values,
    Compact,
    Mini,
    Meters,
    Icon,
}

impl Detail {
    fn labels(self) -> bool {
        matches!(self, Self::Named | Self::NamedShort)
    }

    fn visible(self) -> usize {
        if matches!(self, Self::Mini | Self::Meters) {
            2
        } else {
            3
        }
    }
}

struct Readout {
    art: Art,
    name: Arc<Galley>,
    value: Arc<Galley>,
}

impl Readout {
    fn width(&self, mode: Detail) -> f32 {
        21. + self.value.size().x
            + if mode.labels() && self.name.size().x > 0. {
                self.name.size().x + 5.
            } else {
                0.
            }
    }
}

struct Limit {
    text: Arc<Galley>,
    short: Arc<Galley>,
    left: f32,
}

impl Limit {
    // Keep the window and numeric remaining percentage until only meters fit.
    fn parts(&self, mode: Detail) -> (Option<&Arc<Galley>>, f32) {
        match mode {
            Detail::Named | Detail::Values => (Some(&self.text), 45.),
            Detail::NamedShort => (Some(&self.short), 30.),
            Detail::Compact | Detail::Mini => (Some(&self.short), 0.),
            Detail::Meters | Detail::Icon => (None, 30.),
        }
    }

    fn width(&self, mode: Detail) -> f32 {
        let (caption, width) = self.parts(mode);
        12. + width + caption.map_or(0., |text| text.size().x + if width > 0. { 5. } else { 0. })
    }
}

fn meter(p: &Painter, rect: Rect, color: Color32, pct: f32) {
    let pitch = rect.width() / 10.;
    for i in 0..10 {
        let pos = rect.min + vec2(i as f32 * pitch, 0.);
        let cell = Rect::from_min_size(pos, vec2(pitch - 1., rect.height()));
        p.rect_filled(cell, 0, color.gamma_multiply(0.19));
        let fraction = (pct / 10. - i as f32).clamp(0., 1.);
        if fraction > 0. {
            p.rect_filled(
                Rect::from_min_size(pos, vec2(cell.width() * fraction, rect.height())),
                0,
                color,
            );
        }
    }
}

struct Strip {
    stats: Vec<Readout>,
    limits: Vec<Limit>,
}

impl Strip {
    fn new(ui: &Ui, sample: Option<Sample>, q: Option<&Quota>) -> Self {
        let font = FontId::proportional(TextStyle::Small.resolve(ui.style()).size.clamp(12., 16.));
        let text = |s: String, color| ui.painter().layout_no_wrap(s, font.clone(), color);
        let mut stats = Vec::new();
        if let Some(v) = sample {
            for (art, name, value, color) in [
                (
                    Art::Clock,
                    tr("首字等待", "First text"),
                    wait(v.first),
                    ink(ui),
                ),
                (
                    Art::Chip,
                    tr("生成速度", "Output"),
                    rate(v.speed),
                    if v.speed.is_some() {
                        accent(ui)
                    } else {
                        muted(ui)
                    },
                ),
                (Art::Chat, "", v.count(), ink(ui)),
            ] {
                stats.push(Readout {
                    art,
                    name: text(name.into(), muted(ui)),
                    value: text(value, color),
                });
            }
        }
        let mut limits = Vec::new();
        if let Some(q) = q {
            for window in q.windows() {
                let Some(left) = Quota::remaining(window) else {
                    continue;
                };
                let minutes = window["windowDurationMins"].as_u64();
                let title = match minutes {
                    Some(300) => tr("5 小时", "5h").into(),
                    n => quota::period(n),
                };
                let pct = percent(left);
                let short = match minutes {
                    Some(300) => format!("5h {pct}"),
                    Some(10080) => format!("7d {pct}"),
                    _ => format!("{title} {pct}"),
                };
                let caption = if crate::i18n::english() {
                    format!("{title}  {pct} left")
                } else {
                    format!("{title}  剩余 {pct}")
                };
                limits.push(Limit {
                    text: text(caption, ink(ui)),
                    short: text(short, ink(ui)),
                    left: left as f32,
                });
            }
        }
        Self { stats, limits }
    }

    fn layout(&self, available: f32) -> (Detail, f32, f32, f32) {
        use Detail::*;
        for (mode, friend) in [
            (Named, 146.),
            (Named, 112.),
            (NamedShort, 112.),
            (NamedShort, 38.),
            (Values, 112.),
            (Values, 38.),
            (Compact, 38.),
            (Mini, 38.),
            (Meters, 38.),
            (Icon, 38.),
        ] {
            let stats = if self.stats.is_empty() {
                0.
            } else if mode == Icon {
                28.
            } else {
                self.stats
                    .iter()
                    .take(mode.visible())
                    .map(|s| s.width(mode) + 12.)
                    .sum()
            };
            let limits = self.limits.iter().map(|l| l.width(mode)).sum::<f32>();
            if stats + limits + friend + 6. <= available {
                return (mode, stats, limits, friend);
            }
        }
        // A split pane may temporarily be narrower than its minimum while dragging.
        let friend = available.clamp(0., 38.);
        let compact = if self.limits.is_empty() {
            0.
        } else {
            (available - friend - 4.).clamp(0., 28.)
        };
        (Icon, 0., compact, friend)
    }
}

pub(super) fn show(ui: &mut Ui, sample: Option<Sample>, q: Option<&Quota>) -> (f32, bool) {
    let strip = Strip::new(ui, sample, q);
    let available = ui.available_width();
    let (mode, stats, limits, friend) = strip.layout(available);
    let (row, _) = ui.allocate_exact_size(vec2(available - friend, 28.), Sense::hover());
    let p = ui.painter().with_clip_rect(ui.clip_rect().intersect(row));
    let mut at = row.left_center();
    let draw = |at: Pos2, galley: &Arc<Galley>| {
        p.galley(
            at - vec2(0., galley.size().y * 0.5),
            galley.clone(),
            ink(ui),
        );
    };
    if let Some(v) = sample
        && stats > 0.
    {
        let rect = Rect::from_min_size(row.min, vec2(stats, 28.));
        let response = ui.interact(rect, ui.id().with("turn-metrics"), Sense::hover());
        response.on_hover_ui(|ui| v.details(ui));
        if mode == Detail::Icon {
            pixel::paint(ui, Art::Clock, rect.center(), 16., 0.);
        } else {
            for item in strip.stats.iter().take(mode.visible()) {
                pixel::paint(ui, item.art, at + vec2(8., 0.), 16., 0.);
                at.x += 21.;
                if mode.labels() && item.name.size().x > 0. {
                    draw(at, &item.name);
                    at.x += item.name.size().x + 5.;
                }
                draw(at, &item.value);
                at.x += item.value.size().x + 12.;
            }
        }
    }
    if let Some(q) = q
        && limits > 0.
    {
        let rect = Rect::from_min_size(row.min + vec2(stats, 1.), vec2(limits, 26.));
        let response = ui.interact(rect, ui.id().with("quota-meters"), Sense::click());
        let active = ui
            .ctx()
            .animate_bool(response.id, response.hovered() || response.has_focus());
        let tint = if q.limits_failed {
            ui.visuals().warn_fg_color
        } else {
            accent(ui)
        };
        pixel::panel(
            &p,
            rect,
            tint.gamma_multiply(0.055 + active * 0.08),
            Stroke::new(1_f32, tint.gamma_multiply(0.12 + active * 0.42)),
        );
        at = rect.left_center();
        if limits < 36. {
            if limits >= 18. {
                pixel::paint(ui, Art::Star, rect.center(), 16., 0.);
            }
        } else {
            for limit in &strip.limits {
                let (label, width) = limit.parts(mode);
                let origin = at + vec2(6., 0.);
                let meter_rect = match label {
                    Some(label) if width == 0. => {
                        draw(origin - vec2(0., 2.), label);
                        Rect::from_min_size(origin + vec2(0., 8.), vec2(label.size().x, 3.))
                    }
                    Some(label) => {
                        draw(origin, label);
                        Rect::from_min_size(
                            origin + vec2(label.size().x + 5., -4.),
                            vec2(width, 8.),
                        )
                    }
                    None => Rect::from_min_size(origin - vec2(0., 4.), vec2(width, 8.)),
                };
                let color = if limit.left == 0. {
                    ui.visuals().error_fg_color
                } else {
                    tint
                };
                meter(&p, meter_rect, color, limit.left);
                at.x += limit.width(mode);
            }
        }
        let caption = tr("查看账号额度", "View account limits");
        response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, caption));
        let clicked = response
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_ui(|ui| {
                if q.limits_failed {
                    ui.colored_label(
                        ui.visuals().warn_fg_color,
                        tr(
                            "刷新失败，显示上次数据",
                            "Refresh failed. Showing previous limits.",
                        ),
                    );
                }
                for w in q.windows() {
                    if let Some(left) = Quota::remaining(w) {
                        let title = quota::period(w["windowDurationMins"].as_u64());
                        ui.strong(format!(
                            "{title} · {} {}",
                            tr("剩余", "Remaining"),
                            percent(left)
                        ));
                        let reset = quota::reset_at(w);
                        if !reset.is_empty() {
                            ui.weak(reset);
                        }
                    }
                }
                ui.colored_label(accent(ui), caption);
            })
            .clicked();
        return (friend, clicked);
    }
    (friend, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measurements_preserve_unknowns_and_boundaries() {
        assert_eq!(wait(0.0002), "<1 ms");
        assert_eq!(wait(0.715), "715 ms");
        assert_eq!(wait(3.3), "3.30 s");
        assert_eq!(wait(770.), "12m 50s");
        assert_eq!(rate(None), "—");
        assert_eq!(rate(Some(f64::NAN)), "—");
        assert_eq!(rate(Some(13.4)), "13.4 tokens/s");
        assert_eq!(percent(0.), "0%");
        assert_eq!(percent(0.01), "<1%");
        assert_eq!(percent(99.99), ">99%");
        assert_eq!(percent(100.), "100%");
    }

    #[test]
    fn footer_reserves_devices_and_stays_on_one_line() {
        let ctx = Context::default();
        fonts(&ctx);
        let sample = Sample {
            first: 3.30,
            speed: Some(13.4),
            turns: 1,
        };
        let mut limits = Quota::default();
        limits.limits["rateLimits"] = serde_json::json!({
            "primary":{"windowDurationMins":300,"usedPercent":1},
            "secondary":{"windowDurationMins":10080,"usedPercent":4}
        });
        for (width, font) in [
            (90., 17.),
            (165., 16.),
            (345., 13.),
            (470., 22.),
            (720., 13.),
            (1560., 13.),
        ] {
            let _ = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 900.))),
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        ui.style_mut()
                            .text_styles
                            .insert(TextStyle::Small, FontId::proportional(font));
                        for stats in [
                            None,
                            Some(sample),
                            Some(Sample {
                                speed: None,
                                ..sample
                            }),
                            Some(Sample {
                                first: f64::MAX,
                                speed: Some(f64::MAX),
                                turns: u64::MAX,
                            }),
                        ] {
                            for q in [None, Some(&limits)] {
                                let row = ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 0.;
                                    let available = ui.available_width();
                                    let strip = Strip::new(ui, stats, q);
                                    let (detail, stats_w, limits_w, button) =
                                        strip.layout(available);
                                    assert!(stats_w + limits_w + button <= available);
                                    assert!(button >= 38.);
                                    if width >= 1560. && stats.is_some_and(|s| s.turns == 1) {
                                        assert!(detail == Detail::Named);
                                    }
                                    let (actual, clicked) = show(ui, stats, q);
                                    assert!(!clicked);
                                    assert_eq!(actual, button);
                                    ui.allocate_exact_size(vec2(actual, 28.), Sense::click());
                                });
                                assert!(row.response.rect.height() <= 28.5);
                            }
                        }
                        assert!(ui.min_rect().width() <= width);
                    });
                },
            );
        }
    }

    #[test]
    fn compact_quota_click_does_not_open_devices() {
        let mut limits = Quota::default();
        limits.limits["rateLimits"] =
            serde_json::json!({"primary":{"windowDurationMins":10080,"usedPercent":44}});
        let ctx = Context::default();
        let run = |events| {
            let mut clicks = (false, false);
            let _ = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(160., 60.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 0.;
                            let (width, clicked) = show(ui, None, Some(&limits));
                            clicks = (
                                clicked,
                                ui.allocate_exact_size(vec2(width, 28.), Sense::click())
                                    .1
                                    .clicked(),
                            );
                        });
                    });
                },
            );
            clicks
        };
        run(vec![]);
        for (x, expected) in [(14., (true, false)), (145., (false, true))] {
            let pos = pos2(x, 14.);
            let button = |pressed| Event::PointerButton {
                pos,
                pressed,
                button: PointerButton::Primary,
                modifiers: Modifiers::default(),
            };
            assert_eq!(
                run(vec![Event::PointerMoved(pos), button(true), button(false)]),
                expected
            );
        }
    }
}
