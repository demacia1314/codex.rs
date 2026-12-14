use super::*;
use crate::gateway::stats::{Counts, Snapshot};
use std::sync::Arc;

mod charts;
mod requests;

struct Dashboard {
    updated: Instant,
    snapshot: Snapshot,
    events: Vec<String>,
}

fn cache_id() -> Id {
    Id::new("route-dashboard")
}

pub(super) fn invalidate(ctx: &Context) {
    ctx.data_mut(|d| d.remove::<Arc<Dashboard>>(cache_id()));
    ctx.request_repaint();
}

// The worker publishes at most one sample per second. Avoid fetching, cloning
// and decoding the entire book on every frame of a hover or scroll animation.
fn dashboard(ctx: &Context, gateway: &Gateway) -> Option<Arc<Dashboard>> {
    let previous = ctx.data(|d| d.get_temp::<Arc<Dashboard>>(cache_id()));
    let interval = Duration::from_secs(1);
    if let Some(remaining) = previous
        .as_ref()
        .and_then(|old| interval.checked_sub(old.updated.elapsed()))
    {
        ctx.request_repaint_after(remaining);
        return previous;
    }
    let Some(snapshot) = gateway.route_stats() else {
        // While the router is busy, retain the last frame and scroll position.
        ctx.request_repaint_after(Duration::from_millis(60));
        return previous;
    };
    let fresh = Dashboard {
        updated: Instant::now(),
        snapshot,
        events: gateway.events(),
    };
    #[cfg(feature = "ui-smoke")]
    let fresh = if std::env::var("VIEW").as_deref() == Ok("stats")
        && fresh
            .snapshot
            .rows
            .iter()
            .any(|r| r.provider == "Development")
    {
        example_requests(fresh)
    } else {
        fresh
    };
    let current = Arc::new(fresh);
    ctx.data_mut(|d| d.insert_temp(cache_id(), Arc::clone(&current)));
    ctx.request_repaint_after(interval);
    Some(current)
}

#[cfg(any(test, feature = "ui-smoke"))]
fn example_requests(mut book: Dashboard) -> Dashboard {
    use crate::gateway::stats::Health;
    book.snapshot.health = vec![
        Health {
            name: "Development".into(),
            keys: 3,
            cooling: 1,
            down_secs: 0,
            next_key_secs: 24,
        },
        Health {
            name: "Local".into(),
            keys: 1,
            cooling: 0,
            down_secs: 0,
            next_key_secs: 0,
        },
    ];
    // Mirror the two totals in Gateway::example_stats, newest request first.
    book.events = (0..51)
        .map(|i| {
            let (provider, model, ms) = if i % 4 == 0 || i == 50 {
                ("Local", "review", 91 + (i * 7) % 79)
            } else {
                ("Development", "coding", 219 + (i * 79) % 345)
            };
            let status = if i == 5 { 429 } else { 200 };
            format!("{provider}  ·  {model}  ·  Key 1  ·  {status}  ·  {ms} ms")
        })
        .collect();
    book
}

fn metric(ui: &mut Ui, title: &str, number: impl std::fmt::Display, color: Color32) {
    let font = TextStyle::Body.resolve(ui.style());
    let mut job = eframe::egui::text::LayoutJob::default();
    job.append(title, 0.0, TextFormat::simple(font.clone(), muted(ui)));
    job.append(&number.to_string(), 5.0, TextFormat::simple(font, color));
    let galley = WidgetText::from(job).into_galley(
        ui,
        Some(TextWrapMode::Extend),
        f32::INFINITY,
        TextStyle::Body,
    );
    let (rect, _) = ui.allocate_exact_size(
        vec2(galley.size().x + 16., galley.size().y + 9.),
        Sense::hover(),
    );
    crate::widgets::panel(
        ui.painter(),
        rect,
        color.gamma_multiply(0.055),
        Stroke::new(1_f32, color.gamma_multiply(0.12)),
    );
    ui.painter()
        .galley(rect.center() - galley.size() * 0.5, galley, ink(ui));
}

fn page(ui: &mut Ui, key: &str, title: &str, len: usize, size: usize) -> std::ops::Range<usize> {
    let pages = len.div_ceil(size);
    let id = ui.id().with(key);
    let mut index = ui
        .data(|data| data.get_temp::<usize>(id))
        .unwrap_or_default()
        .min(pages.saturating_sub(1));
    ui.horizontal_wrapped(|ui| {
        ui.strong(title);
        if pages > 1 {
            if ui
                .add_enabled(
                    index > 0,
                    crate::widgets::Button::new(tr("上一页", "Previous")),
                )
                .clicked()
            {
                index = index.saturating_sub(1);
            }
            ui.weak(format!("{} / {}", index + 1, pages));
            if ui
                .add_enabled(
                    index + 1 < pages,
                    crate::widgets::Button::new(tr("下一页", "Next")),
                )
                .clicked()
            {
                index += 1;
            }
        }
    });
    ui.data_mut(|data| data.insert_temp(id, index));
    index * size..((index + 1) * size).min(len)
}

