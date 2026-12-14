//! Native device center shared by the Windows and Android builds.
mod transport;
use egui::*;
use serde_json::{Value as V, json};
use std::time::{Duration, Instant};
use transport::{Event, Transport};
fn txt(v: &V) -> &str {
    v.as_str().unwrap_or_default()
}
fn array(v: &V) -> &[V] {
    v.as_array().map(Vec::as_slice).unwrap_or(&[])
}
fn tr(english: bool, zh: &'static str, en: &'static str) -> &'static str {
    if english { en } else { zh }
}
fn tint(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(85, 236, 183)
    } else {
        Color32::from_rgb(0, 109, 79)
    }
}
fn button(ui: &mut Ui, text: &str, hot: bool) -> bool {
    let c = tint(ui);
    let b = Button::new(
        RichText::new(text)
            .color(if hot { c } else { ui.visuals().text_color() })
            .size(15.),
    )
    .min_size(vec2(0., 38.))
    .corner_radius(3);
    let b = if hot {
        b.fill(c.gamma_multiply(0.10))
            .stroke(Stroke::new(1_f32, c.gamma_multiply(0.52)))
    } else {
        b
    };
    ui.add(b)
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked()
}
fn card(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    Frame::new()
        .fill(ui.visuals().faint_bg_color)
        .stroke(Stroke::new(
            1_f32,
            ui.visuals().widgets.noninteractive.bg_stroke.color,
        ))
        .inner_margin(12)
        .corner_radius(4)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            content(ui);
        });
    ui.add_space(4.);
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct DraftKey {
    device: String,
    thread: String,
}

pub struct Editor {
    pub name: String,
    pub value: String,
    pub secret: bool,
    id: usize,
    destination: Option<DraftKey>,
}
impl Editor {
    pub fn multiline(&self) -> bool {
        self.id == 5
    }
}
pub struct Link {
    net: Option<Transport>,
    pub session: V,
    data: V,
    target: String,
    view: V,
    tab: usize,
    register: bool,
    inputs: [String; 6],
    busy: bool,
    online: bool,
    error: String,
    queued: bool,
    save: bool,
    pub edit: Option<Editor>,
    last: Instant,
    published: V,
    confirm: Option<(String, V)>,
    note: String,
    destination: Option<DraftKey>,
    drafts: std::collections::VecDeque<(DraftKey, String)>,
    send_pending: Option<(DraftKey, String)>,
    pub mobile: bool,
}
impl Link {
    pub fn new(session: V, mobile: bool) -> Self {
        let mut inputs: [String; 6] = Default::default();
        inputs[3] = if mobile {
            "Android".into()
        } else {
            std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Windows".into())
        };
        Self {
            net: None,
            session,
            data: V::Null,
            target: String::new(),
            view: V::Null,
            tab: 0,
            register: false,
            inputs,
            busy: false,
            online: false,
            error: String::new(),
            queued: false,
            save: false,
            edit: None,
            last: Instant::now(),
            published: V::Null,
            confirm: None,
            note: String::new(),
            destination: None,
            drafts: Default::default(),
            send_pending: None,
            mobile,
        }
    }
    pub fn logged_in(&self) -> bool {
        self.session["token"].is_string()
    }
    pub fn pending(&self) -> usize {
        array(&self.data["links"])
            .iter()
            .filter(|r| r["allowed"] != true)
            .count()
    }
    pub fn commit_edit(&mut self, text: Option<String>) {
        if let Some(edit) = self.edit.take()
            && let Some(text) = text
        {
            if edit.multiline() && edit.destination != self.destination {
                if let Some(key) = edit.destination {
                    self.cache_draft(key, text);
                }
                return;
            }
            if edit.multiline() {
                self.queued = false;
            }
            self.inputs[edit.id] = text;
            self.error.clear();
        }
    }
    pub fn needs_save(&mut self) -> bool {
        std::mem::take(&mut self.save)
    }
    pub fn error(&mut self, msg: &str) {
        self.error = msg.into()
    }
    fn send(&mut self, ctx: &Context, b: V) -> bool {
        let net = self
            .net
            .get_or_insert_with(|| transport::start(ctx.clone(), &self.session));
        if net.tx.try_send(b).is_err() {
            self.error = "Busy · retry".into();
            return false;
        }
        true
    }
    fn cache_draft(&mut self, key: DraftKey, text: String) {
        self.drafts.retain(|(k, _)| k != &key);
        if !text.is_empty() {
            self.drafts.push_front((key, text));
            self.drafts.truncate(16);
        }
    }

