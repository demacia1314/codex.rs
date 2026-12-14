use super::*;
use crate::gateway::stats::{Health, Row};

pub(super) fn expanded(ui: &Ui, id: Id) -> bool {
    ui.data(|d| d.get_temp(id)).unwrap_or(false)
}

pub(super) fn toggle(ui: &Ui, id: Id) {
    let open = expanded(ui, id);
    ui.data_mut(|d| d.insert_temp(id, !open));
}

fn blue(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(102, 194, 255)
    } else {
        Color32::from_rgb(13, 95, 172)
    }
}

fn compact(n: u64) -> String {
    for (size, suffix) in [(1_000_000_000, "B"), (1_000_000, "M"), (10_000, "k")] {
        if n >= size {
            let unit = if suffix == "k" { 1000 } else { size };
            return format!("{:.1}{suffix}", n as f64 / unit as f64);
        }
    }
    n.to_string()
}

fn rate(c: Counts) -> String {
    let terminal = c.ok.saturating_add(c.failed);
    if terminal == 0 {
        return "—".into();
    }
    if c.failed == 0 {
        return "100%".into();
    }
    let pct = c.ok as f64 * 100. / terminal as f64;
    if pct >= 99.95 {
        ">99.9%".into()
    } else {
        format!("{pct:.1}%")
    }
}

fn latency(c: Counts) -> String {
    c.header_ms().map_or_else(
        || "—".into(),
        |ms| {
            if ms >= 1000 {
                format!("{:.2} s", ms as f64 / 1000.)
            } else {
                format!("{ms} ms")
            }
        },
    )
}

fn label_at(ui: &Ui, rect: Rect, text: &str, size: f32, color: Color32) {
    let galley = WidgetText::from(RichText::new(text).size(size).color(color)).into_galley(
        ui,
        Some(TextWrapMode::Truncate),
        rect.width().max(1.),
        TextStyle::Body,
    );
    ui.painter().galley(
        rect.left_center() - vec2(0., galley.size().y * 0.5),
        galley,
        color,
    );
}

fn tile(
    ui: &mut Ui,
    width: f32,
    art: Art,
    caption: &str,
    value: String,
    tone: Color32,
    tip: String,
) {
    let (r, response) = ui.allocate_exact_size(vec2(width, 68.), Sense::hover());
    if !ui.is_rect_visible(r) {
        return;
    }
    let base = ui.visuals().panel_fill;
    crate::widgets::panel(
        ui.painter(),
        r,
        base.lerp_to_gamma(tone, 0.06),
        Stroke::new(1_f32, base.lerp_to_gamma(tone, 0.18)),
    );
    pixel::paint(ui, art, r.left_top() + vec2(18., 18.), 18., 0.);
    let body = r.shrink2(vec2(10., 5.));
    label_at(
        ui,
        body.with_min_x(r.left() + 33.).with_max_y(r.top() + 31.),
        caption,
        13.,
        muted(ui),
    );
    label_at(ui, body.with_min_y(r.top() + 29.), &value, 21., tone);
    response.on_hover_text(tip);
}

// Adjacent runs represent actual totals, not an invented time series.
fn bar(ui: &Ui, r: Rect, slices: &[(u64, Color32)]) {
    let p = ui.painter();
    let total = slices.iter().map(|(n, _)| *n as f64).sum::<f64>();
    p.rect_filled(r, 0, muted(ui).gamma_multiply(0.15));
    if total == 0. || !ui.is_rect_visible(r) {
        return;
    }
    let mut x = r.left();
    for &(n, tint) in slices {
        if n == 0 {
            continue;
        }
        let end = (x + r.width() * (n as f64 / total) as f32).min(r.right());
        p.rect_filled(r.with_min_x(x).with_max_x(end), 0, tint);
        x = end;
    }
    let cells = (r.width() / 9.).clamp(1., 48.).floor() as usize;
    for i in 1..cells {
        let x = r.left() + r.width() * i as f32 / cells as f32;
        p.rect_filled(
            Rect::from_min_size(pos2(x, r.top()), vec2(1., r.height())),
            0,
            ui.visuals().panel_fill,
        );
    }
}

fn distribution(ui: &mut Ui, data: &[(&str, u64, Color32)]) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 7.), Sense::hover());
    let parts = data.iter().map(|&(_, n, c)| (n, c)).collect::<Vec<_>>();
    bar(ui, rect, &parts);
    ui.horizontal_wrapped(|ui| {
        for &(name, n, tone) in data {
            if n == 0 && data.len() > 2 {
                continue;
            }
            let text = RichText::new(format!("■ {name} {}", compact(n)))
                .color(tone)
                .size(13.);
            ui.label(text).on_hover_text(format!("{name}  {n}"));
        }
    });
}

