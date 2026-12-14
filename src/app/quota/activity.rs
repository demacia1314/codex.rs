//! Account usage is bucketed by calendar date. A missing bucket is not a zero.
//! Keep only seven slots, even when the server returns years of history.
use super::*;
use chrono::NaiveDate;
use eframe::egui::emath::GuiRounding;

#[derive(Clone, Copy)]
struct Week {
    dates: [NaiveDate; 7],
    days: [Option<u64>; 7],
}

impl Week {
    fn read(today: NaiveDate, usage: &Value) -> Self {
        let dates = std::array::from_fn(|i| today - chrono::Duration::days(6 - i as i64));
        let mut days = [None; 7];
        let mut conflicts = [false; 7];
        for bucket in usage["dailyUsageBuckets"].as_array().into_iter().flatten() {
            let (Some(date), Some(value)) =
                (bucket["startDate"].as_str(), bucket["tokens"].as_u64())
            else {
                continue;
            };
            let date = date.parse::<NaiveDate>().ok().or_else(|| {
                chrono::DateTime::parse_from_rfc3339(date)
                    .ok()
                    .map(|d| d.date_naive())
            });
            let Some(day) = date else { continue };
            let index = (day - dates[0]).num_days() as usize;
            // Duplicate snapshots must never double the displayed total. There
            // is no revision time to disambiguate conflicting daily totals.
            if index < 7 && !conflicts[index] {
                if days[index].is_some_and(|n| n != value) {
                    days[index] = None;
                    conflicts[index] = true;
                } else {
                    days[index] = Some(value);
                }
            }
        }
        Self { dates, days }
    }

    fn total(&self) -> Option<u128> {
        self.days
            .iter()
            .flatten()
            .copied()
            .map(u128::from)
            .reduce(|a, b| a + b)
    }

    fn readout(&self, index: Option<usize>) -> (String, Option<u128>) {
        if let Some(i) = index {
            return (
                self.dates[i].format("%Y-%m-%d").to_string(),
                self.days[i].map(u128::from),
            );
        }
        let title = if self.days.contains(&None) {
            tr("已记录合计", "Reported total")
        } else {
            tr("七天合计", "7-day total")
        };
        (title.into(), self.total())
    }
}

