use super::*;
use crate::{
    i18n::text,
    update::{State, VERSION},
};

impl App {
    fn restart_blocker(&self) -> Option<&'static str> {
        if (self.chat.any_busy() && !self.chat.detachable())
            || self.media_export.is_some()
            || self.shelf.pending()
            || self.changes.pending()
            || self.provider_ui.transfer_busy()
            || self.chat.login.is_some()
            || self.chat.external_auth.pending()
            || self.chat.external_auth.refreshing()
            || self.chat.waiting("account/logout")
            || self.chat.import_id.is_some()
            || self.chat.waiting("externalAgentConfig/import")
            || self.side.is_some()
            || self.chat.waiting("plugin/install")
            || self.chat.waiting("plugin/uninstall")
            || self.chat.waiting("config/value/write")
            || self.tools.running.is_some()
            || self.tools.job.is_some()
            || self.discovery.is_some()
        {
            return Some(text("请等待当前任务结束"));
        }
        if self.console.has_sessions() {
            return Some(text("请先结束所有终端会话，包括隐藏的标签页"));
        }
        if self
            .chat
            .background
            .iter()
            .any(|s| !s.draft.is_empty() || !s.images.is_empty())
            || !self.chat.draft.is_empty()
            || !self.chat.images.is_empty()
            || !self.tools.prompt.is_empty()
            || !self.tools.commit.is_empty()
        {
            return Some(text("请先处理聊天或自动化草稿"));
        }
        let edit = &self.edit;
        let saved = &self.settings;
        if self.instructions.unsaved()
            || self.provider_ui.import.is_some()
            || edit.language != saved.language
            || edit.typography != saved.typography
            || edit.projects != saved.projects
            || edit.dark != saved.dark
            || edit.custom_theme != saved.custom_theme
            || edit.theme != saved.theme
            || edit.reduced_motion != saved.reduced_motion
            || self.providers_changed()
        {
            return Some(text("请先保存或撤销设置更改"));
        }
        None
    }

    pub(super) fn update_settings(&mut self, ui: &mut Ui) {
        Self::title(ui, Art::Globe, tr("更新与关于", "Updates & about"));
        preferences::section(ui, text("应用更新"), |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("codex.rs  v{VERSION}"));
                let mut automatic = !self.settings.disable_update_checks;
                if ui
                    .pixel_switch(&mut automatic, text("自动检查更新"))
                    .changed()
                {
                    let mut next = self.settings.clone();
                    next.disable_update_checks = !automatic;
                    match next.save() {
                        Ok(()) => {
                            self.settings = next;
                            self.edit.disable_update_checks = !automatic;
                            if !automatic && matches!(self.updater.state, State::Checking) {
                                self.updater.cancel();
                            }
                        }
                        Err(error) => self.notice = error.to_string(),
                    }
                }
            });
            ui.add_space(6.);
            self.update_card(ui, false);
        });
    }

    pub(super) fn update_banner(&mut self, ctx: &Context) {
        if self.updater.dismissed || self.updater.offer.is_none() {
            return;
        }
        TopBottomPanel::top("app-update")
            .show_separator_line(false)
            .frame(Frame::NONE.inner_margin(Margin::symmetric(12, 5)))
            .show(ctx, |ui| self.update_card(ui, true));
    }

    pub(super) fn installing(&mut self, ui: &mut Ui) {
        let size = vec2(ui.available_width().min(508.), 218.);
        let rect = Rect::from_center_size(ui.max_rect().center(), size);
        ui.scope_builder(UiBuilder::new().max_rect(rect), |ui| {
            self.update_card(ui, false)
        });
    }

    fn update_card(&mut self, ui: &mut Ui, banner: bool) {
        let status = &self.updater.state;
        let active = matches!(
            status,
            State::Downloading(_) | State::Installing | State::Verifying | State::Checking
        );
        let ready = matches!(status, State::Ready(..));
        let locked = matches!(
            status,
            State::Verifying | State::Installing | State::Restarting
        );
        let available = matches!(status, State::Available(_));
        let can_cancel = matches!(status, State::Downloading(_) | State::Checking);
        let failure = matches!(status, State::Failed(_));
        let elapsed = self
            .updater
            .since
            .map(|t| t.elapsed().as_secs_f32())
            .unwrap_or_default();
        let speed = if ui.style().animation_time > 0.
            && (active || elapsed < 1.1 && self.updater.since.is_some())
        {
            ui.ctx().request_repaint();
            elapsed
        } else {
            0.
        };
        let tint = if failure {
            ui.visuals().error_fg_color
        } else if active && ui.visuals().dark_mode {
            Color32::from_rgb(98, 201, 255)
        } else {
            accent(ui)
        };
        let offer = self.updater.offer.as_ref();
        let size = offer.map_or(1, |p| p.size);
        let version = offer.map(|p| format!("v{}", p.version)).unwrap_or_default();
        let detail = match status {
            State::Idle => text("通过 GitHub Releases 获取稳定版，安装前会请求确认。"),
            State::Checking => text("正在检查更新…"),
            State::Current => text("当前已是最新版本"),
            State::NoRelease => text("暂时没有可用的稳定版"),
            State::Downloading(_) => text("正在下载"),
            State::Available(_) => text("发现新版本"),
            State::Verifying => tr("正在校验 SHA-256", "Verifying SHA-256"),
            State::Ready(..) => tr("校验通过", "Verified"),
            State::Failed(_) => text("更新失败"),
            State::Installing | State::Restarting => text("正在安装更新…"),
        };
        let verb = if can_cancel {
            text("取消")
        } else if ready {
            text("安装并重启")
        } else if available {
            text("下载更新")
        } else {
            text("检查更新")
        };
        let blocker = if ready { self.restart_blocker() } else { None };
        let (mut start, mut cancel, mut dismiss) = (false, false, false);
        let bg = ui.visuals().panel_fill.lerp_to_gamma(tint, 0.055);
        Frame::NONE
            .fill(bg)
            .stroke(Stroke::new(1.0_f32, bg.lerp_to_gamma(tint, 0.42)))
            .corner_radius(6)
            .inner_margin(Margin::symmetric(12, 9))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                if matches!(status, State::Installing) {
                    launch_scene(ui, tint, speed);
                }
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.;
                    signal(ui, tint, speed, ready);
                    let remaining = ui.available_width();
                    let reserve = if locked {
                        0.
                    } else {
                        if banner { 175. } else { 148. }
                    };
                    ui.allocate_ui_with_layout(
                        vec2((remaining - reserve).max(96.), 29.),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.add(
                                Label::new(
                                    RichText::new(format!("{detail} {version}"))
                                        .strong()
                                        .color(tint),
                                )
                                .truncate(),
                            );
                            if available && ui.available_width() > 90. {
                                ui.weak(format!("{:.1} MiB", size as f32 / 1048576.));
                            }
                            if let State::Downloading(n) = status {
                                ui.strong(format!("{}%", 100 * n / size));
                            }
                        },
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if banner && !locked {
                            dismiss = tool(
                                ui,
                                Icon::X,
                                tr("收起，在设置中查看", "Hide and view in Settings"),
                            )
                            .clicked();
                        }
                        if !locked {
                            let action = ui.add_enabled(
                                blocker.is_none(),
                                crate::widgets::Button::new(verb).selected(ready || available),
                            );
                            if action.clicked() {
                                if can_cancel {
                                    cancel = true;
                                } else {
                                    start = true;
                                }
                            }
                        }
                    });
                });
                if active || ready {
                    ui.add_space(2.);
                    let value = match status {
                        State::Downloading(n) => Some(*n as f32 / size as f32),
                        State::Ready(..) | State::Verifying => Some(1.),
                        _ => None,
                    };
                    meter(ui, value, tint, speed);
                    if let State::Downloading(n) = status {
                        ui.horizontal_wrapped(|ui| {
                            ui.small(format!(
                                "{:.1} / {:.1} MiB",
                                *n as f32 / 1048576.,
                                size as f32 / 1048576.
                            ));
                            if elapsed > 0.45 && *n > 0 {
                                ui.small(format!("  {:.1} MiB/s", *n as f32 / 1048576. / elapsed));
                            }
                            if ui.available_width() > 185. {
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.small(tr(
                                        "下载  /  校验  /  安装",
                                        "Download  /  Verify  /  Install",
                                    ));
                                });
                            }
                        });
                    }
                }
                if ready || matches!(status, State::Installing) {
                    if let Ok(path) = std::env::current_exe() {
                        let path = path.display().to_string();
                        ui.add(
                            Label::new(
                                RichText::new(format!(
                                    "{}  {path}",
                                    tr("原位更新", "Updating in place")
                                ))
                                .small(),
                            )
                            .truncate(),
                        )
                        .on_hover_text(path);
                    }
                    if ready {
                        ui.horizontal_wrapped(|ui| {
                            ui.small(tr(
                                "新版正常启动后自动清理备份与旧缓存",
                                "Backups and old caches are cleared after a successful restart",
                            ));
                            if ui.pixel_small_button(text("放弃更新")).clicked() {
                                cancel = true;
                            }
                        });
                    } else {
                        ui.small(tr(
                            "重新校验文件并备份旧版，完成后将自动重启。",
                            "Verifying and backing up. The app will restart automatically.",
                        ));
                    }
                }
                if let Some(reason) = blocker {
                    ui.colored_label(ui.visuals().warn_fg_color, reason);
                }
                if let State::Failed(message) = status {
                    ui.colored_label(tint, message);
                }
            });
        if dismiss {
            self.updater.dismissed = true;
        }
        if cancel {
            self.updater.cancel();
        }
        if start {
            self.updater.start(ui.ctx());
        }
    }
}