pub(super) fn overview(ui: &mut Ui, c: Counts) {
    let cols = if ui.available_width() >= 560. { 4 } else { 2 };
    let width = ((ui.available_width() - ui.spacing().item_spacing.x * (cols - 1) as f32)
        / cols as f32)
        .floor();
    let tone = if c.failed > 0 {
        ui.visuals().warn_fg_color
    } else {
        accent(ui)
    };
    let tiles = [
        (
            Art::Network,
            tr("上游请求", "Attempts"),
            compact(c.requests),
            ink(ui),
            format!("{} · {}", tr("含重试", "Includes retries"), c.requests),
        ),
        (
            Art::Shield,
            tr("成功率", "Success rate"),
            rate(c),
            tone,
            tr(
                "成功数 ÷ 已判定成功或失败的请求",
                "Successful attempts divided by successes and failures",
            )
            .into(),
        ),
        (
            Art::Clock,
            tr("平均响应头", "Avg. headers"),
            latency(c),
            blue(ui),
            c.header_ms().map_or_else(
                || tr("暂无响应头", "No response headers yet").into(),
                |n| {
                    format!(
                        "{} · {n} ms",
                        tr("到响应头的平均耗时", "Mean time to response headers")
                    )
                },
            ),
        ),
        (
            Art::Chip,
            "Tokens",
            if c.reported > 0 {
                compact(c.tokens)
            } else {
                "—".into()
            },
            accent(ui),
            format!(
                "{} · {} / {}  ·  {} tokens",
                tr("已报告用量", "Usage reports"),
                c.reported,
                c.requests,
                c.tokens
            ),
        ),
    ];
    for group in tiles.chunks(cols) {
        ui.horizontal(|ui| {
            for (art, label, value, tone, tip) in group {
                tile(ui, width, *art, label, value.clone(), *tone, tip.clone())
            }
        });
    }
    if c.requests == 0 {
        ui.weak(tr(
            "聚合路由收到请求后，这里会显示统计。",
            "Metrics appear after a routed request.",
        ));
        return;
    }
    ui.add_space(4.);
    let outcome = [
        (tr("成功", "OK"), c.ok, accent(ui)),
        (tr("失败", "Failed"), c.failed, ui.visuals().error_fg_color),
        (
            tr("进行中", "In flight"),
            c.running(),
            ui.visuals().warn_fg_color,
        ),
        (tr("取消", "Cancelled"), c.cancelled, muted(ui)),
        (tr("未判定", "Unknown"), c.unknown, blue(ui)),
    ];
    let usage = [
        (tr("输入", "Input"), c.input, blue(ui)),
        (tr("输出", "Output"), c.output, accent(ui)),
    ];
    if c.reported > 0 && (c.input > 0 || c.output > 0) {
        if ui.available_width() >= 540. {
            ui.columns(2, |cols| {
                distribution(&mut cols[0], &outcome);
                distribution(&mut cols[1], &usage);
            });
        } else {
            distribution(ui, &outcome);
            distribution(ui, &usage);
        }
    } else {
        distribution(ui, &outcome);
    }
}

pub(super) fn health(ui: &mut Ui, health: &[Health]) {
    crate::widgets::card(ui, |ui| {
        for h in health {
            let ready = if h.down_secs > 0 {
                0
            } else {
                h.keys.saturating_sub(h.cooling)
            };
            let tone = if ready == 0 {
                ui.visuals().error_fg_color
            } else if h.cooling > 0 {
                ui.visuals().warn_fg_color
            } else {
                accent(ui)
            };
            let status = if h.down_secs > 0 {
                format!("{} · {} s", tr("线路冷却", "Cooldown"), h.down_secs)
            } else {
                format!("{}  {ready}/{}", tr("可用密钥", "Available keys"), h.keys)
            };
            let (r, res) = ui.allocate_exact_size(vec2(ui.available_width(), 34.), Sense::hover());
            let split = r.right() - r.width().min(355.) * 0.48;
            let meter = if r.width() > 395. { 100. } else { 0. };
            label_at(ui, r.with_max_x(split - meter - 8.), &h.name, 15., ink(ui));
            if meter > 0. {
                let gauge = Rect::from_center_size(
                    pos2(split - meter * 0.5 - 5., r.center().y),
                    vec2(meter - 14., 7.),
                );
                bar(
                    ui,
                    gauge,
                    &[
                        (ready as u64, tone),
                        ((h.keys - ready) as u64, muted(ui).gamma_multiply(0.32)),
                    ],
                );
            }
            label_at(ui, r.with_min_x(split), &status, 13.5, tone);
            res.on_hover_text(format!("{}\n{status}", h.name));
            if h.cooling > 0 {
                ui.small(format!(
                    "{} {}  ·  {} {} s",
                    tr("冷却密钥", "Cooling keys"),
                    h.cooling,
                    tr("最早恢复", "Next key retry"),
                    h.next_key_secs
                ));
            }
        }
    });
}

