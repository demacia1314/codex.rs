use super::*;

fn pick(
    ui: &mut Ui,
    label: &str,
    width: f32,
    selected: bool,
    art: Option<Art>,
    compact: bool,
) -> bool {
    let height = if compact { 36. } else { 44. };
    let (_, r) = ui.allocate_space(vec2(width.max(1.), height));
    let res = ui
        .interact(r, ui.id().with(("provider-option", label)), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    let (hover, down) = skin::hover(ui, &res);
    let accent = tint(ui);
    let edge = ui.visuals().widgets.noninteractive.bg_stroke.color;
    let ink = if selected {
        accent
    } else {
        ui.visuals().text_color().lerp_to_gamma(accent, hover * 0.7)
    };
    let bg = ui
        .visuals()
        .faint_bg_color
        .lerp_to_gamma(accent, (if selected { 0.11 } else { 0.0 }) + hover * 0.07);
    let frame = r.shrink2(vec2(down, 1. + down));
    desktop::frame(
        ui.painter(),
        frame,
        bg,
        Stroke::new(
            1_f32,
            if selected {
                edge.lerp_to_gamma(accent, 0.72)
            } else {
                edge.lerp_to_gamma(accent, hover * 0.55)
            },
        ),
    );
    if selected && art.is_some() {
        ui.painter().rect_filled(
            Rect::from_min_max(
                frame.left_top() + vec2(1., 1.),
                pos2(frame.left() + 3., frame.bottom() - 1.),
            ),
            0,
            accent,
        );
    }
    let mut body = frame.shrink2(vec2(9., 0.));
    if let Some(art) = art {
        let icon_size = if compact { 19. } else { 22. };
        paint(
            ui,
            art,
            body.left_center() + vec2(11., 0.),
            icon_size,
            hover,
        );
        body.min.x += if compact { 28. } else { 31. };
    }
    let font_size = if compact { 13. } else { 14. };
    let mut job = egui::text::LayoutJob::simple_singleline(
        label.to_owned(),
        FontId::proportional(font_size),
        ink,
    );
    job.wrap.max_width = body.width().max(1.);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let galley = ui.painter().layout_job(job);
    let x = if art.is_some() {
        body.left()
    } else {
        body.center().x - galley.size().x * 0.5
    };
    ui.painter().galley(
        pos2(x, body.center().y - galley.size().y * 0.5),
        galley,
        ink,
    );
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), label));
    res.clicked()
}

fn label(d: &V) -> String {
    let id = txt(&d["id"]);
    format!(
        "{}   ·   #{}",
        txt(&d["label"]),
        id.get(id.len().saturating_sub(6)..).unwrap_or_default()
    )
}

