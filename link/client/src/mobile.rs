//! Android shell. The transaction and draft state lives in Link alongside the
//! desktop client. This renderer owns only transient touch and layout state.
use super::*;
pub(super) mod capture;
mod controls;
mod home;
mod remote;
#[cfg(test)]
mod tests;
mod version;
use controls::*;
pub(super) use remote::dismiss as dismiss_threads;

pub(super) use controls::input as field;

fn inset(r: Rect) -> Rect {
    let pad = if r.width() < 330. { 12. } else { 18. };
    r.shrink2(vec2(pad, 0.))
}
fn brand(ui: &Ui, r: Rect) {
    let mut p = r.left_center();
    for (title, sz, c) in [
        ("codex", 20., TEXT),
        (".rs", 20., Color32::from_rgb(255, 139, 94)),
        ("  LINK", 14., MINT),
    ] {
        let g = ui
            .painter()
            .layout_no_wrap(title.into(), FontId::monospace(sz), c);
        let size = g.size();
        ui.painter().galley(p - vec2(0., size.y * 0.5), g, c);
        p.x += size.x;
    }
}

fn navigation(
    ui: &Ui,
    r: Rect,
    en: bool,
    active: usize,
    pending: usize,
    update_ready: bool,
) -> usize {
    let row = r.height() < 55.;
    let mut selected = active;
    let seg = r.width() / 3.;
    let p = ui.painter();
    p.rect_filled(r, 0, FACE);
    rule(ui, r.min, r.width());
    let x = ui.ctx().animate_value_with_time(
        ui.id().with("nav-x"),
        active as f32,
        ui.style().animation_time,
    );
    block(
        p,
        pos2(r.left() + seg * (x + 0.5) - 20., r.top()),
        40.,
        3.,
        MINT,
    );
    let l = |a, b| tr(en, a, b);
    for (i, (art, label)) in [
        (Art::Monitor, l("设备", "Devices")),
        (Art::Chat, l("好友", "Friends")),
        (Art::Avatar, l("我的", "Me")),
    ]
    .into_iter()
    .enumerate()
    {
        let rec = Rect::from_min_size(r.min + vec2(seg * i as f32, 0.), vec2(seg, r.height()));
        let (clicked, press) = hit(ui, rec, ("nav", i), label, true);
        if clicked {
            selected = i;
        }
        let energy = (1. - (i as f32 - x).abs()).clamp(0., 1.);
        let center_pt = rec.center() + if row { vec2(-25., 0.) } else { vec2(0., -9.) };
        paint(ui, art, center_pt, 25., energy - press);
        let title = if row {
            rec.with_min_x(rec.left() + 29.)
        } else {
            rec.with_min_y(rec.bottom() - 25.)
        };
        center(ui, title, label, 13., SUB.lerp_to_gamma(MINT, energy));
        if (i == 0 && pending > 0) || (i == 2 && update_ready) {
            block(p, center_pt + vec2(11., -11.), 7., 7., GOLD);
        }
    }
    selected
}