fn signal(ui: &mut Ui, tint: Color32, time: f32, ready: bool) {
    let (r, _) = ui.allocate_exact_size(Vec2::splat(28.), Sense::hover());
    let p = ui.painter();
    let origin = r.center() - vec2(10., 10.);
    let glyph = if ready {
        [0, 0, 1, 3, 134, 204, 120, 48, 0, 0]
    } else {
        [24, 24, 24, 126, 60, 24, 0, 129, 255, 0]
    };
    for (y, bits) in glyph.into_iter().enumerate() {
        for x in 0..8 {
            if bits & (128 >> x) != 0 {
                let dy = if y < 6 && !ready {
                    (time * 6.).sin() * 2.
                } else {
                    0.
                };
                p.rect_filled(
                    Rect::from_min_size(
                        origin + vec2(2. + 2.5 * x as f32, y as f32 * 2.25 + dy),
                        vec2(2.5, 2.25),
                    ),
                    0,
                    tint,
                );
            }
        }
    }
    for (i, x) in [0., 25., 23.].into_iter().enumerate() {
        let k = (time * 0.8 + i as f32 * 0.36).fract();
        p.rect_filled(
            Rect::from_min_size(r.min + vec2(x, 23. - 22. * k), Vec2::splat(2.)),
            0,
            tint.gamma_multiply(1. - k),
        );
    }
}