    fn change_view(&mut self, view: V) {
        let next = view.is_object().then(|| DraftKey {
            device: self.target.clone(),
            thread: match txt(&view["thread"]) {
                "" => txt(&view["scope"]),
                id => id,
            }
            .to_owned(),
        });
        if next != self.destination {
            if let Some(old) = self.destination.take() {
                let draft = std::mem::take(&mut self.inputs[5]);
                self.cache_draft(old, draft);
            }
            self.inputs[5] = self
                .drafts
                .iter()
                .position(|(k, _)| Some(k) == next.as_ref())
                .and_then(|i| self.drafts.remove(i))
                .map(|(_, text)| text)
                .unwrap_or_default();
            self.destination = next;
            self.queued = false;
            if self
                .confirm
                .as_ref()
                .is_some_and(|(_, b)| b["op"] == "send")
            {
                self.confirm = None;
            }
        }
        self.view = view;
    }

    fn watch(&mut self, ctx: &Context, id: &str) {
        if !self.send(ctx, json!({"op":"watch","device":id})) && !id.is_empty() {
            return;
        }
        self.change_view(V::Null);
        self.target = id.into();
    }

    pub fn refresh(&mut self, ctx: &Context) {
        if self.logged_in() {
            self.published = V::Null;
            self.send(ctx, json!({"op":"watch","device":self.target}));
        }
    }

    fn leave(&mut self, ctx: &Context) {
        let shared = array(&self.data["devices"])
            .iter()
            .any(|d| d["id"] == self.target && d["user"] != self.session["user"]);
        if shared {
            self.send(ctx, json!({"op":"leave","device":self.target}));
        }
        self.watch(ctx, "");
    }

