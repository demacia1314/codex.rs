use super::*;
use crate::chat::quota::{LIMITS, Quota, THREAD, USAGE};
use serde_json::Value;

mod activity;
mod dashboard;

fn local(timestamp: i64) -> Option<chrono::DateTime<chrono::Local>> {
    chrono::DateTime::from_timestamp(timestamp, 0).map(|v| v.with_timezone(&chrono::Local))
}
fn date(val: Option<i64>) -> String {
    val.and_then(local)
        .map(|d| d.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_else(|| tr("未提供", "Not reported").into())
}
pub(super) fn period(mins: Option<u64>) -> String {
    match mins {
        Some(300) => tr("5 小时", "5 hours").into(),
        Some(10080) => tr("每周", "Weekly").into(),
        Some(n) if n > 0 && n % 1440 == 0 => format!("{} {}", n / 1440, tr("天", "days")),
        Some(n) if n > 0 && n % 60 == 0 => format!("{} {}", n / 60, tr("小时", "hours")),
        Some(n) if n > 0 => format!("{n} min"),
        _ => tr("额度", "Limit").into(),
    }
}
pub(super) fn reset_at(window: &Value) -> String {
    let Some(t) = window["resetsAt"].as_i64().and_then(local) else {
        return String::new();
    };
    let minutes = (t - chrono::Local::now()).num_seconds();
    if minutes <= 0 {
        return tr("等待新数据", "Awaiting update").into();
    }
    let mins = (minutes + 59) / 60;
    let remaining = if mins >= 1440 {
        format!("{}d {}h", mins / 1440, (mins / 60) % 24)
    } else if mins >= 60 {
        format!("{}h {}m", mins / 60, mins % 60)
    } else {
        format!("{mins}m")
    };
    format!(
        "{} {}  ·  {remaining}",
        tr("重置", "Resets"),
        t.format("%m-%d %H:%M")
    )
}

fn meter(ui: &mut Ui, pct: f64, color: Color32) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 7.), Sense::hover());
    let cells = (r.width() / 8.).floor().max(1.);
    let pitch = r.width() / cells;
    let level = cells * pct as f32 / 100.;
    for i in 0..cells as usize {
        let x = i as f32;
        let part = (level - x).clamp(0., 1.);
        let start = r.left_top() + vec2(pitch * x, 0.);
        ui.painter().rect_filled(
            Rect::from_min_size(start, vec2(pitch - 1.5, r.height())),
            0,
            ink(ui).gamma_multiply(0.13),
        );
        if part > 0. {
            ui.painter().rect_filled(
                Rect::from_min_size(start, vec2((pitch - 1.5) * part, r.height())),
                0,
                color,
            );
        }
    }
}

#[derive(Clone, Copy, Default)]
struct CardState {
    bounds: Option<Rect>,
    close_at: f64,
    dismissed: bool,
    frame: u64,
}

// A tooltip tied to the trigger disappears on the way to its own action.
// Keep a real foreground layer while crossing the small gap or reading it.
pub(super) fn hover_card(
    trigger: &Response,
    width: f32,
    force: bool,
    content: impl FnOnce(&mut Ui) -> bool,
) -> bool {
    let ctx = &trigger.ctx;
    let id = trigger.id.with("account-details");
    let frame = ctx.cumulative_frame_nr();
    let mut state = ctx
        .data(|d| d.get_temp::<CardState>(id))
        .filter(|s| frame.saturating_sub(s.frame) <= 1)
        .unwrap_or_default();
    let (pos, now, escape, pressed) = ctx.input(|i| {
        (
            i.pointer.hover_pos(),
            i.time,
            i.key_pressed(Key::Escape),
            i.pointer.any_pressed(),
        )
    });
    let at_trigger = trigger.hovered() || trigger.has_focus();
    if !at_trigger && state.bounds.is_none() {
        if state.dismissed {
            ctx.data_mut(|d| d.remove::<CardState>(id));
        }
        if !force {
            return false;
        }
    }
    let pointer_inside = state.bounds.is_some_and(|r| {
        pos.is_some_and(|p| {
            r.expand(2.).contains(p)
                || (r.expand(7.).contains(p) && trigger.rect.expand(7.).contains(p))
        })
    });
    let dismiss = escape || trigger.clicked() || (pressed && !trigger.hovered() && !pointer_inside);
    let keep = trigger.hovered() || trigger.gained_focus() || pointer_inside || force;
    if dismiss || state.dismissed || (!keep && now >= state.close_at) {
        ctx.data_mut(|d| {
            d.insert_temp(
                id,
                CardState {
                    dismissed: dismiss || state.dismissed,
                    frame,
                    ..Default::default()
                },
            )
        });
        return false;
    }
    if keep {
        state.close_at = now + 0.24;
    } else {
        ctx.request_repaint_after(Duration::from_secs_f64(state.close_at - now));
    }
    let style = ctx.style();
    let tint = style.visuals.selection.bg_fill;
    let width = width.min((ctx.content_rect().width() - 40.).max(1.));
    let align = if trigger.rect.center().x > ctx.content_rect().center().x {
        eframe::emath::RectAlign::TOP_END
    } else {
        eframe::emath::RectAlign::TOP_START
    };
    let card = Popup::from_response(trigger)
        .id(id.with("popup"))
        .align(align)
        .gap(6.)
        .width(width + 26.)
        .open(true)
        .frame(
            Frame::popup(&style)
                .corner_radius(5)
                .inner_margin(12)
                .fill(style.visuals.panel_fill.lerp_to_gamma(tint, 0.045))
                .stroke(Stroke::new(1.0_f32, style.visuals.window_stroke.color)),
        )
        .show(|ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 6.;
            ui.style_mut().interaction.selectable_labels = false;
            content(ui)
        });
    let clicked = card.as_ref().is_some_and(|c| c.inner);
    state.frame = frame;
    state.bounds = card.map(|c| c.response.rect);
    if clicked {
        state.dismissed = true;
        state.bounds = None;
    }
    ctx.data_mut(|d| d.insert_temp(id, state));
    clicked
}

