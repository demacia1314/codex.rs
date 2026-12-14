use super::*;
use crate::gateway::stats::Counts;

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
    let Some(snapshot) = gateway.route_stats() else {
        ui.ctx().request_repaint_after(Duration::from_millis(50));
        ui.weak(tr("正在更新路由统计…", "Updating route statistics…"));
        return;
    };
    ui.ctx().request_repaint_after(Duration::from_secs(1));
    crate::widgets::card(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.strong(tr("本次运行", "This session"));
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
                ui.ctx().request_repaint();
            }
        });
        counts(ui, snapshot.total);
        ui.weak(tr(
        "按上游请求计数，切换供应商或密钥会另计一次。仅保留最近 128 组供应商和模型。",
        "Each upstream attempt counts separately. The most recent 128 provider and model pairs are retained.",
    ));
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
        for health in &snapshot.health[range] {
            ui.horizontal_wrapped(|ui| {
                let blocked = health.down_secs > 0 || health.cooling >= health.keys;
                let color = if blocked {
                    ui.visuals().error_fg_color
                } else if health.cooling > 0 {
                    ui.visuals().warn_fg_color
                } else {
                    accent(ui)
                };
                ui.label(icon(Icon::CircleDot, 12.0).color(color));
                ui.label(&health.name);
                if health.down_secs > 0 {
                    ui.colored_label(
                        color,
                        format!(
                            "{} {} s",
                            tr("供应商冷却", "Provider cooldown"),
                            health.down_secs
                        ),
                    );
                } else {
                    ui.colored_label(
                        color,
                        format!(
                            "{} {}/{}",
                            tr("可用密钥", "Keys available"),
                            health.keys.saturating_sub(health.cooling),
                            health.keys
                        ),
                    );
                }
                if health.cooling > 0 {
                    ui.weak(format!(
                        "{} {}  ·  {} {} s",
                        tr("冷却中", "Cooling"),
                        health.cooling,
                        tr("最早恢复", "Next retry"),
                        health.next_key_secs
                    ));
                }
            });
        }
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
        for row in &snapshot.rows[range] {
            ui.add_space(4.0);
            crate::widgets::card(ui, |ui| {
                ui.horizontal(|ui| {
                    let (slot, _) = ui.allocate_exact_size(Vec2::splat(24.), Sense::hover());
                    pixel::paint(ui, Art::Chip, slot.center(), 21., 0.);
                    ui.label(
                        RichText::new(format!("{}  /  {}", row.provider, row.model))
                            .color(accent(ui))
                            .strong(),
                    );
                });
                counts(ui, row.counts);
            });
        }
    }
    ui.add_space(8.0);
    ui.separator();
    ui.strong(tr("最近请求", "Recent requests"));
}
