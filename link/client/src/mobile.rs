//! Android shell. The transaction and draft state lives in Link alongside the
//! desktop client. This renderer owns only transient touch and layout state.
use super::*;
pub(super) mod capture;
mod controls;
mod device;
pub use device::OnDevice;
mod home;
mod recreation;
pub use recreation::RetainedDrafts;
mod remote;
pub(super) mod rows;
#[cfg(test)]
mod tests;
mod version;
use controls::*;
pub(super) use remote::dismiss as dismiss_threads;

pub(super) use controls::input as field;

pub(super) struct LocalEcho {
    row: V,
    file: Option<String>,
    previous: usize,
    started: Instant,
}

impl LocalEcho {
    fn matches(&self, row: &V) -> bool {
        row["user"] == true
            && self.row["text"] == row["text"]
            && self.file.is_some() == row["files"].as_array().is_some_and(|a| !a.is_empty())
    }
    pub(super) fn seen(&self, rows: &[V]) -> bool {
        rows.iter()
            .filter(|row| self.matches(row))
            .nth(self.previous)
            .is_some()
    }
}

impl Link {
    pub(super) fn clear_mobile_echoes(&mut self) {
        self.confirmed_echoes.clear();
        self.mobile_echo = None;
        self.last_mobile_send = None;
    }
    pub(super) fn confirm_mobile_echo(&mut self, accepted: Option<bool>) {
        if let Some(echo) = self.mobile_echo.take()
            && accepted == Some(true)
            && self.pending_here()
            && !echo.seen(array(&self.view["rows"]))
        {
            if self.confirmed_echoes.len() >= 12 {
                self.confirmed_echoes.pop_front();
            }
            self.confirmed_echoes.push_back(echo);
        }
    }
}

fn inset(r: Rect) -> Rect {
    let pad = if r.width() < 330. { 12. } else { 18. };
    r.shrink2(vec2(pad, 0.))
}
fn brand(ui: &Ui, r: Rect) {
    let mut p = r.left_center();
    for (title, sz, c) in [
        ("codex", 20., palette(ui).text),
        (
            ".rs",
            20.,
            if ui.visuals().dark_mode {
                Color32::from_rgb(255, 139, 94)
            } else {
                Color32::from_rgb(180, 61, 14)
            },
        ),
        ("  LINK", 14., palette(ui).mint),
    ] {
        let g = ui
            .painter()
            .layout_no_wrap(title.into(), FontId::monospace(sz), c);
        let size = g.size();
        ui.painter().galley(p - vec2(0., size.y * 0.5), g, c);
        p.x += size.x;
    }
}

const CHAT_TAB: usize = 3;

fn tab_bar(bounds: Rect) -> Rect {
    let height = if bounds.height() < 480. { 50. } else { 62. };
    bounds.with_min_y((bounds.bottom() - height).max(bounds.top()))
}

