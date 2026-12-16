use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Tone {
    Success,
    Info,
    Warn,
    Error,
}

impl Tone {
    pub(super) fn classify(text: &str, force_error: bool) -> Self {
        if force_error {
            return Self::Error;
        }
        let lower = text.to_ascii_lowercase();
        if text.contains("失败")
            || text.contains("无法")
            || text.contains("错误")
            || text.contains("不受支持")
            || text.contains("超时")
            || lower.contains("failed")
            || lower.contains("unable")
            || lower.contains("cannot")
            || lower.contains("unsupported")
            || lower.contains("error")
            || lower.contains("timed out")
            || text.starts_with('[')
        {
            return Self::Error;
        }
        if text.contains("请先")
            || text.contains("结束后")
            || text.contains("保存后")
            || lower.contains("finish ")
            || lower.contains("wait ")
            || lower.contains("save to apply")
        {
            return Self::Warn;
        }
        if text.contains("已删除")
            || text.contains("已保存")
            || text.contains("已恢复")
            || text.contains("已导出")
            || text.contains("已导入")
            || text.contains("已创建")
            || text.contains("已复制")
            || text.contains("已开启")
            || text.contains("已关闭")
            || lower.contains("deleted")
            || lower.contains("saved")
            || lower.contains("restored")
            || lower.contains("exported")
            || lower.contains("imported")
            || lower.contains("created")
            || lower.contains("copied")
            || lower.contains("added")
        {
            return Self::Success;
        }
        Self::Info
    }

    pub(super) fn color(self, ui: &Ui) -> Color32 {
        match self {
            Self::Success => {
                if ui.visuals().dark_mode {
                    Color32::from_rgb(76, 232, 154)
                } else {
                    Color32::from_rgb(0, 122, 74)
                }
            }
            Self::Info => accent(ui),
            Self::Warn => {
                if ui.visuals().dark_mode {
                    Color32::from_rgb(255, 194, 72)
                } else {
                    Color32::from_rgb(162, 92, 0)
                }
            }
            Self::Error => ui.visuals().error_fg_color,
        }
    }

    fn lifetime(self) -> Option<Duration> {
        match self {
            Self::Success => Some(Duration::from_millis(3600)),
            Self::Info => Some(Duration::from_millis(4200)),
            Self::Warn => Some(Duration::from_millis(5500)),
            Self::Error => None,
        }
    }
}

/// Paint a crisp 2px pixel-grid status glyph matching `codex.rs` pixel controls.
pub(super) fn paint_badge(p: &Painter, center: Pos2, tone: Tone, color: Color32, alpha: f32) {
    let chip = Rect::from_center_size(center, Vec2::splat(20.0));
    crate::widgets::panel(
        p,
        chip,
        color.gamma_multiply(0.14 * alpha),
        Stroke::new(1.0_f32, color.gamma_multiply(0.38 * alpha)),
    );
    let fg = color.gamma_multiply(alpha);
    let unit = 2.0_f32;
    let px = |gx: f32, gy: f32| {
        p.rect_filled(
            Rect::from_center_size(center + vec2(gx * unit, gy * unit), Vec2::splat(unit)),
            0,
            fg,
        );
    };
    match tone {
        Tone::Success => {
            for (x, y) in [
                (-2.0, 0.5),
                (-1.0, 1.5),
                (0.0, 0.5),
                (1.0, -0.5),
                (2.0, -1.5),
            ] {
                px(x, y);
            }
        }
        Tone::Error | Tone::Warn => {
            for y in [-2.0, -1.0, 0.0] {
                px(0.0, y);
            }
            px(0.0, 2.0);
        }
        Tone::Info => {
            px(0.0, -2.0);
            for y in [0.0, 1.0, 2.0] {
                px(0.0, y);
            }
        }
    }
}

/// Reusable chamfered inline callout (e.g. inside settings cards / forms).
pub(super) fn inline_callout(ui: &mut Ui, text: &str, tone: Tone) {
    if text.is_empty() {
        return;
    }
    let color = tone.color(ui);
    let slot = ui.painter().add(Shape::Noop);
    let fill = ui
        .visuals()
        .panel_fill
        .lerp_to_gamma(color, if ui.visuals().dark_mode { 0.085 } else { 0.055 });
    let stroke = Stroke::new(1.0_f32, line(ui).color.lerp_to_gamma(color, 0.45));
    let rect = Frame::NONE
        .inner_margin(Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let (badge, _) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
                paint_badge(ui.painter(), badge.center(), tone, color, 1.0);
                ui.add(Label::new(RichText::new(text).size(13.0).color(ink(ui))).wrap());
            });
        })
        .response
        .rect;
    ui.painter().set(
        slot,
        crate::pixel::panel_shape(ui.painter(), rect, fill, stroke),
    );
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    Notice,
    ChatError,
    Navigation,
}