fn grouped(n: u128) -> String {
    let raw = n.to_string();
    let mut out = String::with_capacity(raw.len() + raw.len() / 3);
    for (i, c) in raw.chars().enumerate() {
        if i > 0 && (raw.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn compact(n: u128) -> String {
    let mut value = n as f64;
    for unit in ["", "K", "M", "B", "T", "P", "E"] {
        if value < 999.5 || unit == "E" {
            return if value >= 100. || unit.is_empty() {
                format!("{value:.0}{unit}")
            } else {
                format!("{value:.1}{unit}")
            };
        }
        value /= 1000.;
    }
    unreachable!()
}

fn bars(ui: &mut Ui, week: &Week) {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(vec2(width, 164.), Sense::click());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let axis = if width >= 354. { 46. } else { 0. };
    let chart = Rect::from_min_max(rect.min + vec2(axis, 42.), rect.max - vec2(0., 22.));
    let step = chart.width() / 7.;
    let chart_id = response.id;
    let at = |i: usize| chart.left() + step * (i as f32 + 0.5);
    let hover = response
        .hover_pos()
        .filter(|pos| pos.x >= chart.left() && pos.y > chart.top() - 10.)
        .map(|pos| (((pos.x - chart.left()) / step) as usize).min(6));
    let key = response.id.with(("pin", week.dates[6]));
    let mut pinned = ui.data(|d| d.get_temp::<usize>(key));
    if response.clicked() {
        response.request_focus();
        if response.clicked_by(PointerButton::Primary) && hover.is_some() {
            pinned = if hover == pinned { None } else { hover };
        } else if pinned.is_none() {
            pinned = Some(6);
        } else {
            pinned = None;
        }
    }
    if response.has_focus() {
        ui.input_mut(|input| {
            for key in [Key::ArrowLeft, Key::ArrowRight, Key::Home, Key::End] {
                if input.consume_key(Modifiers::NONE, key) {
                    let i = pinned.or(hover).unwrap_or(6);
                    pinned = Some(match key {
                        Key::ArrowLeft => i.saturating_sub(1),
                        Key::ArrowRight => (i + 1).min(6),
                        Key::Home => 0,
                        _ => 6,
                    });
                }
            }
        });
    }
    ui.data_mut(|d| {
        if let Some(i) = pinned {
            d.insert_temp(key, i);
        } else {
            d.remove_temp::<usize>(key);
        }
    });
    let active = pinned.or(hover);
    let (caption, value) = week.readout(active);
    let exact = value
        .map(grouped)
        .unwrap_or_else(|| tr("未提供", "Not reported").into());
    let detail = if value.is_some() {
        format!("{caption}   ·   {exact} tokens")
    } else {
        format!("{caption}   ·   {exact}")
    };
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, &detail));
    response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(format!(
            "{detail}\n{}",
            tr(
                "单击固定，方向键切换日期",
                "Click to pin. Use arrow keys to change day."
            )
        ));

    let p = ui.painter();
    let ppp = p.pixels_per_point();
    let fg = ink(ui);
    let sub = muted(ui);
    let tint = accent(ui);
    let line = fg.gamma_multiply(0.12);
    let label = FontId::proportional(12.);
    let max = week
        .days
        .iter()
        .flatten()
        .copied()
        .max()
        .unwrap_or_default();
    let show = if active.is_none() && width < 334. {
        value.map(compact).unwrap_or_else(|| exact.clone())
    } else {
        exact
    };
    let size = (width / (show.len().max(1) as f32 * 0.63)).clamp(10., 20.);
    let number = p.layout_no_wrap(
        show,
        FontId::monospace(size),
        if value.is_some() { tint } else { sub },
    );
    let tag = p.layout_no_wrap(caption, FontId::proportional(13.), sub);
    if tag.size().x + 10. + number.size().x <= width {
        p.galley(
            rect.min + vec2(number.size().x + 10., 14. - tag.size().y / 2.),
            tag,
            sub,
        );
    }
    p.galley(
        rect.min + vec2(0., 14. - number.size().y / 2.),
        number,
        tint,
    );

    for tick in 0..=2 {
        let y = chart.bottom() - chart.height() * tick as f32 * 0.5;
        p.hline(chart.x_range(), y, Stroke::new(1_f32, line));
        if axis > 0. && (tick == 0 || max > 0) && (tick != 1 || max > 1) {
            let label = if tick == 1 && max < 2000 && max % 2 == 1 {
                format!("{}.5", max / 2)
            } else {
                compact((u128::from(max) * tick) / 2)
            };
            p.text(
                pos2(chart.left() - 7., y),
                Align2::RIGHT_CENTER,
                label,
                FontId::monospace(11.),
                sub,
            );
        }
    }
    let mut mesh = Mesh::default();
    for (i, &value) in week.days.iter().enumerate() {
        let x = at(i);
        let selected = active == Some(i);
        let color = if selected || (active.is_none() && i == 6) {
            tint
        } else {
            tint.lerp_to_gamma(
                ui.visuals().panel_fill,
                if active.is_some() { 0.44 } else { 0.23 },
            )
        };
        let w = (step * 0.53).clamp(5., 42.);
        let hover = ui.ctx().animate_bool_with_time(
            chart_id.with(i),
            selected,
            ui.style().animation_time * 0.6,
        );
        if hover > 0. {
            let highlight = Rect::from_min_max(
                pos2(x - step * 0.44, chart.top() - 6.),
                pos2(x + step * 0.44, chart.bottom()),
            );
            mesh.add_colored_rect(
                highlight.round_to_pixels(ppp),
                tint.gamma_multiply(0.095 * hover),
            );
        }
        match value {
            Some(0) | None => {
                let text = if value.is_some() { "0" } else { "—" };
                p.text(
                    pos2(x, chart.bottom() - 10.),
                    Align2::CENTER_CENTER,
                    text,
                    label.clone(),
                    if value.is_some() { tint } else { sub },
                );
            }
            Some(n) => {
                let h = (chart.height() * (n as f64 / max as f64) as f32).max(2.);
                let bar = Rect::from_min_max(
                    pos2(x - w * 0.5, chart.bottom() - h),
                    pos2(x + w * 0.5, chart.bottom()),
                );
                // A hand-cut top edge with thin horizontal rows reads as a
                // pixel column without rounding the actual value into tiles.
                let top = bar.top();
                if h > 4. {
                    mesh.add_colored_rect(bar.with_min_y(top + 2.).round_to_pixels(ppp), color);
                    let cap = bar.shrink2(vec2(2., 0.)).with_max_y(top + 2.);
                    mesh.add_colored_rect(cap.round_to_pixels(ppp), color.lerp_to_gamma(fg, 0.23));
                } else {
                    mesh.add_colored_rect(bar.round_to_pixels(ppp), color);
                }
                for k in 1..(h / 8.) as usize {
                    let line = Rect::from_min_size(
                        bar.left_bottom() - vec2(0., k as f32 * 8.),
                        vec2(w, 1.),
                    );
                    mesh.add_colored_rect(
                        line.round_to_pixels(ppp),
                        ui.visuals().panel_fill.gamma_multiply(0.28),
                    );
                }
            }
        }
        let format = if step < 42. { "%d" } else { "%m/%d" };
        p.text(
            pos2(x, chart.bottom() + 13.),
            Align2::CENTER_CENTER,
            week.dates[i].format(format),
            label.clone(),
            if selected || i == 6 { tint } else { sub },
        );
    }
    if !mesh.indices.is_empty() {
        p.add(mesh);
    }
}

fn duration(seconds: u64) -> String {
    match seconds {
        0..60 => format!("{seconds}s"),
        60..3600 => format!("{}m {}s", seconds / 60, seconds % 60),
        3600..86400 => format!("{}h {}m", seconds / 3600, seconds / 60 % 60),
        _ => format!("{}d {}h", seconds / 86400, seconds / 3600 % 24),
    }
}

fn metrics(ui: &mut Ui, summary: &Value) {
    for (key, label) in [
        ("lifetimeTokens", tr("累计用量", "Lifetime tokens")),
        ("peakDailyTokens", tr("单日峰值", "Daily peak")),
        ("currentStreakDays", tr("连续活跃", "Current streak")),
        ("longestStreakDays", tr("最长连续", "Best streak")),
        ("longestRunningTurnSec", tr("最长单轮", "Longest turn")),
    ] {
        let Some(n) = summary[key].as_u64() else {
            continue;
        };
        let (value, exact) = if key.ends_with("Days") {
            (
                format!("{}{}", compact(n.into()), tr(" 天", "d")),
                format!("{}{}", grouped(n.into()), tr(" 天", "d")),
            )
        } else if key.ends_with("Sec") {
            (duration(n), format!("{}s", grouped(n.into())))
        } else {
            (compact(n.into()), format!("{} tokens", grouped(n.into())))
        };
        ui.horizontal(|ui| {
            let width = ui.available_width();
            let max_value = (width * 0.49).min(104.);
            ui.allocate_ui_with_layout(
                vec2(
                    (width - max_value - ui.spacing().item_spacing.x).max(1.),
                    21.,
                ),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.add(Label::new(RichText::new(label).size(13.).color(muted(ui))).truncate())
                        .on_hover_text(label);
                },
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add(
                    Label::new(RichText::new(value).monospace().size(14.).color(ink(ui)))
                        .truncate(),
                )
                .on_hover_text(exact);
            });
        });
    }
}