fn navigation(
    ui: &Ui,
    r: Rect,
    en: bool,
    active: usize,
    pending: usize,
    update_ready: bool,
) -> usize {
    let row = r.height() < 55. && r.width() > 440.;
    let mut selected = active;
    let seg = r.width() / 4.;
    let p = ui.painter();
    let colors = palette(ui);
    let mut bg = p.clone();
    // Paint continuously behind gesture navigation while keeping every
    // hit target inside the actual non-rectangular display's safe area.
    let screen = ui.ctx().content_rect();
    bg.set_clip_rect(screen);
    bg.rect_filled(screen.with_min_y(r.top()), 0, colors.face);
    bg.rect_filled(
        Rect::from_min_size(pos2(screen.left(), r.top()), vec2(screen.width(), 1.)),
        0,
        colors.edge,
    );
    let x = ui.ctx().animate_value_with_time(
        Id::new("pocket-navigation-position"),
        ((active + 1) % 4) as f32,
        ui.style().animation_time,
    );
    let at = pos2(r.left() + seg * (x + 0.5), r.top());
    let rail = Rect::from_center_size(at + vec2(0., 1.), vec2(seg.min(36.), 2.));
    p.rect_filled(rail, 0, colors.mint);
    let l = |a, b| tr(en, a, b);
    for (slot, (tab, art, label)) in [
        (CHAT_TAB, Art::Terminal, l("聊天", "Chat")),
        (0, Art::Monitor, l("设备", "Devices")),
        (1, Art::Chat, l("好友", "Friends")),
        (2, Art::Avatar, l("我的", "Me")),
    ]
    .into_iter()
    .enumerate()
    {
        let rec = Rect::from_min_size(r.min + vec2(seg * slot as f32, 0.), vec2(seg, r.height()));
        let (clicked, press) = hit(ui, rec, ("nav", tab), label, true);
        if clicked {
            selected = tab;
        }
        let energy = (1. - (slot as f32 - x).abs()).clamp(0., 1.);
        let pt = if row {
            rec.center() + vec2(-26., 0.)
        } else {
            pos2(
                rec.center().x,
                rec.top() + (r.height() * 0.37).round() - energy,
            )
        };
        if energy > 0. || press > 0. {
            surface(
                p,
                rec.shrink2(vec2(6., 5.)),
                colors.mint.gamma_multiply(0.09 * energy + 0.08 * press),
                Stroke::NONE,
            );
        }
        paint(
            ui,
            art,
            pt,
            if r.height() < 55. { 20. } else { 23. },
            energy - press,
        );
        let title = if row {
            rec.with_min_x(rec.left() + 28.)
        } else {
            Rect::from_min_max(
                pos2(rec.left(), rec.bottom() - 21.),
                pos2(rec.right(), rec.bottom() - 4.),
            )
        };
        center(
            ui,
            title,
            label,
            12.,
            colors.sub.lerp_to_gamma(colors.mint, energy),
        );
        if (tab == 0 && pending > 0) || (tab == 2 && update_ready) {
            block(p, pt + vec2(11., -11.), 7., 7., colors.gold);
        }
    }
    selected
}

fn settings_entry(ui: &mut Ui, en: bool) {
    ui.add_space(12.);
    if controls::folder_item(
        ui,
        Art::Shield,
        tr(en, "设置", "Settings"),
        tr(en, "扩展与技能 · 手机操作", "Extensions · Phone Use"),
        "›",
        true,
    ) {
        ui.ctx().data_mut(|d| {
            d.insert_temp(Id::new("open-core"), true);
            d.insert_temp(Id::new("open-settings"), true);
        });
    }
}