pub(super) fn routes(ui: &mut Ui, rows: &[Row], total: u64) {
    crate::widgets::card(ui, |ui| {
        let narrow = ui.available_width() < 570.;
        let muted = muted(ui);
        if !narrow {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 19.), Sense::hover());
            for (x, w, title) in [
                (
                    30.,
                    r.width() - 391.,
                    tr("供应商 / 模型", "Provider / model"),
                ),
                (r.width() - 351., 149., tr("请求占比", "Attempt share")),
                (r.width() - 194., 84., tr("成功率", "Success")),
                (r.width() - 104., 104., tr("响应头", "Headers")),
            ] {
                label_at(
                    ui,
                    r.with_min_x(r.left() + x).with_max_x(r.left() + x + w),
                    title,
                    12.5,
                    muted,
                );
            }
        }
        for row in rows {
            let c = row.counts;
            let name = format!("{}  /  {}", row.provider, row.model);
            let id = ui.id().with(("route-detail", &row.provider, &row.model));
            let (r, response) = ui.allocate_exact_size(
                vec2(ui.available_width(), if narrow { 60. } else { 42. }),
                Sense::click(),
            );
            if response.clicked() {
                toggle(ui, id);
            }
            let open = expanded(ui, id);
            let status = if c.failed > 0 {
                ui.visuals().error_fg_color
            } else if c.ok > 0 {
                accent(ui)
            } else {
                muted
            };
            let heat = ui.ctx().animate_bool(
                id.with("hover"),
                response.hovered() || response.has_focus() || open,
            );
            if heat > 0. {
                crate::widgets::panel(
                    ui.painter(),
                    r,
                    accent(ui).gamma_multiply(0.085 * heat),
                    Stroke::NONE,
                );
            }
            let caption = if narrow {
                r.with_max_y(r.top() + 28.)
            } else {
                r.with_max_x(r.right() - 359.)
            };
            let icon = if open {
                Icon::ChevronDown
            } else {
                Icon::ChevronRight
            };
            ui.painter().text(
                caption.left_center() + vec2(13., 0.),
                Align2::CENTER_CENTER,
                char::from(icon),
                FontId::new(15., FontFamily::Name("icons".into())),
                accent(ui),
            );
            label_at(ui, caption.with_min_x(r.left() + 30.), &name, 15., ink(ui));
            let share = if total > 0 {
                c.requests as f64 / total as f64
            } else {
                0.
            };
            let label = format!("{}  ·  {:.0}%", compact(c.requests), share * 100.);
            if narrow {
                let text = format!(
                    "{} {}   ·   {} {}   ·   {}",
                    tr("请求", "Attempts"),
                    compact(c.requests),
                    tr("成功", "OK"),
                    rate(c),
                    latency(c)
                );
                label_at(
                    ui,
                    r.with_min_x(r.left() + 30.)
                        .with_min_y(r.top() + 26.)
                        .with_max_y(r.bottom() - 6.),
                    &text,
                    13.,
                    status,
                );
            } else {
                label_at(
                    ui,
                    r.with_min_x(r.right() - 351.)
                        .with_max_x(r.right() - 202.)
                        .with_max_y(r.bottom() - 11.),
                    &label,
                    14.,
                    ink(ui),
                );
                label_at(
                    ui,
                    r.with_min_x(r.right() - 194.).with_max_x(r.right() - 110.),
                    &rate(c),
                    14.,
                    status,
                );
                label_at(
                    ui,
                    r.with_min_x(r.right() - 104.),
                    &latency(c),
                    14.,
                    blue(ui),
                );
            }
            let gauge = if narrow {
                r.with_min_x(r.left() + 30.).with_min_y(r.bottom() - 4.)
            } else {
                Rect::from_min_size(r.right_bottom() - vec2(351., 12.), vec2(137., 5.))
            };
            bar(
                ui,
                gauge,
                &[
                    (c.requests, blue(ui)),
                    (total.saturating_sub(c.requests), muted.gamma_multiply(0.14)),
                ],
            );
            response
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(format!(
                    "{name}\n{} {label}\n{}",
                    tr("请求", "Attempts"),
                    tr("点击查看明细", "Click to inspect attempts")
                ));
            if open {
                counts(ui, c);
            }
        }
    });
}

#[test]
fn rates_ignore_cancelled_pending_and_unknown_and_never_round_a_failure_to_100() {
    let mut c = Counts::default();
    c.requests = 10000;
    c.cancelled = 1;
    c.unknown = 1;
    assert_eq!(rate(c), "—");
    c.ok = 3;
    c.failed = 1;
    assert_eq!(rate(c), "75.0%");
    c.ok = 9000;
    assert_eq!(rate(c), ">99.9%");
}
