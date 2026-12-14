use super::*;

fn amount(value: &Value) -> Option<String> {
    match value {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_owned()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn percentage(n: f64) -> String {
    if n > 0. && n < 0.1 {
        "<0.1%".into()
    } else if n > 99.9 && n < 100. {
        ">99.9%".into()
    } else if n.fract() == 0. {
        format!("{n:.0}%")
    } else {
        format!("{n:.1}%")
    }
}

fn gauge(ui: &mut Ui, w: &Value) {
    let pct = Quota::remaining(w);
    let name = period(w["windowDurationMins"].as_u64());
    let color = match pct {
        Some(n) if n <= 10. => ui.visuals().error_fg_color,
        Some(n) if n <= 25. => ui.visuals().warn_fg_color,
        Some(_) => accent(ui),
        None => muted(ui),
    };
    let text = pct
        .map(|n| {
            if crate::i18n::english() {
                format!("{} left", percentage(n))
            } else {
                format!("剩余 {}", percentage(n))
            }
        })
        .unwrap_or_else(|| "—".into());
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.;
        let width = (ui.available_width() - 126.).max(44.);
        ui.allocate_ui_with_layout(
            vec2(width, 24.),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.add(Label::new(RichText::new(&name).strong().size(15.)).truncate())
                    .on_hover_text(name);
            },
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add(Label::new(RichText::new(text).size(17.).strong().color(color)).truncate());
        });
    });
    if let Some(pct) = pct {
        meter(ui, pct, color);
    }
    let reset = reset_at(w);
    let reset = if reset.is_empty() {
        tr("未提供重置时间", "Reset time not reported")
    } else {
        &reset
    };
    ui.add(Label::new(RichText::new(reset).size(12.5).color(muted(ui))).wrap())
        .on_hover_text(date(w["resetsAt"].as_i64()));
}

fn windows(ui: &mut Ui, limits: &Value) {
    let first = &limits["primary"];
    let second = &limits["secondary"];
    if first.is_object() && second.is_object() && ui.available_width() >= 470. {
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.x = 22.;
            ui.columns(2, |cols| {
                gauge(&mut cols[0], first);
                gauge(&mut cols[1], second);
            });
        });
    } else {
        for w in [first, second] {
            if w.is_object() {
                gauge(ui, w);
            }
        }
    }
    if limits["spendControlReached"] == true {
        ui.colored_label(
            ui.visuals().warn_fg_color,
            tr("已达到消费上限", "Spending cap reached"),
        );
    }
    let cap = &limits["individualLimit"];
    if let (Some(used), Some(limit)) = (amount(&cap["used"]), amount(&cap["limit"])) {
        let unit = cap["unit"].as_str().unwrap_or("credit");
        ui.horizontal_wrapped(|ui| {
            ui.label(format!(
                "{}   {used} / {limit} {unit}",
                tr("个人限额", "Individual limit")
            ));
            if limit != "unlimited" && cap["resetsAt"].as_i64().is_some() {
                ui.weak(reset_at(cap));
            }
        });
    }
}

fn credits(limits: &Value) -> Option<String> {
    let value = &limits["credits"];
    if value["unlimited"] == true {
        Some(tr("不限量", "Unlimited").into())
    } else {
        amount(&value["balance"])
    }
}

