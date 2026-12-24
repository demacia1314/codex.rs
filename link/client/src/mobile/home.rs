use super::*;
use egui::collapsing_header::CollapsingState;

fn status(ui: &Ui, en: bool, online: bool, working: bool) -> (&'static str, Color32) {
    if !online {
        (tr(en, "离线", "Offline"), palette(ui).sub)
    } else if working {
        (tr(en, "工作中", "Working"), palette(ui).gold)
    } else {
        (tr(en, "在线", "Online"), palette(ui).mint)
    }
}

/// A continuous list, with actions identified by target and verb instead of
/// row index. Presence refreshes may reorder the list during a gesture.
struct Row<'a> {
    icon: Art,
    name: &'a str,
    info: &'a str,
    label: &'a str,
    color: Color32,
    disclosure: Option<Vec2>,
}
impl Row<'_> {
    fn show(&self, ui: &mut Ui, key: impl std::hash::Hash) -> bool {
        let r = space(ui, 76.);
        if !ui.is_rect_visible(r) {
            return false;
        }
        let card = r.shrink2(vec2(0., 4.));
        let (tap, down) = hit(
            ui,
            card,
            key,
            &format!("{} · {}", self.name, self.label),
            self.disclosure.is_some(),
        );
        let c = palette(ui);
        let side = (if self.label.is_empty() {
            0.
        } else {
            (ui.painter()
                .layout_no_wrap(self.label.to_owned(), FontId::proportional(12.), self.color)
                .size()
                .x
                + 18.)
                .min(card.width() * 0.36)
        }) + if self.disclosure.is_some() { 26. } else { 10. };
        let p = ui.painter();
        let draw = card.shrink(down * 0.5);
        surface(
            p,
            draw,
            c.face.lerp_to_gamma(self.color, down * 0.10),
            Stroke::new(1_f32, c.edge.lerp_to_gamma(self.color, down * 0.72)),
        );
        let strip = if self.color == c.sub {
            c.edge
        } else {
            self.color
        };
        block(
            p,
            draw.left_top() + vec2(1., 1.),
            2.,
            (draw.height() - 2.).max(0.),
            strip.gamma_multiply(0.85),
        );
        let at = draw.left_center() + vec2(28., 0.);
        surface(
            p,
            Rect::from_center_size(at, vec2(40., 40.)),
            c.raised,
            Stroke::new(1_f32, c.edge),
        );
        paint(ui, self.icon, at, 28., down);
        let w = (draw.width() - side - 64.).max(1.);
        line(
            ui,
            draw.left_center() + vec2(58., -10.),
            w,
            self.name,
            16.,
            c.text,
        );
        line(
            ui,
            draw.left_center() + vec2(58., 11.),
            w,
            self.info,
            12.5,
            c.sub,
        );
        if !self.label.is_empty() {
            let right_pad = if self.disclosure.is_some() {
                -24.
            } else {
                -10.
            };
            let tag = Rect::from_min_max(
                draw.right_center() - vec2(side, 11.),
                draw.right_center() + vec2(right_pad, 11.),
            );
            chip(ui, tag, self.label, self.color);
        }
        if let Some(dir) = self.disclosure {
            arrow(ui, draw.right_center() - vec2(12., 0.), dir, self.color);
        }
        tap
    }
}

impl Link {
    // Connection progress already has its own indicator. Keep the alert area
    // for actionable errors, including errors unrelated to a reconnect.
    pub(super) fn mobile_notice(&self) -> Option<&str> {
        match self.error.as_str() {
            "" => None,
            transport::OFFLINE if !self.online => None,
            message => Some(message),
        }
    }