fn counts(ui: &mut Ui, stats: Counts) {
    let normal = ui.visuals().text_color();
    let bad = ui.visuals().error_fg_color;
    ui.horizontal_wrapped(|ui| {
        metric(ui, tr("请求", "Attempts"), stats.requests, normal);
        metric(ui, tr("成功", "OK"), stats.ok, accent(ui));
        metric(
            ui,
            tr("失败", "Failed"),
            stats.failed,
            if stats.failed > 0 { bad } else { normal },
        );
        if stats.running() > 0 {
            metric(
                ui,
                tr("进行中", "In flight"),
                stats.running(),
                ui.visuals().warn_fg_color,
            );
        }
        if stats.cancelled > 0 {
            metric(ui, tr("取消", "Cancelled"), stats.cancelled, normal);
        }
        if stats.unknown > 0 {
            metric(ui, tr("未判定", "Unknown"), stats.unknown, normal);
        }
        if let Some(ms) = stats.header_ms() {
            metric(
                ui,
                tr("平均响应头", "Avg. headers"),
                format!("{ms} ms"),
                normal,
            );
        }
    });
    ui.horizontal_wrapped(|ui| {
        if stats.sse_ok + stats.sse_failed > 0 {
            metric(
                ui,
                tr("流式完成", "Streams completed"),
                stats.sse_ok,
                normal,
            );
            metric(
                ui,
                tr("流式异常", "Streams failed"),
                stats.sse_failed,
                if stats.sse_failed > 0 { bad } else { normal },
            );
        }
        if stats.reported > 0 {
            metric(ui, "Tokens", stats.tokens, accent(ui));
            if stats.input > 0 || stats.output > 0 {
                metric(ui, tr("输入", "Input"), stats.input, normal);
                metric(ui, tr("输出", "Output"), stats.output, normal);
            }
            metric(ui, tr("返回用量", "Usage reports"), stats.reported, normal);
        } else if stats.requests > 0 {
            ui.weak(tr("上游尚未返回用量", "No usage reported by upstream"));
        }
    });
}

pub(super) fn show(ui: &mut Ui, gateway: &Gateway, chat: &Chat) {
    let Some(book) = dashboard(ui.ctx(), gateway) else {
        ui.weak(tr("正在更新路由统计…", "Updating route statistics…"));
        return;
    };
    let snapshot = &book.snapshot;
    crate::widgets::card(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.strong(tr("本次运行", "This session"));
            if ui.pixel_small_button(tr("统计明细", "Details")).clicked() {
                charts::toggle(ui, Id::new("total-route-detail"));
            }
            if !snapshot.rows.is_empty()
                && ui
                    .pixel_small_button(tr("清空统计", "Reset stats"))
                    .on_hover_text(tr(
                        "保留冷却时间和请求日志。",
                        "Keep cooldowns and the request log.",
                    ))
                    .clicked()
            {
                gateway.clear_route_stats();
                chat.worker_request("clearStats");
                invalidate(ui.ctx());
            }
        });
        charts::overview(ui, snapshot.total);
        if charts::expanded(ui, Id::new("total-route-detail")) {
            counts(ui, snapshot.total);
            ui.weak(tr(
                "切换供应商或密钥后重试会再计一次。仅统计最近 128 组供应商和模型。",
                "Each retry counts separately. Totals cover the 128 most recently used provider and model pairs.",
            ));
        }
    });
    if !snapshot.health.is_empty() {
        ui.add_space(6.0);
        let range = page(
            ui,
            "route_availability",
            tr("路由状态", "Route availability"),
            snapshot.health.len(),
            6,
        );
        charts::health(ui, &snapshot.health[range]);
    }
    if !snapshot.rows.is_empty() {
        ui.add_space(6.0);
        let range = page(
            ui,
            "route_models",
            tr("按供应商和上游模型", "By provider and upstream model"),
            snapshot.rows.len(),
            4,
        );
        charts::routes(ui, &snapshot.rows[range], snapshot.total.requests);
    }
    ui.add_space(8.0);
    ui.separator();
    requests::show(ui, &book.events);
}

#[test]
fn dashboard_cards_and_request_filters_fit_narrow_and_wide_panels() {
    let ctx = Context::default();
    fonts(&ctx);
    let mut total = Counts::default();
    total.requests = 51;
    total.ok = 50;
    total.failed = 1;
    total.reported = 50;
    total.input = 189332;
    total.output = 38047;
    total.tokens = total.input + total.output;
    let row = serde_json::from_value(serde_json::json!({
        "key":1, "serial":1, "provider":"翻译项目 / A shared route with an unusually long name",
        "model":"long-model-name-2026", "counts": total
    }))
    .unwrap();
    let book = example_requests(Dashboard {
        updated: Instant::now(),
        snapshot: Snapshot {
            rows: vec![row],
            total,
            health: vec![],
        },
        events: vec![],
    });
    for (dark, width) in [(true, 335_f32), (false, 760.)] {
        ctx.set_visuals(if dark {
            Visuals::dark()
        } else {
            Visuals::light()
        });
        let _ = ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 3000.))),
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    crate::widgets::card(ui, |ui| charts::overview(ui, total));
                    charts::health(ui, &book.snapshot.health);
                    charts::routes(ui, &book.snapshot.rows, total.requests);
                    requests::show(ui, &book.events);
                    assert!(
                        ui.min_rect().width() <= width + 1.,
                        "{width}: {:?}",
                        ui.min_rect()
                    );
                });
            },
        );
    }
}