fn appearance(ui: &mut Ui, en: bool) {
    let light = !ui.visuals().dark_mode;
    let row = space(ui, 56.);
    let [title, choices] = split(row, (row.width() * 0.59).min(184.));
    line(
        ui,
        title.left_center(),
        title.width(),
        tr(en, "主题", "Theme"),
        15.,
        palette(ui).text,
    );
    for (option, rect) in [false, true].into_iter().zip(pair(choices)) {
        let selected = light == option;
        let label = if option {
            tr(en, "浅色", "Light")
        } else {
            tr(en, "深色", "Dark")
        };
        let (tap, press) = hit(ui, rect, ("appearance", option), label, true);
        let t = ui.ctx().animate_bool_with_time(
            ui.id().with(("appearance", option)),
            selected,
            ui.style().animation_time,
        );
        let p = palette(ui);
        let edge = p.edge.lerp_to_gamma(p.mint, t);
        let box_rect = rect.shrink2(vec2(1., 7. + press * 0.5));
        surface(
            ui.painter(),
            box_rect,
            p.raised.lerp_to_gamma(p.mint, t * 0.14),
            Stroke::new(1_f32, edge),
        );
        if t > 0.05 {
            block(
                ui.painter(),
                box_rect.left_bottom() + vec2(1., -2.),
                (box_rect.width() - 2.).max(0.),
                2.,
                p.mint.gamma_multiply(t),
            );
        }
        center(ui, rect, label, 14., p.sub.lerp_to_gamma(p.mint, t));
        if tap && !selected {
            ui.ctx()
                .data_mut(|d| d.insert_temp(Id::new("light-mode"), option));
        }
    }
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
    let frame = r.shrink2(vec2(0., 3.));
    surface(
        p,
        frame,
        palette(ui).face,
        Stroke::new(1_f32, palette(ui).edge),
    );
    let dim = palette(ui).edge;
    let w = ((frame.width() - 16.) / 15.).floor() as i32;
    for i in -w / 2..=w / 2 {
        for j in -2..=2 {
            let pt = mid + vec2(15. * i as f32, j as f32 * 14.);
            if frame.shrink(4.).contains(pt) {
                block(p, pt, 2., 2., dim.gamma_multiply(0.75));
            }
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
            dim.lerp_to_gamma(palette(ui).mint, 0.25 + 0.75 * u * u),
        );
    }
    for (x, y, col) in [
        (-1.35, -0.23, palette(ui).gold),
        (-0.65, 0.24, palette(ui).sky),
        (0.66, -0.27, palette(ui).mint),
        (1.4, 0.19, palette(ui).gold),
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

    pub fn select_home_tab(&mut self, tab: usize) {
        if tab < CHAT_TAB {
            self.tab = tab;
            self.confirm = None;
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
        if !remote && bounds.height() >= 280. {
            let nav = tab_bar(bounds);
            content.max.y = nav.top();
            let choice = navigation(
                ui,
                nav,
                en,
                self.tab,
                self.pending(),
                self.updater.available(),
            );
            if choice == CHAT_TAB && self.confirm.is_none() {
                self.commit_edit(None);
                ui.ctx()
                    .data_mut(|d| d.insert_temp(Id::new("open-core"), true));
            } else if choice != CHAT_TAB && choice != self.tab {
                self.tab = choice;
                self.confirm = None;
                if self.online {
                    self.error.clear();
                }
                ui.ctx().request_repaint();
            }
        }
        let page = Id::new(("pocket", signed, self.auth_mode, self.tab, &self.target));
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
                    } else if self.tab == 2 {
                        let top = space(ui, 51.);
                        brand(ui, top);
                        settings_entry(ui, en);
                        section(ui, tr(en, "显示与连接", "Display & connection"));
                        appearance(ui, en);
                        proxy_row(ui, en, "");
                        self.version(ui, en);
                        ui.add_space(15.);
                        let login = space(ui, 48.);
                        if action(
                            ui,
                            login,
                            "sign-in",
                            tr(en, "登录", "Sign in"),
                            Tone::Solid,
                            true,
                        ) {
                            self.tab = 0;
                        }
                    } else {
                        self.auth_screen(ui, en, content.height());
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
        let mode = self.auth_mode;
        let register = mode == AuthMode::Register;
        let r = space(ui, 52.);
        brand(ui, r);
        let tag = r.with_min_x(r.right() - 78.).shrink2(vec2(0., 13.));
        chip(ui, tag, "ANDROID", palette(ui).mint);
        if height > if mode == AuthMode::SignIn { 570. } else { 680. } {
            skyline(
                ui,
                ((height - if mode == AuthMode::SignIn { 475. } else { 565. }) * 0.55)
                    .clamp(74., 142.),
                self.busy,
            );
        }
        ui.add_space(6.);
        body(
            ui,
            match mode {
                AuthMode::Register => l("创建 codex.rs 账号", "Create a codex.rs account"),
                AuthMode::Reset => l("重置账号密码", "Reset your password"),
                AuthMode::SignIn if self.tab == 1 => l("登录后查看好友", "Sign in to see friends"),
                AuthMode::SignIn => l("连接你的设备", "Connect your devices"),
            },
            if ui.available_width() < 285. {
                23.
            } else {
                26.
            },
            palette(ui).text,
        );
        ui.add_space(6.);
        body(
            ui,
            match mode {
                AuthMode::Register => l(
                    "用管理员提供的邀请码注册，并绑定恢复邮箱。",
                    "Register with an admin invite and a recovery email.",
                ),
                AuthMode::Reset => l(
                    "输入账号或绑定邮箱接收 6 位验证码。重置后所有设备会退出登录。",
                    "Enter your username or bound email for a 6-digit code. Resets sign out all devices.",
                ),
                AuthMode::SignIn => l(
                    "同账号设备自动同步，好友连接需你同意。",
                    "Your devices sync. You approve friend access.",
                ),
            },
            14.,
            palette(ui).sub,
        );
        ui.add_space(18.);
        if mode == AuthMode::Reset {
            let cooldown = Self::cooldown_left(ui.ctx(), self.reset_cooldown);
            ui.add_enabled_ui(!self.busy, |ui| {
                self.field(
                    ui,
                    8,
                    l(
                        "账号或绑定邮箱 · 输入 codex.rs 账号或邮箱",
                        "Account or email · Enter username or email",
                    ),
                );
            });
            ui.add_space(10.);
            let send_label = if self.busy && !self.reset_sent {
                l("正在发送", "Sending").to_owned()
            } else if cooldown > 0 {
                if en {
                    format!("Resend in {cooldown}s")
                } else {
                    format!("{cooldown} 秒后重发")
                }
            } else if self.reset_sent {
                l("重新发送验证码", "Resend code").to_owned()
            } else {
                l("发送验证码", "Send reset code").to_owned()
            };
            let r = space(ui, 50.);
            if action(
                ui,
                r,
                "send-reset-code",
                &send_label,
                if self.reset_sent {
                    Tone::Subtle
                } else {
                    Tone::Solid
                },
                !self.busy && cooldown == 0,
            ) {
                self.request_reset_code(ui.ctx(), en);
            }
            if !self.reset_sent {
                let r = space(ui, 44.);
                if action(
                    ui,
                    r,
                    "have-reset-code",
                    l("已有验证码？直接填写", "Already have a code?"),
                    Tone::Text,
                    !self.busy,
                ) {
                    self.reset_sent = true;
                    self.error.clear();
                    ui.ctx().request_repaint();
                }
            }
            if !self.auth_info.is_empty() {
                ui.add_space(8.);
                info_notice(ui, Self::status_banner(en, &self.auth_info));
            }
            if self.reset_sent {
                ui.add_space(10.);
                ui.add_enabled_ui(!self.busy, |ui| {
                    self.field(
                        ui,
                        9,
                        l("邮箱验证码 · 6 位数字", "Verification code · 6 digits"),
                    );
                    ui.add_space(8.);
                    self.field(
                        ui,
                        10,
                        l("新密码 · 至少 6 位", "New password · 6+ characters"),
                    );
                    ui.add_space(8.);
                    self.field(
                        ui,
                        11,
                        l("确认新密码 · 再次输入", "Confirm password · Repeat"),
                    );
                });
            }
            if !self.error.is_empty() {
                ui.add_space(10.);
                notice(ui, en, &self.error);
            }
            ui.add_space(14.);
            if self.reset_sent {
                let r = space(ui, 52.);
                if action(
                    ui,
                    r,
                    "confirm-reset",
                    if self.busy {
                        l("正在重置", "Resetting")
                    } else {
                        l("重置密码", "Reset password")
                    },
                    Tone::Solid,
                    !self.busy,
                ) {
                    self.confirm_reset_password(ui.ctx(), en);
                }
            }
            let r = space(ui, 48.);
            if action(
                ui,
                r,
                "reset-back",
                l("返回登录", "Back to sign in"),
                Tone::Text,
                !self.busy,
            ) {
                self.set_auth_mode(AuthMode::SignIn);
                ui.ctx().request_repaint();
            }
            ui.add_space(10.);
            body(
                ui,
                l(
                    "若账号尚未绑定邮箱，请联系管理员在管理后台重置密码。",
                    "If no email is bound to your account, ask your administrator to reset it.",
                ),
                12.5,
                palette(ui).sub,
            );
            ui.add_space(8.);
            section(ui, l("通用", "General"));
            proxy_row(ui, en, "");
            self.version(ui, en);
            return;
        }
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
                        "登录账号 · 输入 codex.rs 账号",
                        "Username · Enter your codex.rs username",
                    )
                },
            );
            if register {
                ui.add_space(8.);
                self.field(
                    ui,
                    7,
                    l(
                        "绑定邮箱 · 用于找回密码",
                        "Email · Used for password recovery",
                    ),
                );
            }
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
        if !self.auth_info.is_empty() {
            ui.add_space(10.);
            info_notice(ui, Self::status_banner(en, &self.auth_info));
        }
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
            dots(ui, r.right_center() - vec2(24., 0.), palette(ui).mint);
        }
        if register {
            let r = space(ui, 48.);
            if action(
                ui,
                r,
                ("switch", register),
                l("已有账号？返回登录", "Already registered? Sign in"),
                Tone::Text,
                !self.busy,
            ) {
                self.set_auth_mode(AuthMode::SignIn);
                ui.ctx().request_repaint();
            }
        } else {
            let [left, right] = pair(space(ui, 48.));
            if action(
                ui,
                left,
                ("switch", false),
                l("邀请码注册", "Register"),
                Tone::Text,
                !self.busy,
            ) {
                self.set_auth_mode(AuthMode::Register);
                ui.ctx().request_repaint();
            }
            if action(
                ui,
                right,
                "forgot-password",
                l("忘记密码", "Forgot password"),
                Tone::Text,
                !self.busy,
            ) {
                self.set_auth_mode(AuthMode::Reset);
                ui.ctx().request_repaint();
            }
        }
        ui.add_space(10.);
        body(
            ui,
            l(
                "请使用 codex.rs 账号。请勿输入 OpenAI 密码或密钥。中继服务可读取同步内容。",
                "Use your codex.rs account. Never enter an OpenAI password or key. The relay can read shared data.",
            ),
            12.5,
            palette(ui).sub,
        );
        ui.add_space(8.);
        section(ui, l("通用", "General"));
        proxy_row(ui, en, "");
        self.version(ui, en);
    }
}