// A small pixel skyline and a moving packet. Every sprite is nearest-neighbour
// and only the small moving squares change between frames.
fn skyline(ui: &mut Ui, h: f32, busy: bool) {
    let r = space(ui, h);
    if !ui.is_rect_visible(r) {
        return;
    }
    let mid = r.center();
    let p = ui.painter();
    let dim = Color32::from_rgb(26, 48, 52);
    let w = (r.width() / 15.).floor() as i32;
    for i in -w / 2..=w / 2 {
        for j in -2..=2 {
            let pt = mid + vec2(15. * i as f32, j as f32 * 14.);
            block(p, pt, 2., 2., dim);
        }
    }
    let gap = (r.width() * 0.24).min(85.);
    // Sweep once, then let the renderer sleep until the next packet.
    let t = if busy {
        tick(ui) * 1.75
    } else if ui.style().animation_time > 0. {
        let phase = ui.input(|i| i.time.rem_euclid(5.));
        if phase < 2. {
            ui.ctx().request_repaint();
        } else {
            ui.ctx()
                .request_repaint_after(Duration::from_secs_f64(5. - phase));
        }
        (phase * 0.5).min(1.) as f32
    } else {
        0.
    };
    for i in 0..9 {
        let a = i as f32 / 8.;
        let u = (a - t).rem_euclid(1.);
        block(
            p,
            mid + vec2((2. * a - 1.) * (gap - 31.) - 2., -2.),
            5.,
            5.,
            dim.lerp_to_gamma(MINT, 0.25 + 0.75 * u * u),
        );
    }
    for (x, y, col) in [
        (-1.35, -0.23, GOLD),
        (-0.65, 0.24, SKY),
        (0.66, -0.27, MINT),
        (1.4, 0.19, GOLD),
    ] {
        let pt = mid + vec2(x * gap, y * h);
        block(p, pt - vec2(3., 1.), 8., 2., col);
        block(p, pt - vec2(0., 4.), 2., 8., col);
    }
    paint(ui, Art::Terminal, mid - vec2(gap, 0.), 58., 0.);
    paint(ui, Art::Phone, mid + vec2(gap, 0.), 51., 0.);
}

impl Link {
    pub(super) fn confirm_delivery(&mut self, ui: &Ui, en: bool, b: &V) {
        let text = self.text_receipt.as_ref().is_some_and(|p| b["id"] == p.id);
        if !text && self.delivery_id() != b["id"].as_str() {
            self.confirm = None;
            return;
        }
        let prompt = tr(en, "离开当前对话？", "Leave this chat?");
        let why = if text {
            tr(
                en,
                "电脑还没确认接收，离开后请先核对会话。草稿会保留，消息不会自动重发。",
                "The PC has not confirmed receipt. Your draft will be kept. Check the chat before resending.",
            )
        } else {
            tr(
                en,
                "电脑还没确认收到附件。现在离开可能中断传输，消息不会自动重发。",
                "The PC has not confirmed receipt. Leaving may interrupt the transfer. Your message will not be resent.",
            )
        };
        if let Some(leave) = confirm(ui, en, Art::Clock, prompt, why, None, b) {
            self.confirm = None;
            if leave {
                if text {
                    self.finish_text(txt(&b["id"]), None);
                } else {
                    self.delivery_unknown();
                }
                match txt(&b["kind"]) {
                    "back" => self.leave(ui.ctx()),
                    kind @ ("new" | "open") => self.action(ui.ctx(), kind, txt(&b["thread"])),
                    _ => {}
                }
            }
            ui.ctx().request_repaint();
        }
    }