impl Link {
    #[allow(dead_code)]
    pub(crate) fn provider_entry(&self, ui: &mut Ui, en: bool) -> bool {
        let show = array(&self.data["devices"])
            .iter()
            .any(|d| d["user"] == self.session["user"] && d["id"] != self.session["id"]);
        if !show {
            return false;
        }
        let compact = !self.mobile;
        let height = if compact { 36. } else { 48. };
        let label = tr(en, "导入模型服务", "Import providers");
        let (_, r) = ui.allocate_space(vec2(ui.available_width(), height));
        let res = ui
            .interact(r, ui.id().with("provider-entry"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        let (hover, down) = skin::hover(ui, &res);
        let accent = tint(ui);
        let edge = ui.visuals().widgets.noninteractive.bg_stroke.color;
        let frame = r.shrink2(vec2(0., down));
        desktop::frame(
            ui.painter(),
            frame,
            ui.visuals()
                .faint_bg_color
                .lerp_to_gamma(accent, 0.04 + hover * 0.08),
            Stroke::new(1_f32, edge.lerp_to_gamma(accent, 0.25 + hover * 0.65)),
        );
        ui.painter().rect_filled(
            Rect::from_min_max(
                frame.left_top() + vec2(1., 1.),
                pos2(frame.left() + 3., frame.bottom() - 1.),
            ),
            0,
            accent.gamma_multiply(0.8 + hover * 0.2),
        );
        paint(
            ui,
            Art::Chip,
            frame.left_center() + vec2(if compact { 19. } else { 22. }, 0.),
            if compact { 19. } else { 22. },
            hover,
        );
        let text_color = ui
            .visuals()
            .text_color()
            .lerp_to_gamma(accent, hover * 0.85);
        let galley = ui.painter().layout_no_wrap(
            label.to_owned(),
            FontId::proportional(if compact { 13. } else { 14.5 }),
            text_color,
        );
        let text_x = frame.left() + if compact { 36. } else { 42. };
        ui.painter().galley(
            pos2(text_x, frame.center().y - galley.size().y * 0.5),
            galley,
            text_color,
        );
        let chevron_center = frame.right_center() + vec2(-14. + hover * 1.5, 0.);
        for k in -2..=2i32 {
            let offset = vec2((1 - k.abs()) as f32 * 1.8, k as f32 * 1.8);
            ui.painter().rect_filled(
                Rect::from_center_size(chevron_center + offset, Vec2::splat(1.8)),
                0,
                accent,
            );
        }
        res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), label));
        ui.add_space(if compact { 4. } else { 8. });
        res.clicked()
    }
    pub fn provider_dialog(&mut self, ui: &mut Ui, en: bool) {
        if !self.providers.visible() || self.confirm.is_some() || self.edit.is_some() {
            return;
        }
        let ctx = ui.ctx().clone();
        let compact = !self.mobile;
        let width = (ui.max_rect().width() - 20.).clamp(196., if compact { 330. } else { 410. });
        let height = (ui.max_rect().height() - 136.).max(52.);
        let phase = self
            .providers
            .session
            .as_ref()
            .map(|s| (s.id.clone(), std::mem::discriminant(&s.stage)));
        let l = |z, e| tr(en, z, e);
        let peers = array(&self.data["devices"]);
        let mut cancel = false;
        let mut begin = None;
        let overlay = Modal::new(Id::new("local-provider-import"))
            .frame(Frame::NONE)
            .backdrop_color(Color32::from_black_alpha(178))
            .show(&ctx, |ui| {
                if !self.mobile {
                    desktop::theme(ui);
                }
                ui.set_width(width);
                ui.spacing_mut().item_spacing = vec2(6., 6.);
                ui.push_id(("provider-step", phase), |ui| {
                    card(ui, |ui| {
                        let mut primary = None;
                        let mut can_cancel = true;
                        ui.horizontal(|ui| {
                            let (r, _) =
                                ui.allocate_exact_size(vec2(24., 24.), Sense::hover());
                            paint(ui, Art::Chip, r.center(), 22., 0.);
                            ui.label(
                                RichText::new(l("导入模型服务", "Import providers"))
                                    .size(if compact { 15.5 } else { 17.5 })
                                    .strong(),
                            );
                        });
                        ScrollArea::vertical()
                            .id_salt("provider-exchange")
                            .max_height(height)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                if let Some((chosen, replace)) = &mut self.providers.picker {
                                    let mut count = 0;
                                    for d in peers.iter().filter(|d| peer(&self.session, d)) {
                                        count += 1;
                                        let id = txt(&d["id"]);
                                        if chosen.is_empty() {
                                            *chosen = id.into();
                                        }
                                        if ui
                                            .push_id(id, |ui| {
                                                pick(
                                                    ui,
                                                    &label(d),
                                                    ui.available_width(),
                                                    id == chosen,
                                                    Some(access::device_art(d)),
                                                    compact,
                                                )
                                            })
                                            .inner
                                        {
                                            *chosen = id.into();
                                        }
                                    }
                                    if count == 0 {
                                        ui.weak(l(
                                            "请在另一台设备登录同一账号，并打开新版应用。",
                                            "Open the latest app on another device signed in to this account.",
                                        ));
                                        return;
                                    }
                                    ui.horizontal(|ui| {
                                        let w = (ui.available_width() - 6.) * 0.5;
                                        if pick(ui, l("覆盖", "Replace"), w, *replace, None, compact)
                                        {
                                            *replace = true;
                                        }
                                        if pick(ui, l("追加", "Append"), w, !*replace, None, compact)
                                        {
                                            *replace = false;
                                        }
                                    });
                                    ui.weak(if *replace {
                                        l(
                                            "同账号直接加密同步并替换本机供应商，无需双端确认。",
                                            "Encrypts and replaces local providers from your signed-in device.",
                                        )
                                    } else {
                                        l(
                                            "同账号直接加密同步并保留本机供应商，跳过重复配置。",
                                            "Encrypts and appends providers, keeping local ones and skipping duplicates.",
                                        )
                                    });
                                    if peers
                                        .iter()
                                        .any(|d| peer(&self.session, d) && d["id"] == *chosen)
                                    {
                                        primary = Some(l("立即导入", "Import now"));
                                    }
                                } else if let Some(s) = &self.providers.session {
                                    if let Some(d) = peers.iter().find(|d| d["id"] == s.peer) {
                                        ui.label(label(d));
                                    }
                                    let left =
                                        s.until.saturating_duration_since(Instant::now()).as_secs();
                                    ui.colored_label(
                                        tint(ui),
                                        format!(
                                            "{}   ·   {left} s",
                                            if s.replace {
                                                l("覆盖", "Replace")
                                            } else {
                                                l("追加", "Append")
                                            }
                                        ),
                                    );
                                    match &s.stage {
                                        Stage::Connecting(_) => {
                                            ui.weak(l(
                                                "正在连接同账号设备…",
                                                "Connecting to your device…",
                                            ));
                                        }
                                        Stage::Waiting(channel) => {
                                            ui.weak(l(
                                                "正在加密同步模型服务…",
                                                "Syncing encrypted providers…",
                                            ));
                                            if left <= 87 {
                                                ui.label(
                                                    RichText::new(&channel.code)
                                                        .monospace()
                                                        .size(20.)
                                                        .color(tint(ui)),
                                                );
                                                ui.weak(l(
                                                    "若来源设备为旧版，请在来源设备核对验证码后发送。",
                                                    "If the source runs an older version, match this code there.",
                                                ));
                                            }
                                        }
                                        Stage::Exporting(_) => {
                                            ui.weak(l("正在加密…", "Encrypting…"));
                                        }
                                        Stage::Applying => {
                                            ui.weak(l("正在应用…", "Applying…"));
                                            can_cancel = false;
                                        }
                                        Stage::Sent => {
                                            ui.weak(l(
                                                "已发送，等待完成回执…",
                                                "Sent. Waiting for completion…",
                                            ));
                                        }
                                    }
                                } else if let Some(info) = self.providers.notice {
                                    match info {
                                        Ok(0) => {
                                            ui.label(l(
                                                "配置已同步，无需继续操作",
                                                "Providers are up to date",
                                            ));
                                        }
                                        Ok(n) => {
                                            ui.colored_label(
                                                tint(ui),
                                                format!("{} · {n}", l("导入成功", "Imported")),
                                            );
                                        }
                                        Err(p) => {
                                            ui.label(p.label(en));
                                        }
                                    }
                                }
                            });
                        ui.horizontal(|ui| {
                            let w = if primary.is_some() {
                                (ui.available_width() - 6.) * 0.39
                            } else {
                                ui.available_width()
                            };
                            let dismiss = if self.providers.notice.is_some() {
                                l("完成", "Done")
                            } else {
                                l("取消", "Cancel")
                            };
                            if can_cancel && pick(ui, dismiss, w, false, None, compact) {
                                cancel = true;
                            }
                            if let Some(text) = primary
                                && ui
                                    .push_id(&self.providers.picker, |ui| {
                                        pick(ui, text, ui.available_width(), true, None, compact)
                                    })
                                    .inner
                                && let Some(picker) = &self.providers.picker
                            {
                                begin = Some(picker.clone());
                            }
                        });
                    });
                });
            });
        if cancel || overlay.should_close() {
            self.dismiss_provider(&ctx);
            ctx.request_repaint();
        } else if let Some((from, mode)) = begin {
            self.begin_import(&ctx, from, mode);
            ctx.request_repaint();
        }
    }
}
impl ProviderProblem {
    fn label(self, en: bool) -> &'static str {
        let l = |z, e| tr(en, z, e);
        match self {
            Self::Empty => l("没有可导入的 API 供应商", "No API providers to import"),
            Self::Busy => l(
                "请在本机任务结束并关闭手机操作后重试",
                "Finish local work and turn off Phone Use first",
            ),
            Self::Storage => l(
                "保存失败，原配置已保留",
                "Could not save. Original providers kept.",
            ),
            Self::Invalid => l(
                "服务配置不兼容或校验失败，原配置已保留",
                "Unsupported or invalid data. Original providers kept.",
            ),
            Self::Capacity => l(
                "超出本机支持的数量或大小，原配置已保留",
                "Too many providers or too much data. Original providers kept.",
            ),
            Self::Offline => l(
                "设备已离线或传输中断",
                "Device offline or transfer interrupted",
            ),
            Self::Declined => l(
                "对方已取消或暂时无法导入",
                "Transfer cancelled or unavailable",
            ),
            Self::Expired => l(
                "请求已过期，请重新导入",
                "Request expired. Please try again.",
            ),
            Self::Unconfirmed => l(
                "未收到完成回执，请先核对接收设备的服务列表",
                "No receipt. Check the receiving device before retrying.",
            ),
            Self::MobileEndpoint => l(
                "安卓仅支持 HTTPS 服务，请先检查来源地址",
                "Android requires HTTPS. Check the source endpoints.",
            ),
            Self::Unsaved => l(
                "请先保存本机的供应商修改",
                "Save your local provider edits first",
            ),
        }
    }
}