#[derive(Default)]
pub(super) struct Tray {
    key: String,
    source: Option<Source>,
    shown_at: Option<Instant>,
    paused_at: Option<Instant>,
    paused_total: Duration,
    leaving: Option<(String, Tone, Instant)>,
}

impl Tray {
    fn sync(&mut self, active: Option<(Source, &str, Tone)>) {
        match active {
            Some((src, text, _)) => {
                if self.source != Some(src) || self.key != text {
                    self.key = text.to_owned();
                    self.source = Some(src);
                    self.shown_at = Some(Instant::now());
                    self.paused_at = None;
                    self.paused_total = Duration::ZERO;
                    self.leaving = None;
                }
            }
            None => {
                self.key.clear();
                self.source = None;
                self.shown_at = None;
                self.paused_at = None;
                self.paused_total = Duration::ZERO;
            }
        }
    }

    fn elapsed(&self) -> Duration {
        let Some(start) = self.shown_at else {
            return Duration::ZERO;
        };
        let paused = self.paused_total
            + self
                .paused_at
                .map_or(Duration::ZERO, |since| since.elapsed());
        start.elapsed().saturating_sub(paused)
    }

    fn set_hover(&mut self, hovered: bool) {
        if hovered {
            if self.paused_at.is_none() {
                self.paused_at = Some(Instant::now());
            }
        } else if let Some(since) = self.paused_at.take() {
            self.paused_total += since.elapsed();
        }
    }

    fn dismiss(&mut self, text: String, tone: Tone, animated: bool) {
        if animated && !text.is_empty() {
            self.leaving = Some((text, tone, Instant::now()));
        } else {
            self.leaving = None;
        }
        self.key.clear();
        self.source = None;
        self.shown_at = None;
        self.paused_at = None;
        self.paused_total = Duration::ZERO;
    }
}