pub(super) fn card_action(ui: &mut Ui, label: &str) -> bool {
    let tint = accent(ui);
    ui.add_sized(
        [ui.available_width(), 30.],
        Button::new(RichText::new(label).color(tint).strong())
            .fill(tint.gamma_multiply(0.10))
            .stroke(Stroke::new(1.0_f32, tint.gamma_multiply(0.35)))
            .corner_radius(3),
    )
    .on_hover_cursor(CursorIcon::PointingHand)
    .clicked()
}

pub(super) fn account_card(ui: &mut Ui, chat: &Chat, logged: bool) -> bool {
    let q = &chat.quota;
    ui.spacing_mut().item_spacing.y = 6.;
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(Vec2::splat(33.), Sense::hover());
        pixel::paint(ui, Art::Avatar, r.center(), 32., 0.);
        ui.vertical(|ui| {
            let title = if !logged {
                tr("未登录", "Signed out")
            } else if chat.account.is_empty() {
                tr("已登录", "Signed in")
            } else {
                &chat.account
            };
            ui.add(Label::new(RichText::new(title).size(15.).strong()).wrap());
            if logged {
                ui.horizontal_wrapped(|ui| {
                    if !q.plan.is_empty() {
                        Frame::NONE
                            .inner_margin(Margin::symmetric(6, 2))
                            .corner_radius(3)
                            .fill(accent(ui).gamma_multiply(0.13))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(q.plan.to_uppercase())
                                        .monospace()
                                        .size(12.)
                                        .color(accent(ui)),
                                );
                            });
                    }
                    if !q.workspace.is_empty() {
                        ui.weak(short(&q.workspace, 22));
                    }
                });
            }
        });
    });
    if logged {
        if q.windows().next().is_some() {
            ui.separator();
        }
        for w in q.windows() {
            let Some(pct) = Quota::remaining(w) else {
                continue;
            };
            let tint = if pct < 10. {
                ui.visuals().error_fg_color
            } else if pct < 25. {
                ui.visuals().warn_fg_color
            } else {
                accent(ui)
            };
            ui.horizontal(|ui| {
                ui.strong(period(w["windowDurationMins"].as_u64()));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.colored_label(tint, format!("{pct:.0}% {}", tr("剩余", "left")));
                });
            });
            meter(ui, pct, tint);
            let reset = reset_at(w);
            if !reset.is_empty() {
                ui.small(reset);
            }
        }
        if q.available().is_some() || q.until.is_some() {
            ui.separator();
        }
        if let Some(count) = q.available() {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::splat(18.), Sense::hover());
                pixel::paint(ui, Art::Star, r.center(), 17., 0.);
                ui.label(tr("重置卡", "Limit resets"));
                ui.colored_label(accent(ui), format!("× {count}"));
            });
            if let Some(exp) = q.cards().first().and_then(|c| c["expiresAt"].as_i64()) {
                ui.small(format!(
                    "{}  {}",
                    tr("最近到期", "Next expiry"),
                    date(Some(exp))
                ));
            }
        }
        if q.until.is_some() {
            ui.small(format!(
                "{}  {}",
                tr("会员到期", "Plan ends"),
                date(q.until)
            ));
        }
    }
    ui.separator();
    card_action(
        ui,
        if logged {
            tr("管理账号", "Manage account")
        } else if chat.login.is_some() {
            tr("继续登录 ChatGPT", "Continue signing in")
        } else {
            tr("登录 ChatGPT", "Sign in to ChatGPT")
        },
    )
}