    pub(super) fn home(&mut self, ui: &mut Ui, en: bool) {
        let l = |a, b| tr(en, a, b);
        let top = space(ui, 51.);
        brand(ui, top);
        let (state, c) = if self.online {
            (l("已连接", "Connected"), palette(ui).mint)
        } else if self.error.is_empty() && self.data.is_null() {
            (l("正在连接", "Connecting"), palette(ui).gold)
        } else {
            (l("正在重连", "Reconnecting"), palette(ui).gold)
        };
        let pill = top
            .with_min_x(top.right() - if en { 114. } else { 92. })
            .shrink2(vec2(0., 11.));
        surface(
            ui.painter(),
            pill,
            palette(ui).face.lerp_to_gamma(c, 0.10),
            Stroke::new(1_f32, c.gamma_multiply(0.45)),
        );
        center(ui, pill.with_min_x(pill.left() + 24.), state, 12.5, c);
        for i in 0..3 {
            let h = (i + 1) as f32 * 3.5;
            block(
                ui.painter(),
                pill.left_center() + vec2(8. + i as f32 * 4.5, 5.5 - h),
                3.,
                h,
                if self.online || i == 0 {
                    c
                } else {
                    palette(ui).edge
                },
            );
        }
        rule(ui, top.left_bottom(), top.width());
        ui.add_space(12.);
        if let Some(err) = self.mobile_notice() {
            notice(ui, en, err);
            ui.add_space(8.);
        }
        self.inbox(ui, en);
        match self.tab {
            1 => self.people(ui, en),
            2 => self.profile(ui, en),
            _ => self.peers(ui, en),
        }
    }

    pub(super) fn inbox(&mut self, ui: &mut Ui, en: bool) {
        let l = |a, b| tr(en, a, b);
        if !self.note.is_empty() {
            panel_group(ui, |ui| {
                section(ui, l("新留言", "New note"));
                body(ui, &self.note, 15., palette(ui).text);
                let r = space(ui, 48.);
                if action(
                    ui,
                    r,
                    "dismiss-note",
                    l("知道了", "Dismiss"),
                    Tone::Text,
                    true,
                ) {
                    self.note.clear();
                }
            });
            ui.add_space(8.);
        }
        let roster = self.data.clone();
        for item in array(&roster["links"]) {
            let active = item["allowed"] == true;
            let name = format!("@{}  ·  {}", txt(&item["user"]), txt(&item["label"]));
            let scope = access::scope(en, true, &item["level"]);
            let key = (txt(&item["id"]), txt(&item["request"]));
            panel_group(ui, |ui| {
                section(
                    ui,
                    if active {
                        l("正在共享", "Sharing now")
                    } else {
                        l("连接申请", "Connection request")
                    },
                );
                body(ui, &name, 16., palette(ui).text);
                body(ui, scope, 14., palette(ui).gold);
                ui.add_space(10.);
                let r = space(ui, 48.);
                let [refuse, permit] = pair(r);
                if !active
                    && action(
                        ui,
                        permit,
                        ("permit", key),
                        l("允许 30 分钟", "Allow 30 min"),
                        Tone::Solid,
                        self.online,
                    )
                {
                    self.confirm = Some((
                        format!("{name} · {scope} · {}", l("30 分钟", "30 min")),
                        json!({"op":"permit","device":item["id"],"request":item["request"],"level":item["level"]}),
                    ));
                }
                if action(
                    ui,
                    if active { r } else { refuse },
                    ("disconnect", key, active),
                    if active {
                        l("断开连接", "Disconnect")
                    } else {
                        l("拒绝", "Decline")
                    },
                    Tone::Danger,
                    self.online,
                ) {
                    self.send(ui.ctx(), json!({"op":"disconnect","device":item["id"]}));
                }
            });
            ui.add_space(8.);
        }
    }

