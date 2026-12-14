use super::*;

struct Request<'a> {
    raw: &'a str,
    caption: &'a str,
    http: Option<u16>,
    ms: u64,
}

impl<'a> Request<'a> {
    fn parse(raw: &'a str) -> Self {
        // Only the trailing fields have a fixed grammar. A provider or model
        // name can itself contain dots, Unicode, or the separator.
        let split = || {
            let (rest, delay) = raw.rsplit_once("  ·  ")?;
            let (caption, status) = rest.rsplit_once("  ·  ")?;
            let ms = delay.strip_suffix(" ms")?.parse().ok()?;
            let code = status
                .parse::<u16>()
                .ok()
                .filter(|c| (100..=599).contains(c))?;
            Some(Self {
                raw,
                caption,
                http: Some(code),
                ms,
            })
        };
        split().unwrap_or(Self {
            raw,
            caption: raw,
            http: None,
            ms: 0,
        })
    }

    fn error(&self) -> bool {
        self.http.is_some_and(|code| code >= 400)
    }

    fn tint(&self, ui: &Ui) -> Color32 {
        match self.http {
            Some(200..=299) => accent(ui),
            Some(429 | 408) => ui.visuals().warn_fg_color,
            Some(400..=599) => ui.visuals().error_fg_color,
            _ => muted(ui),
        }
    }
}

fn timeline(ui: &mut Ui, items: &[Request<'_>]) {
    let max = items.iter().map(|e| e.ms).max().unwrap_or(0);
    if items.len() < 2 || max == 0 {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        ui.small(tr(
            "响应头耗时 · 从旧到新",
            "Response headers · oldest to newest",
        ));
        ui.small(format!("{}  {max} ms", tr("最高", "Peak")));
    });
    let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), 46.), Sense::hover());
    let step = (r.width() / items.len() as f32).min(24.);
    let pointer = response.hover_pos();
    for (i, event) in items.iter().rev().enumerate() {
        let h = (r.height() * event.ms as f32 / max as f32).max(2.);
        let x = r.left() + i as f32 * step;
        let slot = r.with_min_x(x).with_max_x(x + step);
        let hot = pointer.is_some_and(|p| slot.contains(p));
        let bar = slot.shrink2(vec2((step * 0.15).min(1.5), 0.));
        let tone = event.tint(ui);
        ui.painter()
            .rect_filled(bar, 0, tone.gamma_multiply(if hot { 0.19 } else { 0.05 }));
        ui.painter().rect_filled(
            bar.with_min_y(r.bottom() - h),
            0,
            tone.gamma_multiply(if hot { 1. } else { 0.73 }),
        );
    }
    if let Some(p) = pointer {
        let index = ((p.x - r.left()) / step) as usize;
        if let Some(event) = items.iter().rev().nth(index) {
            response.on_hover_text(event.raw);
        }
    }
}

pub(super) fn show(ui: &mut Ui, events: &[String]) {
    let key = ui.id().with("filter-route-events");
    let (mut query, mut errors) = ui
        .data(|d| d.get_temp::<(String, bool)>(key))
        .unwrap_or_default();
    let before = errors;
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        ui.strong(tr("最近请求", "Recent requests"));
        if !events.is_empty() {
            let width = ui.max_rect().width().clamp(160., 260.) - 20.;
            changed = ui
                .add(
                    crate::widgets::TextEdit::singleline(&mut query)
                        .desired_width(width)
                        .hint_text(tr(
                            "搜索模型、供应商或状态码",
                            "Filter by route or HTTP code",
                        )),
                )
                .changed();
            ui.pixel_checkbox(&mut errors, tr("仅错误", "Errors only"));
        }
    });
    if events.is_empty() {
        ui.weak(tr("当前日志为空", "The request log is empty"));
        return;
    }
    let needle = query.trim().to_lowercase();
    let reset = changed || errors != before;
    if reset {
        ui.data_mut(|d| {
            d.insert_temp(key, (query, errors));
        });
    }
    let items = events
        .iter()
        .filter(|s| needle.is_empty() || s.to_lowercase().contains(&needle))
        .map(|s| Request::parse(s))
        .filter(|e| !errors || e.error())
        .collect::<Vec<_>>();
    if items.is_empty() {
        ui.weak(tr("没有符合条件的请求", "No matching requests"));
        return;
    }
    crate::widgets::card(ui, |ui| {
        timeline(ui, &items);
        let title = format!("{} · {}", tr("最新在前", "Newest first"), items.len());
        if reset {
            let page = ui.id().with("route_events");
            ui.data_mut(|d| d.insert_temp(page, 0usize));
        }
        let range = page(ui, "route_events", &title, items.len(), 10);
        for event in &items[range] {
            ui.horizontal(|ui| {
                let tone = event.tint(ui);
                if let Some(http) = event.http {
                    let (r, _) = ui.allocate_exact_size(vec2(47., 24.), Sense::hover());
                    crate::widgets::panel(ui.painter(), r, tone.gamma_multiply(0.1), Stroke::NONE);
                    ui.painter().text(
                        r.center(),
                        Align2::CENTER_CENTER,
                        http.to_string(),
                        FontId::monospace(13.),
                        tone,
                    );
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if tool(ui, Icon::Copy, tr("复制请求记录", "Copy log entry")).clicked() {
                        ui.ctx().copy_text(event.raw.to_owned());
                    }
                    if event.http.is_some() {
                        ui.monospace(format!("{} ms", event.ms));
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add(Label::new(event.caption).truncate())
                            .on_hover_text(event.raw);
                    });
                });
            });
        }
    });
}

#[test]
fn log_rows_preserve_provider_separators_and_unrecognized_formats() {
    let row = Request::parse("团队  ·  East  ·  模型  ·  Key 2  ·  429  ·  213 ms");
    assert_eq!(row.caption, "团队  ·  East  ·  模型  ·  Key 2");
    assert_eq!(row.ms, 213);
    assert!(row.error());
    let unknown = Request::parse("Future log format");
    assert_eq!(unknown.caption, unknown.raw);
    assert!(!unknown.error());
}