fn breakdown(ui: &mut Ui, data: &Value) {
    for (key, caption, unit) in [
        (
            "nativeUsageUsdMicros",
            tr("服务端美元用量", "Reported USD usage"),
            "USD",
        ),
        (
            "estimatedUsageUsdMicros",
            tr("预估金额", "Estimated cost"),
            "USD",
        ),
        (
            "estimatedUsageCreditsMicros",
            tr("预估积分", "Estimated credits"),
            "credits",
        ),
    ] {
        if let Some(n) = data[key].as_i64() {
            ui.label(format!("{caption}  {:.4} {unit}", n as f64 / 1_000_000.));
        }
    }
    for g in data["groups"].as_array().into_iter().flatten() {
        ui.horizontal_wrapped(|ui| {
            for key in ["model", "reasoningEffort", "speed"] {
                if let Some(v) = g[key].as_str() {
                    ui.strong(v);
                }
            }
            for (key, label) in [
                ("inputTokens", tr("输入", "Input")),
                ("cachedInputTokens", tr("缓存", "Cached")),
                ("outputTokens", tr("输出", "Output")),
                ("totalTokens", tr("总计", "Total")),
            ] {
                if let Some(n) = g[key].as_u64() {
                    ui.weak(format!("{label} {n}"));
                }
            }
        });
    }
}
impl App {
    pub(super) fn quota_panel(&mut self, ui: &mut Ui) {
        if !self.chat.quota.active {
            ui.weak(tr(
                "ChatGPT 登录后可查看账号额度。聚合供应商单独计量。",
                "Sign in to ChatGPT to see account limits. Pooled providers meter separately.",
            ));
            return;
        }
        let usage_pending = self.chat.waiting(USAGE);
        let pending = self.chat.waiting(LIMITS) || usage_pending;
        let q = &self.chat.quota;
        let refresh =
            preferences::settings_card(ui, |ui| dashboard::limits(ui, q, pending, self.chat.pool));
        ui.add_space(6.);
        preferences::settings_card(ui, |ui| activity::show(ui, q, usage_pending));
        let mut thread = false;
        if !self.chat.pool && !self.chat.active.id.is_empty() {
            if self.chat.waiting(THREAD) {
                ui.spinner();
            } else {
                thread = ui
                    .pixel_small_button(tr("查询本会话用量", "Check this thread’s usage"))
                    .clicked();
            }
            if self.chat.active.id == q.thread {
                if q.thread_failed {
                    ui.weak(tr(
                        "未返回该会话的计量明细",
                        "No usage breakdown for this thread",
                    ));
                } else {
                    breakdown(ui, &q.breakdown);
                }
            }
        }
        self.chat.sync_quota(true, refresh);
        if thread {
            self.chat.thread_usage();
        }
        ui.ctx().request_repaint_after(Duration::from_secs(60));
    }
}

#[test]
fn account_hover_survives_the_gap_allows_clicks_and_dismisses_on_leave() {
    let ctx = Context::default();
    let run = |time, events| {
        let mut button = None;
        let mut clicked = false;
        let _ = ctx.run(
            RawInput {
                time: Some(time),
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(640., 480.))),
                events,
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                    let trigger = ui.interact(
                        Rect::from_min_size(pos2(16., 410.), vec2(32., 32.)),
                        Id::new("trigger"),
                        Sense::click(),
                    );
                    clicked = hover_card(&trigger, 240., false, |ui| {
                        ui.label("Weekly");
                        let r = ui.button("Manage account");
                        button = Some(r.rect.center());
                        r.clicked()
                    });
                });
            },
        );
        (button, clicked)
    };
    let at = |p| vec![Event::PointerMoved(p)];
    run(0., vec![]);
    run(0.02, at(pos2(32., 423.)));
    let (Some(button), false) = run(0.07, vec![]) else {
        panic!("hover failed")
    };
    assert!(run(0.14, at(pos2(32., 407.))).0.is_some());
    assert!(run(0.57, vec![]).0.is_some());
    assert!(run(0.64, at(button)).0.is_some());
    assert!(run(1.4, vec![]).0.is_some());
    let press = |pressed| Event::PointerButton {
        pos: button,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::default(),
    };
    run(1.5, vec![press(true)]);
    assert!(run(1.6, vec![press(false)]).1);
    run(1.7, at(pos2(500., 250.)));
    assert!(run(1.8, at(pos2(32., 423.))).0.is_some());
    run(1.9, at(pos2(500., 250.)));
    assert!(run(2.3, vec![]).0.is_none());
}