pub(super) fn show(ui: &mut Ui, q: &Quota, pending: bool) {
    let today = chrono::Local::now().date_naive();
    let week = if let Some(stamp) = q.usage_version {
        ui.data_mut(|data| {
            let id = Id::new("usage-week");
            if let Some((old, date, cached)) =
                data.get_temp::<(std::time::Instant, NaiveDate, Week)>(id)
                && old == stamp
                && date == today
            {
                return cached;
            }
            let week = Week::read(today, &q.usage);
            data.insert_temp(id, (stamp, today, week));
            week
        })
    } else {
        Week::read(today, &q.usage)
    };
    let summary = &q.usage["summary"];
    let has_stats = summary
        .as_object()
        .is_some_and(|s| s.values().any(Value::is_u64));
    let reported = week.days.iter().flatten().count();
    let active = week.days.iter().flatten().filter(|&&n| n > 0).count();
    let narrow = ui.available_width() < 425.;
    let count = |ui: &mut Ui| {
        if reported > 0 {
            let text = if reported == 7 {
                format!("{active} / 7 {}", tr("天活跃", "active days"))
            } else if crate::i18n::english() {
                format!("{active} active · {reported}/7 days reported")
            } else {
                format!("活跃 {active} 天 · {reported}/7 天有记录")
            };
            ui.label(RichText::new(text).size(13.).color(accent(ui)));
        }
    };
    ui.horizontal_wrapped(|ui| {
        let (r, _) = ui.allocate_exact_size(Vec2::splat(21.), Sense::hover());
        pixel::paint(ui, Art::Chip, r.center(), 20., 0.);
        ui.strong(tr("每日 Token 用量", "Daily tokens"));
        let span = format!(
            "{} – {}",
            week.dates[0].format("%m/%d"),
            week.dates[6].format("%m/%d")
        );
        ui.label(RichText::new(span).size(13.).color(muted(ui)));
        if !narrow {
            count(ui);
        }
    });
    if narrow {
        count(ui);
    }
    if q.usage_failed {
        ui.colored_label(
            ui.visuals().warn_fg_color,
            tr(
                "用量刷新失败，已有数据可能过期。",
                "Couldn’t refresh usage. Data may be stale.",
            ),
        );
    }
    ui.add_space(3.);
    let plot = |ui: &mut Ui| {
        if reported == 0 {
            ui.weak(if pending {
                tr("查询用量中…", "Loading usage…")
            } else {
                tr(
                    "最近 7 天暂无用量记录",
                    "No daily records in the last 7 days",
                )
            });
        } else {
            bars(ui, &week);
        }
    };
    if has_stats && reported > 0 && ui.available_width() >= 622. {
        let right = 216.;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 6.;
            let w = ui.available_width() - right - 28.;
            ui.vertical(|ui| {
                ui.set_width(w);
                plot(ui);
            });
            ui.add_space(6.);
            let (line, _) = ui.allocate_exact_size(vec2(1., 164.), Sense::hover());
            ui.painter().vline(
                line.center().x,
                line.y_range(),
                Stroke::new(1_f32, ink(ui).gamma_multiply(0.12)),
            );
            ui.add_space(3.);
            ui.vertical(|ui| {
                ui.set_width(right);
                ui.spacing_mut().item_spacing.y = 6.;
                metrics(ui, summary);
            });
        });
    } else {
        plot(ui);
        if has_stats {
            ui.separator();
            metrics(ui, summary);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 1, 3).unwrap()
    }

    #[test]
    fn days_are_real_calendar_days_including_gaps_and_year_boundaries() {
        let week = Week::read(
            today(),
            &json!({"dailyUsageBuckets":[
                {"startDate":"2026-01-03","tokens":0},
                {"startDate":"2026-01-01T00:00:00+08:00","tokens":7},
                {"startDate":"2026-01-01","tokens":7},
                {"startDate":"2026-01-02","tokens":8},
                {"startDate":"2026-01-02","tokens":9},
                {"startDate":"2025-12-28","tokens":10},
                {"startDate":"2025-12-27","tokens":11},
                {"startDate":"2026-01-04","tokens":100},
                {"startDate":"bad","tokens":50},
                {"startDate":"2025-12-30","tokens":-1}
            ]}),
        );
        assert_eq!(
            week.days,
            [Some(10), None, None, None, Some(7), None, Some(0)]
        );
        assert_eq!(week.total(), Some(17));
        assert_eq!(week.readout(Some(6)), ("2026-01-03".into(), Some(0)));
        assert_eq!(week.readout(Some(5)), ("2026-01-02".into(), None));
        assert_eq!(Week::read(today(), &Value::Null).total(), None);
    }

    #[test]
    fn weekly_totals_preserve_large_counts_without_rounding_or_overflow() {
        let mut week = Week::read(today(), &Value::Null);
        week.days = [Some(u64::MAX); 7];
        assert_eq!(
            grouped(week.total().unwrap()),
            "129,127,208,515,966,861,305"
        );
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(1_000), "1,000");
        week.days = [Some(0); 7];
        assert_eq!(week.total(), Some(0));
    }

    #[test]
    fn timeline_supports_hover_pin_keyboard_and_dismissal() {
        let ctx = Context::default();
        let mut week = Week::read(today(), &Value::Null);
        week.days = [
            Some(1),
            Some(2),
            None,
            Some(0),
            Some(1_234_567),
            Some(6),
            Some(7),
        ];
        let frame = |events| {
            let out = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(280., 210.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default()
                        .frame(Frame::NONE)
                        .show(ctx, |ui| bars(ui, &week));
                },
            );
            out.shapes
                .into_iter()
                .filter_map(|s| match s.shape {
                    Shape::Text(t) if t.pos.y < 30. => Some(t.galley.text().to_owned()),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let pos = pos2(180., 80.);
        let press = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let key = |key| Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        let initial = frame(vec![]);
        assert!(frame(vec![Event::PointerMoved(pos)]).contains(&"1,234,567".to_string()));
        frame(vec![press(true)]);
        frame(vec![press(false)]);
        assert!(
            frame(vec![Event::PointerMoved(pos2(30., 190.))]).contains(&"1,234,567".to_string())
        );
        assert!(frame(vec![key(Key::ArrowLeft)]).contains(&"0".to_string()));
        assert!(frame(vec![key(Key::Home)]).contains(&"1".to_string()));
        assert!(frame(vec![key(Key::End)]).contains(&"7".to_string()));
        assert_eq!(frame(vec![key(Key::Enter)]), initial);
    }
}