    fn peers(&mut self, ui: &mut Ui, en: bool) {
        let l = |a, b| tr(en, a, b);
        let roster = self.data.clone();
        let peers = array(&roster["devices"]);
        let online = peers
            .iter()
            .filter(|v| self.online && v["online"] == true)
            .count();
        let working = peers
            .iter()
            .filter(|v| self.online && v["online"] == true && v["busy"] == true)
            .count();
        let r = space(ui, 80.);
        line(
            ui,
            r.left_top() + vec2(0., 23.),
            r.width() - 72.,
            l("设备", "Devices"),
            26.,
            palette(ui).text,
        );
        line(
            ui,
            r.left_bottom() - vec2(0., 23.),
            r.width() - 61.,
            &format!(
                "{online} {}    ·    {working} {}",
                l("台在线", "online"),
                l("台工作中", "working")
            ),
            14.,
            palette(ui).sub,
        );
        paint(ui, Art::Network, r.right_center() - vec2(32., 0.), 49., 0.);
        if peers.is_empty() {
            let r = space(ui, 58.);
            dots(ui, r.center(), palette(ui).mint);
            if self.online {
                let r = space(ui, 35.);
                center(
                    ui,
                    r,
                    l("正在同步设备", "Syncing devices"),
                    15.,
                    palette(ui).sub,
                );
            }
            return;
        }
        let alone = peers.len() == 1 && peers[0]["id"] == self.session["id"];
        let mut known = None;
        for d in peers {
            let own = d["user"] == self.session["user"];
            if known != Some(own) {
                if known.is_some() {
                    ui.add_space(16.);
                }
                section(
                    ui,
                    if own {
                        l("我的设备", "My devices")
                    } else {
                        l("好友共享", "Shared by friends")
                    },
                );
                if !own {
                    body(
                        ui,
                        l(
                            "每次需对方同意，连接最长 30 分钟。",
                            "Each connection needs approval and lasts up to 30 minutes.",
                        ),
                        13.,
                        palette(ui).sub,
                    );
                }
                known = Some(own);
            }
            let id = txt(&d["id"]);
            let me = d["id"] == self.session["id"];
            let online = self.online && d["online"] == true;
            let (state, color) = status(ui, en, online, d["busy"] == true);
            let phone = d["mobile"] == true;
            let connected = d["connected"] == true;
            let waiting = d["waiting"] == true;
            let (op, label, accent) = if !online || me {
                ("", state, color)
            } else if connected {
                let label = match (phone, d["level"] == 2) {
                    (true, true) => l("写留言", "Note"),
                    (true, false) => l("看状态", "Status"),
                    (false, true) => l("远程对话", "Chat"),
                    (false, false) => l("看对话", "View chat"),
                };
                ("watch", label, palette(ui).mint)
            } else if waiting {
                ("leave", l("取消申请", "Cancel"), palette(ui).gold)
            } else {
                ("connect", l("申请连接", "Request"), palette(ui).sky)
            };
            let user = txt(&d["user"]);
            let info = if me {
                format!("{}  ·  @{user}", l("本机", "This phone"))
            } else if !own {
                let scope = if waiting && online {
                    l("等待同意", "Awaiting approval")
                } else {
                    access::peer_scope(en, d)
                };
                format!("{scope}  ·  @{user}")
            } else if !online {
                l("设备上线后即可连接", "Connect when online").to_owned()
            } else {
                format!(
                    "{}  ·  {state}",
                    if phone {
                        "Android"
                    } else {
                        l("电脑", "Desktop")
                    }
                )
            };
            let row = Row {
                icon: if me {
                    Art::Phone
                } else {
                    access::device_art(d)
                },
                name: txt(&d["label"]),
                info: &info,
                label,
                color: accent,
                disclosure: (!op.is_empty()).then_some(Vec2::X),
            };
            if row.show(ui, (op, id)) {
                if op == "watch" {
                    self.watch(ui.ctx(), id);
                } else {
                    self.send(ui.ctx(), json!({"op":op,"device":id}));
                }
            }
        }
        if alone {
            ui.add_space(23.);
            empty(
                ui,
                Art::Terminal,
                l("连接另一台设备", "Link another device"),
                l("在电脑上登录此账号即可同步", "Sign in on your PC to sync."),
            );
        }
    }