fn proxy_row(ui: &mut Ui, en: bool, status: &str) {
    let r = space(ui, 84.);
    if !ui.is_rect_visible(r) {
        return;
    }
    let current = network::route();
    let c = palette(ui);
    let title = tr(en, "网络代理", "Proxy");
    let header = r.with_max_y(r.top() + 32.);
    paint(
        ui,
        Art::Globe,
        header.left_center() + vec2(12., 0.),
        20.,
        0.,
    );
    line(
        ui,
        header.left_center() + vec2(30., 0.),
        78.,
        title,
        14.,
        c.text,
    );
    let suffix = if !status.is_empty() {
        status
    } else if matches!(current, network::Route::Custom(_)) {
        current.as_str().trim_start_matches("http://")
    } else {
        ""
    };
    if !suffix.is_empty() {
        line(
            ui,
            header.left_center() + vec2(108., 0.),
            (r.width() - 110.).max(30.),
            suffix,
            12.,
            c.sub,
        );
    }
    let stride = (r.width() + 5.) / 3.;
    for (i, (choice, label, selected)) in [
        ("system", tr(en, "系统", "System"), current.is_system()),
        (
            "direct",
            tr(en, "直连", "Direct"),
            current == network::Route::Direct,
        ),
        (
            "custom",
            tr(en, "自定义", "Custom"),
            matches!(current, network::Route::Custom(_)),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let slot =
            Rect::from_min_size(r.min + vec2(i as f32 * stride, 32.), vec2(stride - 5., 46.));
        let (tap, press) = hit(ui, slot, ("proxy", choice), label, true);
        let fill = ui.ctx().animate_bool_with_time(
            ui.id().with(("proxy-on", choice)),
            selected,
            ui.style().animation_time,
        );
        surface(
            ui.painter(),
            slot.shrink(1. + press * 0.5),
            c.raised.lerp_to_gamma(c.mint, 0.14 * fill + press * 0.10),
            Stroke::new(1_f32, c.edge.lerp_to_gamma(c.mint, fill * 0.85)),
        );
        center(ui, slot, label, 14., if selected { c.mint } else { c.text });
        if tap && (!selected || choice == "custom") {
            ui.ctx()
                .data_mut(|d| d.insert_temp(Id::new("proxy-route"), choice.to_owned()));
            ui.ctx().request_repaint();
        }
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
    let p = palette(ui);
    let slot = ui.painter().add(Shape::Noop);
    let rect = Frame::NONE
        .inner_margin(Margin {
            left: 13,
            right: 10,
            top: 9,
            bottom: 9,
        })
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.spacing_mut().item_spacing.x = 8.;
            skin::notice(ui, en, message);
        })
        .response
        .rect;
    ui.painter().set(
        slot,
        desktop::frame_shape(
            ui.painter(),
            rect,
            p.face.lerp_to_gamma(p.rose, 0.10),
            Stroke::new(1_f32, p.rose.gamma_multiply(0.5)),
        ),
    );
    block(
        ui.painter(),
        rect.left_top() + vec2(1., 1.),
        3.,
        (rect.height() - 2.).max(0.),
        p.rose,
    );
}

