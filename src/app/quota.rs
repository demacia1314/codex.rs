use super::*;
use crate::chat::quota::{LIMITS, Quota, THREAD, USAGE};
use serde_json::Value;

fn local(timestamp: i64) -> Option<chrono::DateTime<chrono::Local>> {
    chrono::DateTime::from_timestamp(timestamp, 0).map(|v| v.with_timezone(&chrono::Local))
}
fn date(val: Option<i64>) -> String {
    val.and_then(local)
        .map(|d| d.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_else(|| tr("未提供", "Not reported").into())
}
fn period(mins: Option<u64>) -> String {
    match mins {
        Some(300) => tr("5 小时", "5 hours").into(),
        Some(10080) => tr("每周", "Weekly").into(),
        Some(n) if n > 0 && n % 1440 == 0 => format!("{} {}", n / 1440, tr("天", "days")),
        Some(n) if n > 0 && n % 60 == 0 => format!("{} {}", n / 60, tr("小时", "hours")),
        Some(n) if n > 0 => format!("{n} min"),
        _ => tr("额度", "Limit").into(),
    }
}
fn reset_at(window: &Value) -> String {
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
pub(super) fn summary(ui: &mut Ui, q: &Quota) -> bool {
    let mut clicked = false;
    for w in q.windows() {
        let Some(pct) = Quota::remaining(w) else {
            continue;
        };
        let minutes = w["windowDurationMins"].as_u64();
        let title = match minutes {
            Some(300) => tr("5 小时额度", "5-hour limit").into(),
            Some(10080) => tr("每周额度", "Weekly limit").into(),
            _ => period(minutes),
        };
        let color = if pct <= 10. {
            ui.visuals().error_fg_color
        } else if q.limits_failed || pct <= 25. {
            ui.visuals().warn_fg_color
        } else {
            accent(ui)
        };
        let label = if crate::i18n::english() {
            format!("{title}  ·  {pct:.0}% left")
        } else {
            format!("{title}  ·  剩余 {pct:.0}%")
        };
        let text = ui
            .painter()
            .layout_no_wrap(label, FontId::proportional(13.), ink(ui));
        let (r, response) = ui.allocate_exact_size(vec2(text.size().x + 78., 22.), Sense::click());
        let p = ui.painter();
        p.rect_filled(
            r,
            3,
            color.gamma_multiply(if response.hovered() { 0.16 } else { 0.065 }),
        );
        p.galley(
            r.left_center() + vec2(6., -text.size().y / 2.),
            text,
            ink(ui),
        );
        for i in 0..10 {
            let min = r.right_center() + vec2(-65. + 6. * i as f32, -4.);
            p.rect_filled(
                Rect::from_min_size(min, vec2(4., 8.)),
                0,
                muted(ui).gamma_multiply(0.26),
            );
            let part = (pct as f32 / 10. - i as f32).clamp(0., 1.);
            if part > 0. {
                p.rect_filled(Rect::from_min_size(min, vec2(4. * part, 8.)), 0, color);
            }
        }
        let reset = reset_at(w);
        let tip = tr("打开账号额度", "View account limits");
        clicked |= response
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(format!("{reset}\n{tip}").trim())
            .clicked();
    }
    clicked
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

pub(super) fn account_card(ui: &mut Ui, chat: &Chat, logged: bool) {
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
    ui.horizontal(|ui| {
        ui.label(icon(Icon::ChevronRight, 14.).color(accent(ui)));
        ui.colored_label(
            accent(ui),
            if logged {
                tr("点击管理账号", "Click to manage account")
            } else if chat.login.is_some() {
                tr("继续登录 ChatGPT", "Continue signing in")
            } else {
                tr("点击登录 ChatGPT", "Click to sign in to ChatGPT")
            },
        );
    });
}

fn gauge(ui: &mut Ui, w: &Value) -> bool {
    let Some(pct) = Quota::remaining(w) else {
        return false;
    };
    let name = period(w["windowDurationMins"].as_u64());
    let color = if pct < 10. {
        ui.visuals().error_fg_color
    } else if pct < 25. {
        ui.visuals().warn_fg_color
    } else {
        accent(ui)
    };
    ui.horizontal_wrapped(|ui| {
        ui.strong(name);
        ui.colored_label(color, format!("{pct:.0}% {}", tr("剩余", "left")));
        ui.weak(reset_at(w));
    });
    meter(ui, pct, color);
    ui.add_space(5.);
    true
}
fn bucket(ui: &mut Ui, limits: &Value) -> bool {
    let mut shown = false;
    for key in ["primary", "secondary"] {
        shown |= gauge(ui, &limits[key]);
    }
    if let Some(credit) = limits["credits"].as_object() {
        if credit.get("unlimited").is_some_and(|v| v == true) {
            ui.label(tr("积分不限量", "Unlimited credits"));
            shown = true;
        } else if let Some(balance) = credit.get("balance").and_then(Value::as_str) {
            ui.label(format!("{}   {balance}", tr("积分余额", "Credit balance")));
            shown = true;
        }
    }
    let cap = &limits["individualLimit"];
    if let (Some(used), Some(limit)) = (cap["used"].as_str(), cap["limit"].as_str()) {
        let unit = cap["unit"].as_str().unwrap_or("credit");
        ui.horizontal_wrapped(|ui| {
            ui.label(format!(
                "{}   {used} / {limit} {unit}",
                tr("个人限额", "Individual limit")
            ));
            if limit != "unlimited" {
                ui.weak(reset_at(cap));
            }
        });
        shown = true;
    }
    if limits["spendControlReached"] == true {
        ui.colored_label(
            ui.visuals().warn_fg_color,
            tr("已达到消费上限", "Spending cap reached"),
        );
    }
    shown
}

fn cards(ui: &mut Ui, q: &Quota) {
    let available = q.available();
    let items = q.cards();
    ui.horizontal_wrapped(|ui| {
        ui.strong(tr("重置卡", "Limit resets"));
        match available {
            Some(n) => {
                ui.colored_label(accent(ui), format!("{n} {}", tr("次可用", "available")));
            }
            None => {
                ui.weak(tr("未提供", "Not reported"));
            }
        }
        if let Some(first) = items.first() {
            if let Some(ts) = first["expiresAt"].as_i64() {
                ui.weak(format!(
                    "{}   {}",
                    tr("已知最早到期", "Earliest reported expiry"),
                    date(Some(ts))
                ));
            } else if available == Some(items.len() as u64) {
                ui.weak(tr("无到期日", "No expiry"));
            }
        } else if available.is_some_and(|n| n > 0) {
            ui.weak(tr("未提供到期日", "Expiry not reported"));
        }
    });
    if !items.is_empty() {
        let n = items.len();
        CollapsingHeader::new(format!("{} · {n}", tr("已返回的卡片", "Reported credits")))
            .id_salt("reset-details")
            .show(ui, |ui| {
                for (index, card) in items.iter().enumerate() {
                    let title = card["title"]
                        .as_str()
                        .unwrap_or(tr("重置卡", "Limit reset"));
                    let expiry = if card["expiresAt"].is_null() {
                        tr("无到期日", "No expiry").to_owned()
                    } else {
                        date(card["expiresAt"].as_i64())
                    };
                    ui.horizontal_wrapped(|ui| {
                        ui.label(format!("{}  {}", index + 1, short(title, 48)));
                        ui.weak(format!("{} {expiry}", tr("到期", "Expires")));
                        if let Some(t) = card["grantedAt"].as_i64() {
                            ui.weak(format!("{} {}", tr("发放", "Granted"), date(Some(t))));
                        }
                    });
                }
            });
    }
}

fn stats(ui: &mut Ui, q: &Quota) {
    let summary = &q.usage["summary"];
    if let Some(tokens) = summary["lifetimeTokens"].as_u64() {
        ui.horizontal_wrapped(|ui| {
            ui.strong(format!("{}  {tokens} tokens", tr("累计", "Lifetime")));
            if let Some(peak) = summary["peakDailyTokens"].as_u64() {
                ui.weak(format!("{}  {peak}", tr("单日峰值", "Daily peak")));
            }
        });
    }
    ui.horizontal_wrapped(|ui| {
        for (key, title) in [
            ("currentStreakDays", tr("连续使用", "Streak")),
            ("longestStreakDays", tr("最长连续", "Best streak")),
        ] {
            if let Some(n) = summary[key].as_u64() {
                ui.label(format!("{title} {n} {}", tr("天", "days")));
            }
        }
        if let Some(s) = summary["longestRunningTurnSec"].as_u64() {
            ui.weak(format!(
                "{} {}m {}s",
                tr("最长单轮", "Longest turn"),
                s / 60,
                s % 60
            ));
        }
    });
    let mut days: Vec<_> = q.usage["dailyUsageBuckets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| Some((v["startDate"].as_str()?, v["tokens"].as_u64()?)))
        .collect();
    days.sort_unstable_by(|l, r| r.0.cmp(l.0));
    days.truncate(7);
    if !days.is_empty() {
        let max = days.iter().map(|d| d.1).max().unwrap_or(1).max(1);
        ui.collapsing(
            tr("最近 7 个用量记录日", "Latest 7 usage days"),
            |ui| {
                for (day, count) in days {
                    ui.horizontal(|ui| {
                        ui.monospace(day);
                        ui.add(
                            ProgressBar::new(count as f32 / max as f32)
                                .desired_width((ui.available_width() - 135.).clamp(35., 300.))
                                .desired_height(7.)
                                .fill(accent(ui)),
                        );
                        ui.label(format!("{count} tokens"));
                    });
                }
            },
        );
    }
    if q.usage_failed {
        ui.weak(tr("账号用量暂不可用", "Usage temporarily unavailable"));
    }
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
        let pending = self.chat.waiting(LIMITS) || self.chat.waiting(USAGE);
        let mut refresh = false;
        let q = &self.chat.quota;
        ui.horizontal_wrapped(|ui| {
            ui.label(icon(Icon::Clock, 17.).color(accent(ui)));
            ui.strong(tr("账号额度", "Account limits"));
            let plan = q.primary()["planType"].as_str().unwrap_or(&q.plan);
            if !plan.is_empty() {
                ui.colored_label(accent(ui), plan.to_uppercase());
            }
            if !q.workspace.is_empty() {
                ui.label(short(&q.workspace, 28));
            }
            if pending {
                ui.spinner();
            } else {
                refresh = tool(
                    ui,
                    Icon::RefreshCw,
                    tr("刷新额度与用量", "Refresh limits and usage"),
                )
                .clicked();
            }
            if let Some(d) = q.fetched.and_then(local) {
                ui.weak(format!(
                    "{} {}",
                    tr("上次查询", "Last checked"),
                    d.format("%H:%M")
                ));
            }
        });
        if self.chat.pool {
            ui.weak(tr(
                "此处为 ChatGPT 账号数据，当前对话使用聚合供应商。",
                "ChatGPT data only. This chat uses a pooled provider.",
            ));
        }
        if q.limits_failed {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                tr(
                    "刷新失败，已有数据可能过期。",
                    "Refresh failed. Earlier data may be stale.",
                ),
            );
        }
        if q.limits["ordinaryUsageAllowed"] == false {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                tr(
                    "套餐内用量当前不可用",
                    "Included usage currently unavailable",
                ),
            );
        }
        ui.add_space(5.);
        if !bucket(ui, q.primary()) && !pending {
            ui.weak(tr("未返回额度窗口", "No quota windows reported"));
        }
        for (id, other) in q.limits["rateLimitsByLimitId"]
            .as_object()
            .into_iter()
            .flatten()
        {
            if id == "codex" || other == q.primary() {
                continue;
            }
            let name = other["limitName"].as_str().unwrap_or(id);
            CollapsingHeader::new(name)
                .id_salt(("quota", id))
                .show(ui, |ui| {
                    bucket(ui, other);
                });
        }
        ui.separator();
        cards(ui, q);
        ui.horizontal_wrapped(|ui|{
            ui.label(tr("会员有效至","Membership valid until"));
            ui.weak(date(q.until)).on_hover_text(tr("仅显示当前登录信息中明确的订阅有效期。自动续费后可能变化。","Only the subscription date explicitly present in this login. Renewal may change it."));
        });
        ui.separator();
        stats(ui, q);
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