impl App {
    pub(super) fn notice_overlay(&mut self, ctx: &Context) {
        let show_chat_error =
            !self.chat.error.is_empty() && (self.page == Page::Chat || self.page.is_plugins());
        let nav_err = (self.page == Page::Chat)
            .then_some(self.chat.navigation_error.as_ref())
            .flatten()
            .map(|(target, reason)| {
                (
                    format!(
                        "{} · {}",
                        tr("未能打开对话", "Could not open chat"),
                        target.title
                    ),
                    format!("{}\n{reason}", target.title),
                )
            });

        let active = if !self.notice.is_empty() {
            let tone = Tone::classify(&self.notice, false);
            Some((
                Source::Notice,
                self.notice.clone(),
                self.notice.clone(),
                tone,
            ))
        } else if let Some((caption, detail)) = nav_err {
            Some((Source::Navigation, caption, detail, Tone::Warn))
        } else if show_chat_error {
            Some((
                Source::ChatError,
                self.chat.error.clone(),
                self.chat.error.clone(),
                Tone::Error,
            ))
        } else {
            None
        };

        self.notice_tray.sync(
            active
                .as_ref()
                .map(|(src, text, _, tone)| (*src, text.as_str(), *tone)),
        );

        let motion = ctx.style().animation_time > 0.0;
        let can_reconnect = !self.chat.ready && !self.chat.waiting("initialize");

        // Determine what to paint: either the live toast or a brief fade-out ghost.
        let (src, display_text, hover_detail, tone, alpha, slide_y, progress) =
            if let Some((src, text, detail, tone)) = active {
                let elapsed = self.notice_tray.elapsed();
                if let Some(limit) = tone.lifetime() {
                    if src == Source::Notice && elapsed >= limit {
                        self.notice.clear();
                        self.notice_tray.dismiss(text, tone, motion);
                        ctx.request_repaint();
                        return;
                    }
                    ctx.request_repaint_after(Duration::from_millis(33));
                }
                let enter = if motion {
                    let t = (self
                        .notice_tray
                        .shown_at
                        .map_or(1.0, |s| s.elapsed().as_secs_f32())
                        / 0.20)
                        .clamp(0.0, 1.0);
                    if t < 1.0 {
                        ctx.request_repaint();
                    }
                    ease(t)
                } else {
                    1.0
                };
                let rem = tone
                    .lifetime()
                    .filter(|_| src == Source::Notice)
                    .map(|lim| (1.0 - elapsed.as_secs_f32() / lim.as_secs_f32()).clamp(0.0, 1.0));
                (
                    Some(src),
                    text,
                    detail,
                    tone,
                    enter,
                    (1.0 - enter) * -10.0,
                    rem,
                )
            } else if let Some((text, tone, left_at)) = self.notice_tray.leaving.clone() {
                let t = (left_at.elapsed().as_secs_f32() / 0.16).clamp(0.0, 1.0);
                if t >= 1.0 || !motion {
                    self.notice_tray.leaving = None;
                    return;
                }
                ctx.request_repaint();
                let k = 1.0 - ease(t);
                (None, text.clone(), text, tone, k, (1.0 - k) * -8.0, None)
            } else {
                return;
            };

        let content = ctx.available_rect();
        let max_w = (content.width() - 32.0).clamp(220.0, 468.0);
        let anchor_x = content.center().x;
        let anchor_y = content.top() + 10.0 + slide_y;

        let mut dismiss = false;
        let mut retry_nav = false;
        let mut reconnect = false;
        let mut hovered = false;

        Area::new(Id::new("codex-notice-toast"))
            .order(Order::Foreground)
            .interactable(src.is_some())
            .pivot(Align2::CENTER_TOP)
            .fixed_pos(pos2(anchor_x, anchor_y))
            .show(ctx, |ui| {
                ui.set_max_width(max_w);
                ui.multiply_opacity(alpha);

                let color = tone.color(ui);
                let dark = ui.visuals().dark_mode;
                let fill = ui
                    .visuals()
                    .window_fill
                    .lerp_to_gamma(ui.visuals().panel_fill, if dark { 0.24 } else { 0.12 })
                    .lerp_to_gamma(color, if dark { 0.065 } else { 0.04 });
                let stroke = Stroke::new(
                    1.0_f32,
                    line(ui)
                        .color
                        .lerp_to_gamma(color, if dark { 0.50 } else { 0.44 }),
                );

                let shadow_slot = ui.painter().add(Shape::Noop);
                let bg_slot = ui.painter().add(Shape::Noop);

                let inner = Frame::NONE
                    .inner_margin(Margin {
                        left: 11,
                        right: 8,
                        top: 8,
                        bottom: if progress.is_some() { 10 } else { 8 },
                    })
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 9.0;
                            let (badge_rect, _) =
                                ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
                            paint_badge(ui.painter(), badge_rect.center(), tone, color, alpha);

                            let action_reserve = if src == Some(Source::Navigation)
                                || (src.is_some()
                                    && src != Some(Source::Navigation)
                                    && can_reconnect)
                            {
                                102.0
                            } else {
                                32.0
                            };
                            let text_max = (max_w - 58.0 - action_reserve).max(96.0);
                            let summary = short(&display_text, 140);
                            let galley =
                                WidgetText::from(RichText::new(summary).size(13.5).color(ink(ui)))
                                    .into_galley(
                                        ui,
                                        Some(TextWrapMode::Wrap),
                                        text_max,
                                        TextStyle::Body,
                                    );
                            let text_w = galley.size().x.min(text_max);
                            let text_h = galley.size().y.max(20.0);
                            let (text_rect, text_res) =
                                ui.allocate_exact_size(vec2(text_w, text_h), Sense::hover());
                            ui.painter().galley(
                                pos2(
                                    text_rect.left(),
                                    text_rect.center().y - galley.size().y * 0.5,
                                ),
                                galley,
                                ink(ui),
                            );
                            if hover_detail != display_text || display_text.chars().count() > 64 {
                                text_res.on_hover_text(&hover_detail);
                            }

                            if src == Some(Source::Navigation) {
                                if ui
                                    .add(
                                        crate::widgets::Button::new(tr("重试", "Retry"))
                                            .selected(true)
                                            .min_size(vec2(52.0, 24.0)),
                                    )
                                    .clicked()
                                {
                                    retry_nav = true;
                                }
                            } else if src.is_some()
                                && can_reconnect
                                && ui
                                    .add(
                                        crate::widgets::Button::new(crate::i18n::text("重连"))
                                            .selected(true)
                                            .min_size(vec2(54.0, 24.0)),
                                    )
                                    .clicked()
                            {
                                reconnect = true;
                            }

                            if src.is_some() {
                                let (close_rect, close_res) =
                                    ui.allocate_exact_size(Vec2::splat(22.0), Sense::click());
                                let close_tint = if close_res.hovered() {
                                    Color32::from_rgb(235, 72, 84)
                                } else {
                                    muted(ui)
                                };
                                if close_res.hovered() {
                                    crate::widgets::panel(
                                        ui.painter(),
                                        close_rect,
                                        close_tint.gamma_multiply(0.12),
                                        Stroke::new(1.0_f32, close_tint.gamma_multiply(0.28)),
                                    );
                                }
                                ui.painter().text(
                                    close_rect.center(),
                                    Align2::CENTER_CENTER,
                                    char::from(Icon::X),
                                    FontId::new(14.5, FontFamily::Name("icons".into())),
                                    close_tint,
                                );
                                if close_res
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .on_hover_text(tr("关闭", "Dismiss"))
                                    .clicked()
                                {
                                    dismiss = true;
                                }
                            }
                        });
                    });

                let card = inner.response.rect;
                hovered = ui.rect_contains_pointer(card);

                // Soft drop shadow underneath the chamfered pixel card.
                let shadow_rect = card.translate(vec2(0.0, 3.0)).expand2(vec2(2.0, 1.0));
                ui.painter().set(
                    shadow_slot,
                    epaint::RectShape::filled(
                        shadow_rect,
                        CornerRadius::same(4),
                        Color32::from_black_alpha(if dark {
                            (110.0 * alpha) as u8
                        } else {
                            (34.0 * alpha) as u8
                        }),
                    ),
                );
                ui.painter().set(
                    bg_slot,
                    crate::pixel::panel_shape(ui.painter(), card, fill, stroke),
                );

                // Slim countdown progress bar along the bottom edge for auto-dismiss toasts.
                if let Some(frac) = progress {
                    let inset = 6.0;
                    let span = (card.width() - inset * 2.0).max(0.0);
                    if span > 2.0 {
                        let y = card.bottom() - 2.5;
                        ui.painter().hline(
                            card.left() + inset..=card.right() - inset,
                            y,
                            Stroke::new(1.5_f32, color.gamma_multiply(0.16 * alpha)),
                        );
                        ui.painter().hline(
                            card.left() + inset..=card.left() + inset + span * frac,
                            y,
                            Stroke::new(1.5_f32, color.gamma_multiply(0.68 * alpha)),
                        );
                    }
                }
            });

        if src.is_some() {
            self.notice_tray.set_hover(hovered);
        }

        if reconnect {
            self.reconnect(ctx);
        }
        if retry_nav && let Some((thread, _)) = self.chat.navigation_error.take() {
            self.notice_tray.dismiss(display_text, tone, false);
            self.chat.navigate(thread);
            if self.chat.loading.is_none() {
                self.reset_view();
            }
        } else if dismiss {
            match src {
                Some(Source::Notice) => self.notice.clear(),
                Some(Source::ChatError) => self.chat.error.clear(),
                Some(Source::Navigation) => self.chat.navigation_error = None,
                None => {}
            }
            self.notice_tray.dismiss(display_text, tone, motion);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notice_tones_classify_outcomes_consistently() {
        assert_eq!(Tone::classify("Deleted 1 chat", false), Tone::Success);
        assert_eq!(Tone::classify("已删除 3 个会话", false), Tone::Success);
        assert_eq!(Tone::classify("设置已保存", false), Tone::Success);
        assert_eq!(Tone::classify("Deleted 1 · 2 failed", false), Tone::Error);
        assert_eq!(
            Tone::classify("已删除 1 个会话，1 个失败", false),
            Tone::Error
        );
        assert_eq!(Tone::classify("Deletion failed (1)", false), Tone::Error);
        assert_eq!(Tone::classify("请先结束此会话的任务。", false), Tone::Warn);
        assert_eq!(Tone::classify("Anything", true), Tone::Error);
        assert_eq!(Tone::classify("Mode updated", false), Tone::Info);
    }

    #[tokio::test]
    async fn notice_overlay_renders_without_panicking_in_both_themes() {
        let ctx = Context::default();
        fonts(&ctx);
        for dark in [true, false] {
            let settings = Settings {
                dark,
                reduced_motion: true,
                ..Default::default()
            };
            let gateway = Gateway::new(settings.clone()).unwrap();
            let mut app = App::new(&ctx, settings, gateway);
            app.notice = "Deleted 1 chat".into();
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(960., 640.))),
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                app.notice_overlay(ctx);
            });
            assert_eq!(app.notice, "Deleted 1 chat");
        }
    }
}