fn meter(ui: &mut Ui, value: Option<f32>, tint: Color32, time: f32) {
    let flying = value.is_some_and(|v| v < 1.);
    let (mut r, response) = ui.allocate_exact_size(
        vec2(ui.available_width(), if flying { 28. } else { 10. }),
        Sense::hover(),
    );
    r.min.y = r.bottom() - 10.;
    let cells = (r.width() / 12.).floor().clamp(12., 90.) as usize;
    let w = r.width() / cells as f32;
    let base = ui.visuals().panel_fill.lerp_to_gamma(tint, 0.15);
    let progress = value.map(|p| {
        if ui.style().animation_time > 0. && p < 1. {
            ui.ctx().animate_value_with_time(response.id, p, 0.10)
        } else {
            p
        }
    });
    if flying && let Some(current) = progress {
        let x = r.left() + 15. + (r.width() - 30.) * current;
        ship(ui.painter(), pos2(x, r.top() - 11.), 1., time);
    }
    for i in 0..cells {
        let x = i as f32 / cells as f32;
        let rect = Rect::from_min_size(r.min + vec2(w * i as f32, 0.), vec2(w - 2., r.height()));
        let scan = (time * 0.73 - x).rem_euclid(1.);
        let fill = progress.map_or(
            if time == 0. {
                1.
            } else {
                (1. - scan * 3.8).max(0.)
            },
            |p| ((p - x) * cells as f32).clamp(0., 1.),
        );
        let color = base.lerp_to_gamma(tint, fill * (0.68 + 0.32 * x));
        ui.painter().rect_filled(
            rect,
            1,
            color.lerp_to_gamma(ink(ui), fill * (0.3 - 2.8 * scan).max(0.)),
        );
    }
}