    pub fn back(&mut self, ctx: &Context) -> bool {
        if self.confirm.take().is_some() {
            return true;
        }
        if !self.logged_in() {
            if !self.register {
                return false;
            }
            self.register = false;
            self.inputs[2].clear();
            self.error.clear();
        } else if self.tab != 0 {
            self.tab = 0;
        } else if !self.target.is_empty() {
            self.leave(ctx);
        } else {
            return false;
        }
        true
    }
    fn account(&mut self, v: V) {
        self.edit = None;
        self.drafts.clear();
        self.destination = None;
        self.register = false;
        self.session = v;
        self.online = self.logged_in();
        self.data = V::Null;
        self.save = true;
        self.busy = false;
        self.confirm = None;
        self.note.clear();
        self.published = V::Null;
        self.view = V::Null;
        self.target.clear();
        self.tab = 0;
        self.error.clear();
        self.queued = false;
        self.send_pending = None;
        for i in [1, 2, 4, 5] {
            self.inputs[i].clear();
        }
    }
    pub fn tick(&mut self, ctx: &Context) -> Vec<V> {
        if self.net.is_none() && self.logged_in() {
            self.net = Some(transport::start(ctx.clone(), &self.session))
        }
        let mut actions = Vec::new();
        while let Some(e) = self.net.as_ref().and_then(|t| t.events.try_recv().ok()) {
            match e {
                Event::Account(v) => self.account(v),
                Event::Expired => {
                    self.account(V::Null);
                    self.error = "Session expired".into();
                }
                Event::Error(msg) => {
                    self.busy = false;
                    if msg.starts_with("Connection") {
                        self.online = false;
                        self.published = V::Null;
                        self.change_view(V::Null);
                    }
                    self.error = if !self.logged_in() && msg.starts_with("Connection") {
                        "Could not reach Link. Check your connection and try again.".into()
                    } else {
                        msg
                    };
                }
                Event::Done => self.error.clear(),
                Event::MessageResult(ok) => {
                    // Other actions also use the "send" endpoint, but only the
                    // matching message can consume the submitted draft.
                    if let Some((key, text)) = self.send_pending.take()
                        && ok
                    {
                        self.error.clear();
                        if self.destination.as_ref() == Some(&key) {
                            if self.inputs[5] == text {
                                self.inputs[5].clear();
                            }
                            self.queued = true;
                        } else {
                            self.drafts.retain(|(k, s)| *k != key || *s != text);
                        }
                    }
                }
                Event::State(mut data) => {
                    self.online = true;
                    if self.error.starts_with("Connection") {
                        self.error.clear();
                    }
                    if data["needsPublish"] == true {
                        self.published = V::Null;
                    }
                    if !self.target.is_empty()
                        && data["device"] == self.target
                        && !array(&data["devices"]).iter().any(|d| {
                            d["id"] == self.target && d["online"] == true && d["connected"] == true
                        })
                    {
                        // Invalidate the remote content even on the Account or Friends tab.
                        self.watch(ctx, "");
                    } else if data["device"] == self.target {
                        if data["revision"].as_u64().is_none() {
                            self.change_view(V::Null);
                        } else if let Some(view) = data.get_mut("view") {
                            self.change_view(view.take());
                        }
                    }
                    for action in array(&data["actions"]) {
                        if action["action"]["kind"] == "note" {
                            self.note = format!(
                                "{} · {}",
                                txt(&action["from"]),
                                txt(&action["action"]["text"])
                                    .chars()
                                    .take(1200)
                                    .collect::<String>()
                            )
                        } else if !self.mobile {
                            actions.push(action.clone())
                        }
                    }
                    self.data = data;
                }
            }
        }
        if self.mobile {
            self.publish(ctx, || json!({"mobile":true,"title":"Android"}))
        }
        actions
    }
    pub fn publish(&mut self, ctx: &Context, build: impl FnOnce() -> V) {
        if !self.logged_in() || !self.online {
            return;
        }
        let interval = Duration::from_millis(500);
        if let Some(left) = interval.checked_sub(self.last.elapsed()) {
            ctx.request_repaint_after(left);
            return;
        }
        self.last = Instant::now();
        let new = build();
        if self.published != new && self.send(ctx, json!({"op":"publish","view":new})) {
            self.published = new;
        }
    }
    fn field(&mut self, ui: &mut Ui, i: usize, hint: &str) {
        let secret = i == 1 || i == 2;
        if self.mobile {
            let val = if self.inputs[i].is_empty() {
                hint
            } else if secret {
                "••••••••"
            } else {
                self.inputs[i].as_str()
            };
            let text = RichText::new(val)
                .size(15.)
                .color(if self.inputs[i].is_empty() {
                    ui.visuals().weak_text_color()
                } else {
                    ui.visuals().text_color()
                });
            if ui
                .add_sized(
                    [ui.available_width(), 46.],
                    Button::new(text)
                        .truncate()
                        .fill(ui.visuals().extreme_bg_color)
                        .stroke(ui.visuals().widgets.inactive.bg_stroke)
                        .corner_radius(4),
                )
                .clicked()
            {
                self.edit = Some(Editor {
                    name: hint.into(),
                    value: self.inputs[i].clone(),
                    secret,
                    id: i,
                    destination: self.destination.clone(),
                });
            }
        } else {
            let edit = if i == 5 {
                TextEdit::multiline(&mut self.inputs[i]).desired_rows(3)
            } else {
                TextEdit::singleline(&mut self.inputs[i])
            };
            ui.add(
                edit.hint_text(hint)
                    .password(secret)
                    .desired_width(f32::INFINITY)
                    .margin(Margin::symmetric(10, 9)),
            );
        }
    }
    fn action(&mut self, ctx: &Context, kind: &str, value: &str) {
        let act = json!({"kind":kind,"text":value,"thread":self.view["thread"],"turn":self.view["turn"],"approval":self.view["approval"],"scope":self.view["scope"]});
        let b = json!({"op":"send","device":self.target,"action":act});
        if matches!(kind, "allow" | "deny" | "stop" | "new") {
            self.confirm = Some((kind.to_owned(), b));
            return;
        }
        if self.send(ctx, b) && matches!(kind, "message" | "note") {
            self.queued = false;
            self.send_pending = self.destination.clone().map(|key| (key, value.into()));
        }
    }
    pub fn show(&mut self, ui: &mut Ui, en: bool) {
        let l = |a, b| tr(en, a, b);
        ui.spacing_mut().item_spacing = vec2(7., 8.);
        ui.spacing_mut().button_padding = vec2(10., 6.);
        let mint = tint(ui);
        let ctx = ui.ctx().clone();
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(32.), Sense::hover());
            for (y, bits) in [0x24u8, 0x18, 0x7e, 0xdb, 0xff, 0x7e, 0x24, 0x42]
                .iter()
                .enumerate()
            {
                for x in 0..8 {
                    if bits & (1 << (7 - x)) != 0 {
                        ui.painter().rect_filled(
                            Rect::from_min_size(
                                rect.min + vec2(x as f32 * 4., y as f32 * 4.),
                                vec2(4., 4.),
                            ),
                            0,
                            Color32::from_rgb(243, 124, 75),
                        );
                    }
                }
            }
            ui.label(RichText::new("codex.rs").size(22.).strong().monospace());
            ui.label(RichText::new("LINK").monospace().strong().color(mint));
            if self.logged_in() {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(9.), Sense::hover());
                    ui.painter().rect_filled(
                        r,
                        1,
                        if self.online {
                            mint
                        } else {
                            ui.visuals().warn_fg_color
                        },
                    );
                });
            }
        });
        ui.separator();
        if !self.error.is_empty() {
            ui.colored_label(ui.visuals().error_fg_color, &self.error);
        }
        if !self.logged_in() {
            if self.mobile {
                ui.add_space((ui.available_height() * 0.07).clamp(10., 56.));
                let (r, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 68.), Sense::hover());
                let dot = |x: f32, y: f32, w: f32, h: f32, c| {
                    ui.painter().rect_filled(
                        Rect::from_min_size(r.min + vec2(x, y), vec2(w, h)),
                        0,
                        c,
                    )
                };
                let blue = Color32::from_rgb(125, 181, 255);
                let shade = Color32::from_rgb(31, 48, 73);
                let orange = Color32::from_rgb(255, 137, 85);
                for i in 0..(r.width() / 12.) as usize {
                    for j in 0..6 {
                        dot(i as f32 * 12., j as f32 * 12., 2., 2., shade);
                    }
                }
                let left = r.width() * 0.5 - 92.;
                let right = left + 145.;
                dot(left, 10., 54., 36., blue);
                dot(left + 4., 14., 46., 28., shade);
                dot(left + 23., 46., 8., 6., blue);
                dot(left + 14., 52., 26., 4., blue);
                dot(left + 12., 24., 4., 4., mint);
                dot(left + 16., 28., 4., 4., mint);
                dot(left + 12., 32., 4., 4., mint);
                dot(left + 24., 32., 12., 4., mint);
                dot(right, 6., 30., 52., orange);
                dot(right + 4., 10., 22., 40., shade);
                dot(right + 12., 52., 6., 3., shade);
                for i in 0..8 {
                    dot(
                        left + 60. + 10. * i as f32,
                        28.,
                        6.,
                        5.,
                        mint.gamma_multiply(0.35 + i as f32 * 0.08),
                    );
                }
                dot(right + 7., 27., 4., 4., mint);
                dot(right + 11., 31., 4., 4., mint);
                dot(right + 15., 27., 4., 4., mint);
                dot(right + 19., 23., 4., 4., mint);
                ui.add_space(14.);
            } else {
                ui.add_space(14.);
            }
            ui.label(
                RichText::new(l("连接你的设备", "Your devices, together"))
                    .size(23.)
                    .strong(),
            );
            ui.weak(l(
                "同账号自动同步当前会话。登录后允许本账号其他设备操作此客户端。",
                "Signing in shares this session and controls with your other devices.",
            ));
            card(ui, |ui| {
                self.field(
                    ui,
                    0,
                    l(
                        "用户名 · 3–32 位英文或数字",
                        "Username · 3–32 letters or digits",
                    ),
                );
                self.field(ui, 1, l("密码 · 至少 10 位", "Password · 10+ characters"));
                if self.register {
                    self.field(ui, 2, l("管理员邀请码", "Invitation code"));
                }
                self.field(ui, 3, l("设备名", "Device name"));
                ui.horizontal_wrapped(|ui| {
                    let label = if self.busy {
                        l("连接中…", "Connecting…")
                    } else if self.register {
                        l("创建账号", "Register")
                    } else {
                        l("登录", "Sign in")
                    };
                    if ui
                        .add_enabled_ui(!self.busy, |ui| button(ui, label, true))
                        .inner
                    {
                        let body = json!({
                            "op": if self.register { "register" } else { "login" },
                            "user": self.inputs[0].trim(),
                            "password": self.inputs[1],
                            "invite": self.inputs[2].trim(),
                            "label": self.inputs[3].trim()
                        });
                        let user = self.inputs[0].trim();
                        let invalid = if !(3..=32).contains(&user.len())
                            || !user
                                .bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                        {
                            Some(l(
                                "用户名需为 3–32 位字母、数字、短横线或下划线",
                                "Use 3–32 letters, digits, dashes or underscores",
                            ))
                        } else if self.inputs[1].chars().count() < 10 || self.inputs[1].len() > 256
                        {
                            Some(l(
                                "密码至少 10 个字符，最多 256 字节",
                                "Use at least 10 characters and at most 256 bytes",
                            ))
                        } else if self.register && self.inputs[2].trim().is_empty() {
                            Some(l("请输入邀请码", "Enter an invitation code"))
                        } else if !(1..=72).contains(&self.inputs[3].trim().len()) {
                            Some(l(
                                "设备名不能为空，最多 72 字节",
                                "Enter a device name of up to 72 bytes",
                            ))
                        } else {
                            None
                        };
                        if let Some(msg) = invalid {
                            self.error = msg.into();
                        } else {
                            self.error.clear();
                            self.busy = self.send(&ctx, body);
                        }
                    }
                    let switch = if self.register {
                        l("返回登录", "Back")
                    } else {
                        l("使用邀请码", "Join with invite")
                    };
                    if !self.busy && button(ui, switch, false) {
                        self.register = !self.register;
                        self.inputs[2].clear();
                        self.error.clear();
                    }
                });
            });
            ui.add_space(4.);
            ui.weak(l(
                "使用独立 Link 账号。请勿输入 OpenAI 密码或密钥。中继服务可读同步内容。",
                "Use a separate Link account. Never enter an OpenAI password or API key. The relay can read shared data.",
            ));
            return;
        }
        ui.horizontal_wrapped(|ui| {
            for (i, title) in [
                l("设备", "Devices"),
                l("好友", "Friends"),
                l("我的", "Account"),
            ]
            .iter()
            .enumerate()
            {
                if button(ui, title, self.tab == i) && self.tab != i {
                    self.tab = i;
                    self.confirm = None;
                }
            }
        });
        if !self.note.is_empty() {
            card(ui, |ui| {
                ui.label(&self.note);
                if button(ui, l("知道了", "Dismiss"), false) {
                    self.note.clear();
                }
            })
        }
        if let Some((title, b)) = self.confirm.clone() {
            card(ui, |ui| {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    format!("{} · {}", l("确认操作", "Confirm"), title),
                );
                if b["op"] == "permit"
                    && !array(&self.data["links"]).iter().any(|v| {
                        v["id"] == b["device"]
                            && v["request"] == b["request"]
                            && v["allowed"] == false
                    })
                {
                    self.confirm = None;
                    ui.weak(l("这次申请已失效", "This request has expired"));
                    return;
                }
                if b["level"] == 2 {
                    ui.label(l(
                        "可操作权限允许发送指令、批准工具调用并影响本机文件。",
                        "Control allows prompts, tool approvals and changes to local files.",
                    ));
                }
                ui.horizontal_wrapped(|ui| {
                    if button(ui, l("取消", "Cancel"), false) {
                        self.confirm = None
                    }
                    if button(ui, l("确认", "Confirm"), true) {
                        self.confirm = None;
                        self.send(&ctx, b);
                    }
                });
            });
            return;
        }
        for link in array(&self.data["links"]).to_owned() {
            card(ui, |ui| {
                let active = link["allowed"] == true;
                ui.label(
                    RichText::new(format!("@{} · {}", txt(&link["user"]), txt(&link["label"])))
                        .strong(),
                );
                ui.label(if link["level"] == 2 {
                    l("请求操作本设备", "Device control")
                } else {
                    l("只读访问", "View only")
                });
                ui.horizontal_wrapped(|ui| {
                    if !active && button(ui, l("允许 30 分钟", "Allow 30 min"), true) {
                        self.confirm = Some((
                            format!("@{} · {} · {} · 30 min", txt(&link["user"]), txt(&link["label"]),
                                if link["level"]==2 {l("可操作","Control")} else {l("只读","View only")}),
                            json!({"op":"permit","device":link["id"],"request":link["request"],"level":link["level"]}),
                        ))
                    }
                    if button(
                        ui,
                        if active {
                            l("断开", "Disconnect")
                        } else {
                            l("拒绝", "Decline")
                        },
                        false,
                    ) {
                        self.send(&ctx, json!({"op":"disconnect","device":link["id"]}));
                    }
                });
            });
        }
        match self.tab {
            1 => self.friends(ui, en),
            2 => self.account_tab(ui, en),
            _ => self.devices(ui, en),
        }
    }

    fn friends(&mut self, ui: &mut Ui, en: bool) {
        let l = |a, b| tr(en, a, b);
        let ctx = ui.ctx().clone();
        self.field(ui, 4, l("好友用户名", "Friend's username"));
        if button(ui, l("＋ 发送好友申请", "+ Send request"), true) {
            self.send(&ctx, json!({"op":"request","user":self.inputs[4].trim()}));
            self.inputs[4].clear();
        }
        ui.weak(l(
            "仅分享本设备。每次连接都需要本机同意。",
            "Sharing is per device. Every connection requires approval here.",
        ));
        for f in array(&self.data["friends"]).to_owned() {
            let user = txt(&f["user"]);
            card(ui, |ui| {
                ui.strong(format!("@{user}"));
                if f["accepted"] == true {
                    ui.horizontal_wrapped(|ui| {
                        for (level, name) in [
                            l("私密", "Private"),
                            l("只读", "View"),
                            l("可操作", "Control"),
                        ]
                        .iter()
                        .enumerate()
                        {
                            if button(ui, name, f["level"] == level) && f["level"] != level {
                                let b = json!({"op":"grant","user":user,"level":level});
                                if level == 0 {
                                    self.send(&ctx, b);
                                } else {
                                    self.confirm = Some((format!("@{user} · {name}"), b));
                                }
                            }
                        }
                    });
                } else if f["incoming"] == true {
                    if button(ui, l("接受申请", "Accept"), true) {
                        self.send(&ctx, json!({"op":"accept","user":user}));
                    }
                } else {
                    ui.weak(l("等待对方接受", "Pending acceptance"));
                }
                if button(
                    ui,
                    if f["accepted"] == true {
                        l("移除好友", "Remove friend")
                    } else {
                        l("取消申请", "Dismiss request")
                    },
                    false,
                ) {
                    self.confirm = Some((format!("@{user}"), json!({"op":"remove","user":user})));
                }
            });
        }
    }
    fn account_tab(&mut self, ui: &mut Ui, en: bool) {
        let l = |a, b| tr(en, a, b);
        ui.heading(format!("@{}", txt(&self.session["user"])));
        ui.label(txt(&self.session["label"]));
        ui.weak(l(
            "退出或移除设备会清除该设备的授权。",
            "Signing out revokes this device and its shares.",
        ));
        if button(ui, l("退出本机", "Sign out"), false) {
            self.confirm = Some((l("退出登录", "Sign out").into(), json!({"op":"logout"})));
        }
        for d in array(&self.data["devices"]) {
            if d["user"] == self.session["user"] && d["id"] != self.session["id"] {
                card(ui, |ui| {
                    ui.strong(txt(&d["label"]));
                    ui.weak(txt(&d["id"]));
                    if button(ui, l("移除设备", "Revoke"), false) {
                        self.confirm = Some((
                            txt(&d["label"]).into(),
                            json!({"op":"revoke","device":d["id"]}),
                        ));
                    }
                });
            }
        }
    }
    fn devices(&mut self, ui: &mut Ui, en: bool) {
        let l = |a, b| tr(en, a, b);
        let ctx = ui.ctx().clone();
        let mint = tint(ui);
        let peers = array(&self.data["devices"]).to_owned();
        if self.target.is_empty() {
            ui.label(RichText::new(l("在线设备", "Connected devices")).heading());
            for d in peers {
                let id = txt(&d["id"]);
                let own = d["user"] == self.session["user"];
                let me = d["id"] == self.session["id"];
                let online = d["online"] == true;
                card(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(txt(&d["label"])).strong().size(17.));
                        ui.colored_label(
                            if !online {
                                ui.visuals().weak_text_color()
                            } else if d["busy"] == true {
                                ui.visuals().warn_fg_color
                            } else {
                                mint
                            },
                            if me {
                                l("本机", "This device")
                            } else if !online {
                                l("离线", "Offline")
                            } else if d["busy"] == true {
                                l("运行中", "Running")
                            } else {
                                l("在线", "Online")
                            },
                        );
                    });
                    ui.weak(format!(
                        "@{}  ·  {}",
                        txt(&d["user"]),
                        if own {
                            l("我的设备", "Personal")
                        } else if d["level"] == 2 {
                            l("可操作", "Control")
                        } else {
                            l("只读", "View only")
                        }
                    ));
                    if !me && online {
                        if d["connected"] == true {
                            if button(ui, l("打开 →", "Open →"), true) {
                                self.watch(&ctx, id)
                            }
                        } else if d["waiting"] == true {
                            ui.weak(l("等待本机同意", "Waiting for consent"));
                            if button(ui, l("取消", "Cancel"), false) {
                                self.send(&ctx, json!({"op":"leave","device":id}));
                            }
                        } else if button(ui, l("申请连接", "Request access"), false) {
                            self.send(&ctx, json!({"op":"connect","device":id}));
                        }
                    }
                });
            }
            return;
        }
        let Some(d) = peers
            .iter()
            .find(|v| v["id"] == self.target && v["connected"] == true && v["online"] == true)
        else {
            self.watch(&ctx, "");
            return;
        };
        ui.horizontal_wrapped(|ui| {
            if button(ui, l("‹ 返回", "‹ Back"), false) {
                self.leave(&ctx);
            }
            ui.strong(txt(&d["label"]));
        });
        if self.view.is_null() || !self.online {
            ui.weak(l("正在连接…", "Connecting…"));
            return;
        }
        let control = d["level"] == 2;
        let phone = self.view["mobile"] == true;
        if !phone {
            ui.label(RichText::new(txt(&self.view["title"])).size(19.).strong());
            ui.label(format!(
                "{}  ·  {}",
                txt(&self.view["model"]),
                if self.view["busy"] == true {
                    l("运行中", "Running")
                } else {
                    l("就绪", "Ready")
                }
            ));
            if control {
                ui.horizontal_wrapped(|ui| {
                    if button(ui, l("＋ 新对话", "+ New chat"), false) {
                        self.action(&ctx, "new", "")
                    }
                    if self.view["busy"] == true && button(ui, l("停止任务", "Stop"), false) {
                        self.action(&ctx, "stop", "")
                    }
                });
                ui.collapsing(l("切换主机会话", "Switch host conversation"), |ui| {
                    for t in array(&self.view["threads"]).to_owned() {
                        if ui
                            .add(
                                Button::new(txt(&t["title"]))
                                    .truncate()
                                    .min_size(vec2(0., 38.)),
                            )
                            .clicked()
                        {
                            self.action(&ctx, "open", txt(&t["id"]))
                        }
                    }
                });
            }
            let height = (ui.ctx().content_rect().height() * 0.4).clamp(156., 600.);
            ScrollArea::vertical()
                .id_salt(("remote", &self.target))
                .max_height(height)
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    for row in array(&self.view["rows"]) {
                        card(ui, |ui| {
                            ui.colored_label(
                                if row["user"] == true {
                                    mint
                                } else {
                                    ui.visuals().weak_text_color()
                                },
                                if row["user"] == true {
                                    l("用户", "You")
                                } else {
                                    "Codex"
                                },
                            );
                            ui.label(txt(&row["text"]));
                        });
                    }
                });
            if control && self.view["approval"].is_string() {
                ui.label(txt(&self.view["request"]));
                ui.horizontal_wrapped(|ui| {
                    if button(ui, l("拒绝", "Deny"), false) {
                        self.action(&ctx, "deny", "")
                    }
                    if button(ui, l("允许一次", "Allow once"), true) {
                        self.action(&ctx, "allow", "")
                    }
                });
            }
        }
        if control {
            self.field(
                ui,
                5,
                if phone {
                    l("给手机发送一条消息", "Send a note to this phone")
                } else {
                    l("给这台电脑的 Codex 发消息", "Message Codex on this device")
                },
            );
            if ui
                .add_enabled_ui(
                    !self.inputs[5].trim().is_empty()
                        && self.send_pending.is_none()
                        && (phone || self.view["busy"] != true),
                    |ui| button(ui, l("发送", "Send"), true),
                )
                .inner
            {
                let text = self.inputs[5].clone();
                if phone && text.chars().count() > 1200 {
                    self.error = l(
                        "手机留言最多 1200 个字符",
                        "Use up to 1,200 characters for notes",
                    )
                    .into();
                } else if !phone && text.len() > 16000 {
                    self.error =
                        l("消息最多 16000 字节", "Use up to 16,000 bytes per message").into();
                } else {
                    self.action(&ctx, if phone { "note" } else { "message" }, &text)
                }
            }
            if self.send_pending.is_some() {
                ui.weak(l("发送中…", "Sending…"));
            } else if self.queued {
                ui.weak(l("已入队，等待设备处理", "Queued for the device"));
            } else if !phone && self.view["busy"] == true {
                ui.weak(l(
                    "电脑任务进行中，完成后可发送",
                    "Send when the desktop task finishes",
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn fixture() -> (
        Link,
        Context,
        mpsc::SyncSender<Event>,
        tokio::sync::mpsc::Receiver<V>,
    ) {
        let mut l = Link::new(json!({"user":"a","token":"test","id":"phone"}), true);
        let (tx, rx) = tokio::sync::mpsc::channel(24);
        let (emit, events) = mpsc::sync_channel(12);
        l.net = Some(Transport { tx, events });
        l.target = "pc".into();
        l.change_view(json!({"thread":"one"}));
        (l, Context::default(), emit, rx)
    }

    #[test]
    fn late_editor_result_belongs_to_the_original_thread() {
        let (mut l, _, _, _rx) = fixture();
        l.edit = Some(Editor {
            id: 5,
            name: String::new(),
            value: String::new(),
            secret: false,
            destination: l.destination.clone(),
        });
        l.change_view(json!({"thread":"two"}));
        l.inputs[5] = "other".into();
        l.commit_edit(Some("original".into()));
        assert_eq!(l.inputs[5], "other");
        l.change_view(json!({"thread":"one"}));
        assert_eq!(l.inputs[5], "original");
        l.change_view(json!({"thread":"two"}));
        assert_eq!(l.inputs[5], "other");
    }

    #[test]
    fn only_the_matching_ack_can_clear_a_submitted_message() {
        let (mut l, ctx, emit, mut rx) = fixture();
        l.inputs[5] = "hello".into();
        l.action(&ctx, "message", "hello");
        assert_eq!(rx.try_recv().unwrap()["device"], "pc");
        emit.send(Event::Done).unwrap();
        l.tick(&ctx);
        assert!(l.send_pending.is_some());
        assert_eq!(l.inputs[5], "hello");
        l.watch(&ctx, "other-pc");
        l.change_view(json!({"thread":"one"}));
        l.inputs[5] = "hello".into();
        emit.send(Event::MessageResult(true)).unwrap();
        l.tick(&ctx);
        assert_eq!(l.inputs[5], "hello");
        assert!(!l.queued);
        l.watch(&ctx, "pc");
        l.change_view(json!({"thread":"one"}));
        assert!(l.inputs[5].is_empty());
        l.inputs[5] = "a".into();
        l.action(&ctx, "message", "a");
        l.inputs[5].push('b');
        emit.send(Event::MessageResult(true)).unwrap();
        l.tick(&ctx);
        assert_eq!(l.inputs[5], "ab");
    }

    #[test]
    fn failed_message_survives_disconnect_but_not_logout() {
        let (mut l, ctx, emit, _rx) = fixture();
        l.inputs[5] = "保持草稿".into();
        l.action(&ctx, "message", "保持草稿");
        emit.send(Event::MessageResult(false)).unwrap();
        emit.send(Event::Error("Connection lost".into())).unwrap();
        l.tick(&ctx);
        assert!(l.view.is_null() && l.send_pending.is_none());
        assert!(!l.online);
        l.published = json!({"mobile":true});
        l.last = Instant::now();
        let state = json!({"device":"pc","devices":[{"id":"pc","connected":true,"online":true}],
            "view":{"thread":"one"},"revision":9,"needsPublish":true});
        emit.send(Event::State(state.clone())).unwrap();
        l.tick(&ctx);
        assert!(l.online && l.published.is_null());
        assert_eq!(l.inputs[5], "保持草稿");
        l.tab = 2;
        l.action(&ctx, "stop", "");
        emit.send(Event::State(json!({"device":"pc","devices":[]})))
            .unwrap();
        l.tick(&ctx);
        assert!(l.view.is_null() && l.target.is_empty() && l.confirm.is_none());
        emit.send(Event::Expired).unwrap();
        l.tick(&ctx);
        assert!(!l.logged_in() && !l.online && l.drafts.is_empty());
        assert!(l.inputs[5].is_empty());
    }

    #[test]
    fn back_respects_confirmations_tabs_peer_and_registration() {
        let (mut l, ctx, _emit, mut rx) = fixture();
        l.tab = 1;
        l.data = json!({"devices":[{"id":"pc","user":"friend"}]});
        l.action(&ctx, "allow", "");
        assert!(l.back(&ctx) && l.confirm.is_none());
        assert_eq!(l.tab, 1);
        assert!(l.back(&ctx) && l.tab == 0);
        assert!(l.back(&ctx) && l.target.is_empty());
        assert_eq!(rx.try_recv().unwrap()["op"], "leave");
        assert_eq!(rx.try_recv().unwrap()["device"], "");
        assert!(!l.back(&ctx));
        l.account(V::Null);
        l.register = true;
        l.inputs[2] = "code".into();
        assert!(l.back(&ctx) && !l.register && l.inputs[2].is_empty());
        assert!(!l.back(&ctx));
    }
}