fn info_notice(ui: &mut Ui, message: &str) {
    let p = palette(ui);
    let slot = ui.painter().add(Shape::Noop);
    let rect = Frame::NONE
        .inner_margin(Margin {
            left: 13,
            right: 10,
            top: 9,
            bottom: 9,
        })
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            body(ui, message, 13.5, p.mint);
        })
        .response
        .rect;
    ui.painter().set(
        slot,
        desktop::frame_shape(
            ui.painter(),
            rect,
            p.face.lerp_to_gamma(p.mint, 0.10),
            Stroke::new(1_f32, p.mint.gamma_multiply(0.5)),
        ),
    );
    block(
        ui.painter(),
        rect.left_top() + vec2(1., 1.),
        3.,
        (rect.height() - 2.).max(0.),
        p.mint,
    );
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
        "send" if b["action"]["kind"] == "update" => (l("远程更新", "Update"), Tone::Solid),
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
                    palette(ui).text,
                    (ui.available_width() - 40.).max(1.),
                );
                let r = space(ui, (title.size().y + 14.).max(42.));
                paint(ui, icon, r.left_center() + vec2(16., 0.), 28., 0.);
                ui.painter().galley(
                    r.left_center() + vec2(39., -title.size().y * 0.5),
                    title,
                    palette(ui).text,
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
                            body(ui, explanation, 15., palette(ui).sub);
                        }
                        if let Some(t) = note {
                            ui.add_space(10.);
                            body(ui, t, 14., palette(ui).gold);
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

impl Link {
    pub fn typeface_dialog(ctx: &Context, safe: Rect, en: bool) {
        let id = Id::new("font-selector");
        if !ctx.data(|d| d.get_temp::<bool>(id)).unwrap_or_default() {
            return;
        }
        let l = |a, b| tr(en, a, b);
        let mut done = false;
        let response=Modal::new(id)
            .backdrop_color(Color32::from_black_alpha(185)).frame(Frame::NONE)
            .show(ctx,|ui|{
                ui.set_width((safe.width()-32.).clamp(190.,390.));
                ui.spacing_mut().item_spacing=Vec2::ZERO;
                panel_group(ui,|ui|{
                    ScrollArea::vertical().max_height((safe.height()-64.).max(90.)).show(ui,|ui|{
                        section(ui,l("界面字体","Typeface"));
                        body(ui,l("使用本机的微软雅黑（msyh.ttc）。仅在本机保存。","Select a local copy of Microsoft YaHei (msyh.ttc). It stays on this device."),14.,palette(ui).sub);
                        ui.add_space(10.);
                        let pick=space(ui,46.);
                        if action(ui,pick,"load-face",l("导入字体","Import typeface"),Tone::Solid,true){
                            ui.ctx().data_mut(|d|d.insert_temp(Id::new("font-action"),true));done=true;
                        }
                        ui.add_space(6.);
                        let [reset,back]=pair(space(ui,46.));
                        if action(ui,reset,"reset-face",l("恢复默认","Use default"),Tone::Subtle,true) {
                            ui.ctx().data_mut(|d|d.insert_temp(Id::new("font-action"),false));done=true;
                        }
                        done |= action(ui,back,"cancel-face",l("取消","Cancel"),Tone::Subtle,true);
                    });
                });
            });
        if done || response.should_close() {
            ctx.data_mut(|d| d.remove::<bool>(id));
            ctx.request_repaint();
        }
    }
}