// One sprite shared by the progress indicator and the install scene. Drawing
// contiguous runs keeps the frame cheap and crisp at fractional display scales.
fn ship(p: &Painter, center: Pos2, scale: f32, seconds: f32) {
    let rows = [
        "    rr          ",
        "    rrrr        ",
        "    riwrr       ",
        "   dwwwwwwww    ",
        "   dwwwwiibwww  ",
        "   diwwibbbwrrr ",
        "   diwwibcbwrrrr",
        "   diwwwbbwwrrr ",
        "   diiiiiiiirr  ",
        "   ddddddddd    ",
        "    ridrr       ",
        "    rrrr        ",
        "    rr          ",
    ];
    let top = center - vec2(8., 6.5) * scale;
    for i in 0..5 {
        let n = if i == 2 {
            5.
        } else if i % 2 == 1 {
            3.
        } else {
            2.
        };
        let w = n + (seconds * 16. + i as f32 * 4.).sin().round();
        let flame = if i == 2 {
            Color32::from_rgb(255, 238, 146)
        } else {
            Color32::from_rgb(255, 127, 54)
        };
        p.rect_filled(
            Rect::from_min_size(
                top + vec2(3. - w, 4. + i as f32) * scale,
                vec2(w, 1.) * scale,
            ),
            0,
            flame,
        );
    }
    for (y, row) in rows.iter().enumerate() {
        let mut x = 0;
        while x < row.len() {
            let c = row.as_bytes()[x];
            let a = x;
            while x < row.len() && row.as_bytes()[x] == c {
                x += 1;
            }
            let color = match c {
                b'r' => Color32::from_rgb(253, 95, 95),
                b'i' => Color32::from_rgb(165, 182, 252),
                b'w' => Color32::from_rgb(250, 244, 229),
                b'd' => Color32::from_rgb(80, 69, 168),
                b'b' => Color32::from_rgb(18, 43, 89),
                b'c' => Color32::from_rgb(88, 249, 255),
                _ => continue,
            };
            p.rect_filled(
                Rect::from_min_size(
                    top + vec2(a as f32, y as f32) * scale,
                    vec2((x - a) as f32, 1.) * scale,
                ),
                0,
                color,
            );
        }
    }
}

fn launch_scene(ui: &mut Ui, tint: Color32, time: f32) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 82.), Sense::hover());
    let p = ui.painter().with_clip_rect(r);
    let sky = Color32::from_rgb(9, 12, 32);
    p.rect_filled(r, 4, sky);
    for i in 0..56 {
        let f = i as f32;
        let layer = (i % 4 + 1) as f32;
        let x = (f * 107.7 - time * layer * 26.).rem_euclid(r.width());
        let y = (f * 42.7).rem_euclid(r.height());
        let at = r.min + vec2(x, y);
        let tone = if i % 3 == 0 {
            Color32::from_rgb(174, 138, 251)
        } else {
            tint
        };
        let color = sky.lerp_to_gamma(tone, 0.16 * layer + 0.11 * (time * 6. + f).sin());
        p.rect_filled(Rect::from_center_size(at, vec2(layer * 1.8, 2.)), 0, color);
        if i % 11 == 0 {
            p.rect_filled(Rect::from_center_size(at, vec2(2., 7.)), 0, color);
        }
    }
    let pos = r.center() + vec2((time * 1.9).sin() * 12., (time * 4.).sin() * 5.);
    for n in 0..27 {
        let offset = n as f32 * 0.37;
        let age = (offset + time * 1.6).fract();
        let tail = pos + vec2(-22. - age * 183., (4. + age * 17.) * (offset * 24.).sin());
        let hue =
            Color32::from_rgb(255, 187, 67).lerp_to_gamma(Color32::from_rgb(207, 60, 246), age);
        p.rect_filled(
            Rect::from_center_size(tail, vec2(10. - age * 7., 3.)),
            0,
            sky.lerp_to_gamma(hue, 1. - age),
        );
    }
    ship(&p, pos, 4., time);
}