    pub(super) fn show_mobile(&mut self, ui: &mut Ui, en: bool) {
        ui.spacing_mut().item_spacing = vec2(0., 0.);
        ui.spacing_mut().interact_size.y = 22.;
        let safe = ui.available_rect_before_wrap();
        let bounds =
            Rect::from_center_size(safe.center(), vec2(safe.width().min(720.), safe.height()));
        let signed = self.logged_in();
        let remote = signed && !self.target.is_empty();
        let mut content = bounds;
        if signed && !remote {
            let nav_h = if bounds.height() < 480. { 48. } else { 66. };
            let nav = bounds.with_min_y(bounds.bottom() - nav_h);
            content.max.y = nav.top();
            let choice = navigation(
                ui,
                nav,
                en,
                self.tab,
                self.pending(),
                self.updater.available(),
            );
            if choice != self.tab {
                self.tab = choice;
                self.confirm = None;
                if self.online {
                    self.error.clear();
                }
                ui.ctx().request_repaint();
            }
        }
        let page = Id::new(("pocket", signed, self.register, self.tab, &self.target));
        if !remote {
            dismiss_threads(ui.ctx());
        }
        let rect = if signed {
            content
        } else {
            Rect::from_center_size(
                content.center(),
                vec2(content.width().min(500.), content.height()),
            )
        };
        let mut body = area(ui, inset(rect), page);
        skin::enter(&mut body, page);
        if remote {
            self.remote(&mut body, en);
        } else {
            ScrollArea::vertical()
                .id_salt(page)
                .auto_shrink([false, false])
                .show(&mut body, |ui| {
                    if signed {
                        self.home(ui, en);
                    } else {
                        self.auth_screen(ui, en, rect.height());
                    }
                    ui.add_space(14.);
                });
        }
        if let Some((title, b)) = self.confirm.clone() {
            self.confirm_action(ui, en, title, b);
        }
    }
    fn auth_screen(&mut self, ui: &mut Ui, en: bool, height: f32) {
        let l = |a, b| tr(en, a, b);
        let register = self.register;
        let r = space(ui, 52.);
        brand(ui, r);
        let tag = r.with_min_x(r.right() - 78.).shrink2(vec2(0., 13.));
        chip(ui, tag, "ANDROID", MINT);
        if height > if register { 642. } else { 570. } {
            skyline(
                ui,
                ((height - if register { 525. } else { 475. }) * 0.55).clamp(74., 142.),
                self.busy,
            );
        }
        ui.add_space(6.);
        body(
            ui,
            if register {
                l("创建 Link 账号", "Create a Link account")
            } else {
                l("连接你的设备", "Connect your devices")
            },
            if ui.available_width() < 285. {
                23.
            } else {
                26.
            },
            TEXT,
        );
        ui.add_space(6.);
        body(
            ui,
            if register {
                l(
                    "用管理员提供的邀请码注册。",
                    "Use the invitation from your administrator.",
                )
            } else {
                l(
                    "同账号设备自动同步，好友连接需你同意。",
                    "Your devices sync. You approve friend access.",
                )
            },
            14.,
            SUB,
        );
        ui.add_space(18.);
        ui.add_enabled_ui(!self.busy, |ui| {
            self.field(
                ui,
                0,
                if register {
                    l(
                        "注册账号 · 3–32 位字母、数字、_ 或 -",
                        "Choose a username · 3–32 letters, digits, _ or -",
                    )
                } else {
                    l(
                        "登录账号 · 输入 Link 账号",
                        "Username · Enter your Link username",
                    )
                },
            );
            ui.add_space(8.);
            self.field(ui, 1, l("密码 · 至少 6 位", "Password · 6+ characters"));
            if register {
                ui.add_space(8.);
                self.field(
                    ui,
                    2,
                    l("管理员邀请码 · 4 位", "Invite code · 4 characters"),
                );
            }
            ui.add_space(8.);
            self.field(
                ui,
                3,
                l(
                    "设备名 · 为这台手机起个名字",
                    "Device name · Name this phone",
                ),
            );
        });
        if !self.error.is_empty() {
            ui.add_space(10.);
            notice(ui, en, &self.error);
        }
        ui.add_space(15.);
        let r = space(ui, 52.);
        let title = if self.busy {
            l("正在连接", "Connecting")
        } else if register {
            l("创建账号", "Create account")
        } else {
            l("登录", "Sign in")
        };
        if action(ui, r, ("submit", register), title, Tone::Solid, !self.busy) {
            self.authenticate(ui.ctx(), en);
        }
        if self.busy {
            dots(ui, r.right_center() - vec2(24., 0.), MINT);
        }
        let r = space(ui, 48.);
        if action(
            ui,
            r,
            ("switch", register),
            if register {
                l("已有账号？返回登录", "Already registered? Sign in")
            } else {
                l("使用邀请码注册", "Register with an invite")
            },
            Tone::Text,
            !self.busy,
        ) {
            self.switch_auth();
            ui.ctx().request_repaint();
        }
        ui.add_space(10.);
        body(
            ui,
            l(
                "仅使用 Link 独立账号，请勿输入 OpenAI 密码或密钥。中继服务可读取同步内容。",
                "Use a Link account only. Never enter an OpenAI password or key. The relay can read shared data.",
            ),
            12.5,
            SUB,
        );
        self.version(ui, en);
    }
}