fn summary(ui: &mut Ui, q: &Quota) {
    let until = q.until.and_then(local);
    let date = until.map(|d| d.format("%Y-%m-%d").to_string());
    let expired = until.is_some_and(|t| t <= chrono::Local::now());
    let values = [
        (
            Art::Star,
            tr("积分余额", "Credit balance"),
            credits(q.primary()),
        ),
        (
            Art::Files,
            tr("重置卡", "Limit resets"),
            q.available().map(|n| n.to_string()),
        ),
        (
            Art::Clock,
            if expired {
                tr("到期日已过", "Plan ended")
            } else {
                tr("套餐有效至", "Plan ends")
            },
            date,
        ),
    ];
    let stat = |ui: &mut Ui, i: usize, stack: bool| {
        let (art, label, value) = &values[i];
        let color = if value.is_none() {
            muted(ui)
        } else if expired && i == 2 {
            ui.visuals().warn_fg_color
        } else {
            ink(ui)
        };
        let hint = match i {
            2 => format!(
                "{}\n{}",
                super::date(q.until),
                tr(
                    "当前登录信息中的有效期，续订后可能变化。",
                    "Date from this sign-in. Renewal may change it."
                )
            ),
            _ => value
                .as_deref()
                .unwrap_or(tr("未提供", "Not reported"))
                .to_owned(),
        };
        let caption = |ui: &mut Ui| {
            let (slot, _) = ui.allocate_exact_size(Vec2::splat(16.), Sense::hover());
            pixel::paint(ui, *art, slot.center(), 16., 0.);
            ui.add(Label::new(RichText::new(*label).size(13.).color(muted(ui))).truncate())
                .on_hover_text(*label);
        };
        let readout = |ui: &mut Ui| {
            ui.add(
                Label::new(
                    RichText::new(value.as_deref().unwrap_or("—"))
                        .size(if stack { 16. } else { 14. })
                        .monospace()
                        .color(color),
                )
                .truncate(),
            )
            .on_hover_text(hint);
        };
        if stack {
            ui.horizontal(caption);
            readout(ui);
        } else {
            ui.horizontal(|ui| {
                let width = (ui.available_width() * 0.48).min(157.);
                ui.allocate_ui(vec2(width, 20.), caption);
                ui.with_layout(Layout::right_to_left(Align::Center), readout);
            });
        }
    };
    if ui.available_width() >= 468. {
        ui.columns(3, |cols| {
            for (i, col) in cols.iter_mut().enumerate() {
                stat(col, i, true);
            }
        });
    } else {
        for i in 0..3 {
            stat(ui, i, false);
        }
    }
}

fn reset_cards(ui: &mut Ui, q: &Quota) {
    let items = q.cards();
    let Some(first) = items.first() else { return };
    let title = match first["expiresAt"].as_i64().and_then(local) {
        Some(ts) => format!(
            "{} · {} {}",
            tr("重置卡明细", "Reset details"),
            tr("最早到期", "First expiry"),
            ts.format("%Y-%m-%d")
        ),
        None => tr("重置卡明细", "Reset details").into(),
    };
    CollapsingHeader::new(RichText::new(title).size(13.).color(muted(ui)))
        .id_salt("reset-details")
        .show(ui, |ui| {
            for (index, card) in items.iter().enumerate() {
                let title = card["title"]
                    .as_str()
                    .unwrap_or(tr("重置卡", "Limit reset"));
                let expiry = match card.get("expiresAt") {
                    Some(Value::Null) => tr("无到期日", "No expiry").to_owned(),
                    _ => date(card["expiresAt"].as_i64()),
                };
                ui.horizontal_wrapped(|ui| {
                    ui.label(format!("{}  {}", index + 1, short(title, 48)))
                        .on_hover_text(title);
                    ui.weak(format!("{} {expiry}", tr("到期", "Expires")));
                    if let Some(t) = card["grantedAt"].as_i64() {
                        ui.weak(format!("{} {}", tr("发放", "Granted"), date(Some(t))));
                    }
                });
            }
        });
}