    fn people(&mut self, ui: &mut Ui, en: bool) {
        let l = |a, b| tr(en, a, b);
        let (online, working) = self.presence().unwrap_or_default();
        let roster = self.data.clone();
        let friends = array(&roster["friends"]);
        let r = space(ui, 56.);
        line(
            ui,
            r.left_center(),
            r.width() - 130.,
            l("好友", "Friends"),
            26.,
            palette(ui).text,
        );
        let filter = r.with_min_x(r.right() - 138.).shrink2(vec2(0., 10.));
        surface(
            ui.painter(),
            filter,
            palette(ui).face,
            Stroke::new(1_f32, palette(ui).edge),
        );
        let [all, live] = pair(filter.shrink(2.));
        for (rec, mode, name) in [
            (all, false, l("全部", "All")),
            (live, true, l("在线", "Online")),
        ] {
            if hit(ui, rec, ("filter", mode), name, true).0 {
                self.online_only = mode;
            }
            if self.online_only == mode {
                chip(ui, rec, name, palette(ui).mint);
            } else {
                center(ui, rec, name, 12.5, palette(ui).sub);
            }
        }
        ui.add_space(7.);
        let [input, send] = split(space(ui, 50.), if en { 80. } else { 68. });
        self.field(
            &mut area(ui, input, "friend"),
            4,
            l("好友账号", "Friend’s codex.rs username"),
        );
        let pending = self.friend_pending.is_some();
        if action(
            ui,
            send,
            "add",
            if pending {
                l("发送中", "Sending")
            } else {
                l("申请", "Invite")
            },
            Tone::Solid,
            self.online && !pending && !self.inputs[4].trim().is_empty(),
        ) {
            self.request_friend(ui.ctx(), en);
        }
        ui.add_space(16.);
        section(
            ui,
            &format!(
                "{online} {}   ·   {working} {}",
                l("人在线", "online"),
                l("人工作中", "working")
            ),
        );
        let mut visible = 0;
        for f in friends {
            let accepted = f["accepted"] == true;
            let incoming = f["incoming"] == true;
            let live = self.online && f["online"] == true;
            if self.online_only && accepted && !live {
                continue;
            }
            visible += 1;
            let id = txt(&f["user"]);
            let name = format!("@{id}");
            let scopes = access::choices(en, true);
            let info = if accepted {
                format!(
                    "{}  ·  {}",
                    l("本机", "Phone"),
                    access::scope(en, true, &f["level"])
                )
            } else if incoming {
                l("收到好友申请", "Incoming request").into()
            } else {
                l("等待对方接受", "Request sent").into()
            };
            let (label, c) = if accepted {
                status(ui, en, live, f["working"] == true)
            } else {
                (l("待处理", "Pending"), palette(ui).gold)
            };
            let key = ui.make_persistent_id(("friend", txt(&self.session["id"]), id));
            let mut open =
                CollapsingState::load_with_default_open(ui.ctx(), key, !accepted && incoming);
            let row = Row {
                icon: Art::agent(id),
                name: &name,
                info: &info,
                label,
                color: c,
                disclosure: Some(if open.is_open() { Vec2::Y } else { Vec2::X }),
            };
            if row.show(ui, key.with("toggle")) {
                open.toggle(ui);
            }
            open.show_body_unindented(ui, |ui| {
                panel_group(ui, |ui| {
                    if ui
                        .painter()
                        .layout_no_wrap(name.clone(), FontId::proportional(16.5), palette(ui).text)
                        .size()
                        .x
                        > ui.available_width() - 124.
                    {
                        body(ui, &name, 14., palette(ui).text);
                        ui.add_space(8.);
                    }
                    if accepted {
                        section(ui, l("对方在这台手机上的权限", "Access to this phone"));
                        ui.add_space(8.);
                        let r = space(ui, 48.);
                        let w = (r.width() - 8.) / 3.;
                        for (level, text) in scopes.iter().enumerate() {
                            let rec = Rect::from_min_size(
                                r.min + vec2((w + 4.) * level as f32, 0.),
                                vec2(w, r.height()),
                            );
                            let active = f["level"] == level;
                            if action(
                                ui,
                                rec,
                                key.with(level),
                                text,
                                if active { Tone::Solid } else { Tone::Subtle },
                                self.online,
                            ) && !active
                            {
                                let b = json!({"op":"grant","user":id,"level":level});
                                if level == 0 {
                                    self.send(ui.ctx(), b);
                                } else {
                                    self.confirm = Some((format!("{name}  ·  {text}"), b));
                                }
                            }
                        }
                        ui.add_space(8.);
                        body(
                            ui,
                            access::explain(en, true, &f["level"]),
                            14.,
                            palette(ui).text,
                        );
                        ui.add_space(6.);
                        body(ui, access::grant_note(en), 13., palette(ui).sub);
                        ui.add_space(12.);
                    } else if incoming {
                        body(
                            ui,
                            l(
                                "接受后可查看彼此的在线状态，设备默认不共享。",
                                "Friends see your presence. Your devices stay private by default.",
                            ),
                            13.5,
                            palette(ui).sub,
                        );
                        ui.add_space(8.);
                    }
                    let r = space(ui, 48.);
                    let [cancel, accept] = pair(r);
                    let incoming = !accepted && incoming;
                    if incoming
                        && action(
                            ui,
                            accept,
                            key.with("accept"),
                            l("接受", "Accept"),
                            Tone::Solid,
                            self.online,
                        )
                    {
                        self.send(ui.ctx(), json!({"op":"accept","user":id}));
                    }
                    let caption = if accepted {
                        l("移除好友", "Remove friend")
                    } else if incoming {
                        l("拒绝", "Decline")
                    } else {
                        l("撤回申请", "Cancel request")
                    };
                    if action(
                        ui,
                        if incoming { cancel } else { r },
                        key.with(("remove", accepted, incoming)),
                        caption,
                        Tone::Danger,
                        self.online,
                    ) {
                        self.confirm = Some((name.clone(), json!({"op":"remove","user":id})));
                    }
                });
            });
        }
        if visible == 0 {
            ui.add_space(24.);
            empty(
                ui,
                Art::Chat,
                if friends.is_empty() {
                    l("还没有好友", "No friends yet")
                } else {
                    l("暂无在线好友", "No friends online")
                },
                l(
                    "用 codex.rs 账号发送好友申请",
                    "Add a friend by codex.rs username.",
                ),
            );
        }
    }