fn notice(ui: &mut Ui, en: bool, message: &str) {
    let message = match message {
        "Attachment unconfirmed" => tr(
            en,
            "电脑未确认接收。再次发送前请核对会话。",
            "No receipt from the PC. Check the chat before resending.",
        ),
        "Attachment declined" => tr(
            en,
            "附件未被接收，请检查连接和权限。",
            "Attachment not accepted. Check access and connection.",
        ),
        _ => message,
    };
    Frame::NONE
        .fill(FACE.lerp_to_gamma(ROSE, 0.08))
        .inner_margin(10)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.spacing_mut().item_spacing.x = 8.;
            skin::notice(ui, en, message);
        });
}

pub(super) fn confirm(
    ui: &Ui,
    en: bool,
    icon: Art,
    heading: &str,
    explanation: &str,
    note: Option<&str>,
    b: &V,
) -> Option<bool> {
    let l = |a, b| tr(en, a, b);
    let (accept, tone) = match txt(&b["op"]) {
        "leave_upload" => (l("仍然离开", "Leave anyway"), Tone::Danger),
        "remove" => (l("移除", "Remove"), Tone::Danger),
        "revoke" => (l("移除设备", "Revoke"), Tone::Danger),
        "logout" => (l("退出", "Sign out"), Tone::Danger),
        "permit" => (l("允许连接", "Allow"), Tone::Solid),
        "send" if b["action"]["kind"] == "stop" => (l("停止任务", "Stop"), Tone::Danger),
        "send" if b["action"]["kind"] == "deny" => (l("拒绝", "Deny"), Tone::Danger),
        _ => (l("确认", "Confirm"), Tone::Solid),
    };
    let safe = ui.available_rect_before_wrap();
    let mut answer = None;
    let response = Modal::new(Id::new("link-confirm"))
        .backdrop_color(Color32::from_black_alpha(185))
        .frame(Frame::NONE)
        .show(ui.ctx(), |ui| {
            ui.set_width((safe.width() - 32.).clamp(190., 390.));
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            panel_group(ui, |ui| {
                let title = ui.painter().layout(
                    heading.to_owned(),
                    FontId::proportional(17.),
                    TEXT,
                    (ui.available_width() - 40.).max(1.),
                );
                let r = space(ui, (title.size().y + 14.).max(42.));
                paint(ui, icon, r.left_center() + vec2(16., 0.), 28., 0.);
                ui.painter().galley(
                    r.left_center() + vec2(39., -title.size().y * 0.5),
                    title,
                    TEXT,
                );
                rule(ui, r.left_bottom(), r.width());
                ui.add_space(11.);
                ScrollArea::vertical()
                    .id_salt(("detail", heading, explanation))
                    .max_height((safe.height() - r.height() - 142.).clamp(35., 280.))
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        if b["op"] == "send"
                            && matches!(txt(&b["action"]["kind"]), "allow" | "deny")
                        {
                            transcript::approval(ui, en, true, explanation);
                        } else {
                            body(ui, explanation, 15., SUB);
                        }
                        if let Some(t) = note {
                            ui.add_space(10.);
                            body(ui, t, 14., GOLD);
                        }
                    });
                ui.add_space(14.);
                let [cancel, apply] = pair(space(ui, 48.));
                if action(
                    ui,
                    cancel,
                    "cancel",
                    if b["op"] == "leave_upload" {
                        l("继续等待", "Keep waiting")
                    } else {
                        l("取消", "Cancel")
                    },
                    Tone::Subtle,
                    true,
                ) {
                    answer = Some(false);
                }
                if action(
                    ui,
                    apply,
                    ("confirm", heading, explanation),
                    accept,
                    tone,
                    true,
                ) {
                    answer = Some(true);
                }
            });
        });
    if response.should_close() {
        Some(false)
    } else {
        answer
    }
}