pub(super) fn limits(ui: &mut Ui, q: &Quota, pending: bool, pool: bool) -> bool {
    let refresh = ui
        .horizontal(|ui| {
            let checked = q.fetched.and_then(local);
            let inline = ui.available_width() >= 420.;
            let reserve = if inline && checked.is_some() {
                159.
            } else {
                36.
            };
            let width = (ui.available_width() - reserve).max(32.);
            ui.allocate_ui_with_layout(
                vec2(width, 28.),
                Layout::left_to_right(Align::Center),
                |ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(21.), Sense::hover());
                    pixel::paint(ui, Art::Clock, r.center(), 20., 0.);
                    ui.add(
                        Label::new(RichText::new(tr("账号额度", "Account limits")).strong())
                            .truncate(),
                    );
                    let plan = q.primary()["planType"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .unwrap_or(&q.plan);
                    if !plan.is_empty() && ui.available_width() > 36. {
                        let plan = short(plan, 32).to_uppercase();
                        let w = (ui.available_width() - 12.).clamp(22., 116.);
                        Frame::NONE
                            .inner_margin(Margin::symmetric(6, 2))
                            .fill(accent(ui).gamma_multiply(0.11))
                            .show(ui, |ui| {
                                ui.set_max_width(w);
                                ui.add(
                                    Label::new(
                                        RichText::new(&plan)
                                            .monospace()
                                            .size(12.5)
                                            .color(accent(ui)),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(plan);
                            });
                    }
                    if !q.workspace.is_empty() && ui.available_width() > 60. {
                        ui.add(
                            Label::new(RichText::new(&q.workspace).size(13.).color(muted(ui)))
                                .truncate(),
                        )
                        .on_hover_text(&q.workspace);
                    }
                },
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let hint = tr("刷新额度与用量", "Refresh limits and usage");
                let clicked = if pending {
                    ui.add(Spinner::new().size(20.));
                    false
                } else {
                    let tip = if let Some(time) = checked {
                        format!(
                            "{hint}\n{} {}",
                            tr("上次查询", "Last checked"),
                            time.format("%Y-%m-%d %H:%M")
                        )
                    } else {
                        hint.into()
                    };
                    tool(ui, Icon::RefreshCw, &tip).clicked()
                };
                if inline && let Some(time) = checked {
                    ui.add(
                        Label::new(
                            RichText::new(format!(
                                "{} {}",
                                tr("更新于", "Checked"),
                                time.format("%H:%M")
                            ))
                            .size(12.)
                            .color(muted(ui)),
                        )
                        .truncate(),
                    );
                }
                clicked
            })
            .inner
        })
        .inner;
    if pool {
        ui.small(tr(
            "仅含 ChatGPT 用量，当前对话使用聚合供应商。",
            "ChatGPT only. This chat uses a pooled provider.",
        ));
    }
    if q.limits_failed {
        ui.colored_label(
            ui.visuals().warn_fg_color,
            tr(
                "额度刷新失败，已有数据可能过期。",
                "Couldn’t refresh limits. Data may be stale.",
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
    windows(ui, q.primary());
    if q.windows().next().is_none() && !pending {
        ui.weak(tr("未提供额度窗口", "No quota windows reported"));
    }
    ui.separator();
    summary(ui, q);
    reset_cards(ui, q);
    for (id, other) in q.limits["rateLimitsByLimitId"]
        .as_object()
        .into_iter()
        .flatten()
    {
        if id == "codex" || other == q.primary() {
            continue;
        }
        let name = other["limitName"].as_str().unwrap_or(id);
        CollapsingHeader::new(short(name, 48))
            .id_salt(("quota", id))
            .show(ui, |ui| {
                windows(ui, other);
                if let Some(balance) = credits(other) {
                    ui.label(format!("{}  {balance}", tr("积分余额", "Credit balance")));
                }
            });
    }
    refresh
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn balance_and_percentage_never_imply_a_missing_value_is_zero() {
        assert_eq!(credits(&json!({})), None);
        assert_eq!(credits(&json!({"credits":{"balance":0}})), Some("0".into()));
        assert_eq!(
            credits(&json!({"credits":{"balance":"0.010"}})),
            Some("0.010".into())
        );
        assert_eq!(percentage(0.), "0%");
        assert_eq!(percentage(100.), "100%");
        assert_eq!(percentage(0.001), "<0.1%");
        assert_eq!(percentage(99.999), ">99.9%");
    }

    #[test]
    fn account_dashboard_handles_narrow_large_and_partial_views() {
        let ctx = Context::default();
        fonts(&ctx);
        let mut q = Quota::default();
        let today = chrono::Local::now().date_naive().to_string();
        q.limits = json!({"rateLimits":{
            "primary":{"usedPercent":1.3,"windowDurationMins":u64::MAX,"resetsAt":i64::MAX},
            "secondary":{"usedPercent":1e60,"windowDurationMins":300},
            "credits":{"balance":"123456789123456789123456789123456789"}
        },"rateLimitResetCredits":{"availableCount":u64::MAX,"credits":[{"status":"available","expiresAt":i64::MAX}]}});
        q.plan = "PLAN".repeat(32);
        q.workspace = "Name".repeat(64);
        q.fetched = Some(0);
        q.until = Some(i64::MAX);
        q.usage = json!({"dailyUsageBuckets":[{"startDate":today,"tokens":u64::MAX}],
                       "summary":{"lifetimeTokens":u64::MAX,"longestRunningTurnSec":u64::MAX}});
        for dark in [true, false] {
            ctx.set_visuals(if dark {
                Visuals::dark()
            } else {
                Visuals::light()
            });
            for width in [200., 250., 378., 480., 622., 804.] {
                let _ = ctx.run(RawInput::default(), |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        ui.spacing_mut().item_spacing = vec2(6., 6.);
                        ui.spacing_mut().interact_size.y = 28.;
                        let rect = ui
                            .scope(|ui| {
                                ui.set_width(width);
                                assert!(!limits(ui, &q, false, false));
                                activity::show(ui, &q, false);
                            })
                            .response
                            .rect;
                        assert!(
                            rect.is_finite() && rect.width() <= width + 0.5,
                            "{width}: {rect:?}"
                        );
                    });
                });
            }
        }
    }
}