    fn profile(&mut self, ui: &mut Ui, en: bool) {
        let l = |a, b| tr(en, a, b);
        let name = format!("@{}", txt(&self.session["user"]));
        let r = space(ui, 102.);
        let (tap, press) = hit(ui, r, "copy", l("复制账号", "Copy username"), true);
        let c = palette(ui);
        let card = r.shrink(press * 0.5);
        surface(
            ui.painter(),
            card,
            c.face.lerp_to_gamma(c.mint, 0.06 + press * 0.06),
            Stroke::new(1_f32, c.edge.lerp_to_gamma(c.mint, 0.42 + press * 0.40)),
        );
        block(
            ui.painter(),
            card.left_top() + vec2(1., 1.),
            3.,
            (card.height() - 2.).max(0.),
            c.mint,
        );
        let avatar = card.left_center() + vec2(37., 0.);
        surface(
            ui.painter(),
            Rect::from_center_size(avatar, vec2(52., 52.)),
            c.raised,
            Stroke::new(1_f32, c.edge),
        );
        paint(ui, Art::Avatar, avatar, 40., press);
        let w = card.width() - 88.;
        line(
            ui,
            card.left_center() + vec2(74., -21.),
            w,
            &name,
            19.,
            c.text,
        );
        line(
            ui,
            card.left_center() + vec2(74., 2.),
            w,
            &format!(
                "{}  ·  {}",
                l("本机", "This phone"),
                txt(&self.session["label"])
            ),
            13.5,
            c.sub,
        );
        line(
            ui,
            card.left_center() + vec2(74., 25.),
            w,
            l("复制账号", "Copy username"),
            13.,
            c.mint,
        );
        if tap {
            self.copy_requested = true;
        }
        settings_entry(ui, en);
        section(ui, l("显示与连接", "Display & connection"));
        appearance(ui, en);
        proxy_row(ui, en, "");
        self.version(ui, en);
        ui.add_space(18.);
        section(ui, l("其他已登录设备", "Other signed-in devices"));
        let mut count = 0;
        for d in array(&self.data["devices"])
            .iter()
            .filter(|d| d["user"] == self.session["user"] && d["id"] != self.session["id"])
        {
            count += 1;
            let id = txt(&d["id"]);
            let suffix = id.get(id.len().saturating_sub(6)..).unwrap_or_default();
            let (state, _) = status(
                ui,
                en,
                self.online && d["online"] == true,
                d["busy"] == true,
            );
            let info = format!("{state}  ·  #{suffix}");
            let row = Row {
                icon: access::device_art(d),
                name: txt(&d["label"]),
                info: &info,
                label: l("移除", "Revoke"),
                color: palette(ui).rose,
                disclosure: self.online.then_some(Vec2::X),
            };
            if row.show(ui, ("revoke", id)) {
                self.confirm = Some((
                    format!("{}  ·  #{suffix}", row.name),
                    json!({"op":"revoke","device":id}),
                ));
            }
        }
        if count == 0 {
            empty(
                ui,
                Art::Phone,
                l("仅此设备", "Only this phone"),
                l("其他登录设备会显示在这里", "Signed-in devices appear here."),
            );
        }
        ui.add_space(18.);
        section(ui, l("账号安全", "Account security"));
        let bound_email = txt(&self.data["email"]).to_owned();
        let email_row = Row {
            icon: Art::Globe,
            name: l("绑定邮箱", "Recovery email"),
            info: if bound_email.is_empty() {
                l(
                    "未绑定 · 绑定后可找回密码",
                    "Not set · Bind for password recovery",
                )
            } else {
                &bound_email
            },
            label: if self.email_editing {
                l("收起", "Close")
            } else if bound_email.is_empty() {
                l("绑定", "Bind")
            } else {
                l("更换", "Change")
            },
            color: if bound_email.is_empty() {
                palette(ui).gold
            } else {
                palette(ui).mint
            },
            disclosure: self
                .online
                .then_some(if self.email_editing { Vec2::Y } else { Vec2::X }),
        };
        if email_row.show(ui, "account-email") {
            self.open_email_editor(!self.email_editing);
        }
        if !self.email_editing && !self.email_info.is_empty() {
            ui.add_space(8.);
            info_notice(ui, Self::status_banner(en, &self.email_info));
        }
        if self.email_editing {
            ui.add_space(6.);
            let cooldown = Self::cooldown_left(ui.ctx(), self.email_cooldown);
            panel_group(ui, |ui| {
                section(
                    ui,
                    if bound_email.is_empty() {
                        l("绑定恢复邮箱", "Bind recovery email")
                    } else {
                        l("更换恢复邮箱", "Change recovery email")
                    },
                );
                body(
                    ui,
                    l(
                        "输入新邮箱与当前密码，获取 6 位验证码后完成绑定。",
                        "Enter your new email and current password, then verify the 6-digit code.",
                    ),
                    13.5,
                    palette(ui).sub,
                );
                ui.add_space(10.);
                ui.add_enabled_ui(self.online && !self.email_busy, |ui| {
                    self.field(
                        ui,
                        7,
                        l("新邮箱 · name@example.com", "New email · name@example.com"),
                    );
                    ui.add_space(8.);
                    self.field(
                        ui,
                        1,
                        l("当前密码 · 验证身份", "Current password · Verify identity"),
                    );
                });
                ui.add_space(10.);
                let send_label = if self.email_busy && !self.email_sent {
                    l("正在发送", "Sending").to_owned()
                } else if cooldown > 0 {
                    if en {
                        format!("Resend in {cooldown}s")
                    } else {
                        format!("{cooldown} 秒后重发")
                    }
                } else {
                    l("发送验证码", "Send code").to_owned()
                };
                let r = space(ui, 48.);
                if action(
                    ui,
                    r,
                    "send-bind-code",
                    &send_label,
                    if self.email_sent {
                        Tone::Subtle
                    } else {
                        Tone::Solid
                    },
                    self.online && !self.email_busy && cooldown == 0,
                ) {
                    self.request_email_code(ui.ctx(), en);
                }
                if !self.email_info.is_empty() {
                    ui.add_space(8.);
                    info_notice(ui, Self::status_banner(en, &self.email_info));
                }
                if self.email_sent {
                    ui.add_space(8.);
                    ui.add_enabled_ui(self.online && !self.email_busy, |ui| {
                        self.field(
                            ui,
                            9,
                            l("邮箱验证码 · 6 位数字", "Verification code · 6 digits"),
                        );
                    });
                    ui.add_space(10.);
                    let [cancel, save] = pair(space(ui, 48.));
                    if action(
                        ui,
                        cancel,
                        "cancel-bind-email",
                        l("取消", "Cancel"),
                        Tone::Subtle,
                        !self.email_busy,
                    ) {
                        self.open_email_editor(false);
                    }
                    if action(
                        ui,
                        save,
                        "save-bind-email",
                        if self.email_busy {
                            l("正在保存", "Saving")
                        } else {
                            l("确认绑定", "Save email")
                        },
                        Tone::Solid,
                        self.online && !self.email_busy,
                    ) {
                        self.confirm_email_bind(ui.ctx(), en);
                    }
                }
            });
        }
        ui.add_space(18.);
        body(
            ui,
            l(
                "退出或移除设备会撤销对应设备的共享权限。",
                "Signing out or revoking a device ends sharing on that device.",
            ),
            13.5,
            palette(ui).sub,
        );
        ui.add_space(16.);
        let r = space(ui, 50.);
        if action(
            ui,
            r,
            "logout",
            l("退出本机", "Sign out of this phone"),
            Tone::Danger,
            true,
        ) {
            self.confirm = Some((l("退出登录", "Sign out").into(), json!({"op":"logout"})));
        }
    }
}
