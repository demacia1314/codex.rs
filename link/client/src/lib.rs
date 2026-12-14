//! Native device center shared by the Windows and Android builds.
#[path = "../../password.rs"]
mod password;
pub mod pixel;
mod transport;
use egui::*;
use pixel::{Art, paint, panel};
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
fn valid_username(user: &str) -> bool {
    (3..=32).contains(&user.len())
        && user
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}
fn tint(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(85, 236, 183)
    } else {
        Color32::from_rgb(0, 109, 79)
    }
}
#[cfg(any(target_os = "android", test))]
mod mobile;
mod skin;
use skin::{button, card};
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
    pub fn field_id(&self) -> usize {
        self.id
    }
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
    online_only: bool,
    pub pinned: bool,
    copy_requested: bool,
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
    friend_pending: Option<String>,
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
            online_only: false,
            pinned: false,
            copy_requested: false,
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
            friend_pending: None,
            mobile,
        }
    }
    pub fn logged_in(&self) -> bool {
        self.session["token"].is_string()
    }
    /// One row per accepted friendship, regardless of how many devices are online.
    pub fn presence(&self) -> Option<(usize, usize)> {
        if !self.online {
            return None;
        }
        let mut online = 0;
        let mut working = 0;
        for f in array(&self.data["friends"]) {
            if f["accepted"] == true && f["online"] == true {
                online += 1;
                working += usize::from(f["working"] == true);
            }
        }
        Some((online, working))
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
    pub fn take_account_copy(&mut self) -> Option<&str> {
        std::mem::take(&mut self.copy_requested).then(|| txt(&self.session["user"]))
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
        // The relay acknowledges enqueueing before the host publishes its
        // next turn. Retire the phone's transient receipt once it catches up.
        if self.mobile
            && self.queued
            && (view["turn"] != self.view["turn"]
                || view["rows"] != self.view["rows"]
                || view["busy"] == true)
        {
            self.queued = false;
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

    fn switch_auth(&mut self) {
        self.register = !self.register;
        self.inputs[1].clear();
        self.inputs[2].clear();
        self.error.clear();
    }
    pub fn back(&mut self, ctx: &Context) -> bool {
        if self.confirm.take().is_some() {
            return true;
        }
        #[cfg(any(target_os = "android", test))]
        if self.mobile && mobile::dismiss_threads(ctx) {
            return true;
        }
        if !self.logged_in() {
            if !self.register {
                return false;
            }
            if !self.busy {
                self.switch_auth();
            }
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
        self.online_only = false;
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
        self.friend_pending = None;
        self.copy_requested = false;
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
                Event::FriendResult(ok) => {
                    if let Some(user) = self.friend_pending.take()
                        && ok
                    {
                        self.error.clear();
                        if self.inputs[4].trim() == user {
                            self.inputs[4].clear();
                        }
                    }
                }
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
        let art = match i {
            0 => Art::Avatar,
            1 => Art::Shield,
            2 => Art::Star,
            3 if !self.mobile => Art::Monitor,
            3 => Art::Phone,
            4 => Art::Agent(1),
            _ => Art::Write,
        };
        #[cfg(any(target_os = "android", test))]
        if self.mobile {
            let val = if self.inputs[i].is_empty() {
                hint
            } else if secret {
                "••••••••"
            } else {
                &self.inputs[i]
            };
            if mobile::field(ui, i, art, val, hint, self.inputs[i].is_empty()) {
                self.edit = Some(Editor {
                    name: hint.into(),
                    value: self.inputs[i].clone(),
                    secret,
                    id: i,
                    destination: self.destination.clone(),
                });
            }
            return;
        }
        {
            let edit = if i == 5 {
                TextEdit::multiline(&mut self.inputs[i]).desired_rows(3)
            } else {
                TextEdit::singleline(&mut self.inputs[i])
            };
            skin::editor(ui, art, edit.hint_text(hint).password(secret), hint);
        }
    }
    fn request_friend(&mut self, ctx: &Context, en: bool) {
        let user = self.inputs[4].trim().to_owned();
        if self.friend_pending.is_some() {
            return;
        }
        if !valid_username(&user) {
            self.error = tr(
                en,
                "请填写 3–32 位好友账号",
                "Enter a username of 3–32 characters",
            )
            .into();
        } else if user.eq_ignore_ascii_case(txt(&self.session["user"])) {
            self.error = tr(en, "不能添加自己", "You can't add your own account").into();
        } else if array(&self.data["friends"])
            .iter()
            .any(|f| user.eq_ignore_ascii_case(txt(&f["user"])))
        {
            self.error = tr(
                en,
                "好友或申请已存在",
                "Already in your friends or requests",
            )
            .into();
        } else if self.send(ctx, json!({"op":"request","user":user})) {
            self.error.clear();
            self.friend_pending = Some(user);
        }
    }
    fn action(&mut self, ctx: &Context, kind: &str, value: &str) {
        if self.send_pending.is_some() && matches!(kind, "message" | "note") {
            return;
        }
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
        #[cfg(any(target_os = "android", test))]
        if self.mobile {
            self.show_mobile(ui, en);
            return;
        }
        ui.spacing_mut().item_spacing = vec2(7., 8.);
        ui.spacing_mut().button_padding = vec2(10., 6.);
        let signed = self.logged_in();
        skin::header(ui, signed, self.online, en, Some(&mut self.pinned));
        if signed {
            let tab = self.tab;
            skin::tabs(ui, en, &mut self.tab);
            if self.tab != tab {
                self.confirm = None;
                if self.online {
                    self.error.clear();
                }
            }
            if !self.error.is_empty() {
                skin::notice(ui, en, &self.error);
            }
        } else {
            ui.separator();
        }
        let page = Id::new(("link", signed, self.register, self.tab, &self.target));
        ScrollArea::vertical()
            .id_salt(page)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                self.content(ui, en, page);
                ui.add_space(12.);
            });
        if let Some((title, b)) = self.confirm.clone() {
            self.confirm_action(ui, en, title, b);
        }
    }
    fn authenticate(&mut self, ctx: &Context, en: bool) {
        let l = |a, b| tr(en, a, b);
        if self.busy {
            return;
        }
        let body = json!({
            "op": if self.register { "register" } else { "login" },
            "user": self.inputs[0].trim(),
            "password": self.inputs[1],
            "invite": self.inputs[2].trim(),
            "label": self.inputs[3].trim()
        });
        let user = self.inputs[0].trim();
        let invalid = if !valid_username(user) {
            Some(l(
                "用户名需为 3–32 位字母、数字、短横线或下划线",
                "Use 3–32 letters, digits, dashes or underscores",
            ))
        } else if !password::valid(&self.inputs[1]) {
            Some(l(
                "密码至少 6 个字符，最多 256 字节",
                "Use at least 6 characters and at most 256 bytes",
            ))
        } else if self.register && !matches!(self.inputs[2].trim().len(), 4 | 24) {
            Some(l(
                "请输入 4 位邀请码，旧版邀请码仍可使用",
                "Enter 4 characters or a legacy invitation",
            ))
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
            self.busy = self.send(ctx, body);
        }
    }
    fn send_message(&mut self, ctx: &Context, en: bool, phone: bool) {
        let l = |a, b| tr(en, a, b);
        let text = self.inputs[5].clone();
        if phone && text.chars().count() > 1200 {
            self.error = l(
                "手机留言最多 1200 个字符",
                "Use up to 1,200 characters for notes",
            )
            .into();
        } else if !phone && text.len() > 16000 {
            self.error = l("消息最多 16000 字节", "Use up to 16,000 bytes per message").into();
        } else {
            self.action(ctx, if phone { "note" } else { "message" }, &text)
        }
    }
    fn content(&mut self, ui: &mut Ui, en: bool, page: Id) {
        let elapsed = skin::enter(ui, page);
        let l = |a, b| tr(en, a, b);
        let ctx = ui.ctx().clone();
        if !self.logged_in() {
            if self.mobile || ui.available_width() < 540. {
                let tall = ui.ctx().content_rect().height() > 730.;
                if tall {
                    ui.add_space(14.);
                }
                if ui.ctx().content_rect().height() > 560. {
                    skin::scene(ui, elapsed, self.busy);
                    ui.add_space(6.);
                }
            }
            let title = if self.register {
                l("创建 Link 账号", "Create a Link account")
            } else {
                l("连接你的设备", "Connect your devices")
            };
            ui.label(RichText::new(title).size(24.).strong());
            ui.weak(l(
                if self.mobile {
                    "同账号设备自动同步。好友每次连接都需你同意。"
                } else {
                    "登录后，同账号设备将能查看和操作当前会话。"
                },
                if self.mobile {
                    "Your devices sync automatically. Each friend connection needs your approval."
                } else {
                    "Signing in shares this session and controls with your other devices."
                },
            ));
            card(ui, |ui| {
                if self.register {
                    ui.label(RichText::new(l("注册账号", "Choose a username")).strong());
                    self.field(
                        ui,
                        0,
                        l(
                            "账号 · 3–32 位字母、数字、_ 或 -",
                            "Username · 3–32 letters, digits, _ or -",
                        ),
                    );
                } else {
                    self.field(ui, 0, l("登录账号", "Username"));
                }
                self.field(ui, 1, l("密码 · 至少 6 位", "Password · 6+ characters"));
                if self.register {
                    self.field(
                        ui,
                        2,
                        l("管理员邀请码 · 4 位", "Invite code · 4 characters"),
                    );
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
                        self.authenticate(&ctx, en);
                    }
                    let switch = if self.register {
                        l("返回登录", "Back")
                    } else {
                        l("注册账号", "Register")
                    };
                    if !self.busy && button(ui, switch, false) {
                        self.switch_auth();
                    }
                });
                if !self.error.is_empty() {
                    skin::notice(ui, en, &self.error);
                }
            });
            ui.add_space(4.);
            ui.weak(l(
                "使用独立 Link 账号。请勿输入 OpenAI 密码或密钥。中继服务可读同步内容。",
                "Use a separate Link account. Never enter an OpenAI password or API key. The relay can read shared data.",
            ));
            return;
        }
        if !self.note.is_empty() {
            card(ui, |ui| {
                ui.label(&self.note);
                if button(ui, l("知道了", "Dismiss"), false) {
                    self.note.clear();
                }
            })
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

    fn confirm_action(&mut self, ui: &mut Ui, en: bool, title: String, b: V) {
        let l = |a, b| tr(en, a, b);
        let ctx = ui.ctx().clone();
        let action = &b["action"];
        let op = txt(&b["op"]);
        if op == "send"
            && (self.target != b["device"]
                || action["scope"] != self.view["scope"]
                || action["turn"] != self.view["turn"]
                || action["approval"] != self.view["approval"])
        {
            self.confirm = None;
            self.error = l(
                "会话已变化，请重新确认",
                "Session changed. Review the current action.",
            )
            .into();
            ctx.request_repaint();
            return;
        }
        if op == "permit"
            && !array(&self.data["links"]).iter().any(|v| {
                v["id"] == b["device"] && v["request"] == b["request"] && v["allowed"] == false
            })
        {
            self.confirm = None;
            self.error = l("这次申请已失效", "This request has expired").into();
            ctx.request_repaint();
            return;
        }
        let (icon, heading) = match op {
            "remove" => (
                Art::Chat,
                l("移除好友或申请？", "Remove friend or request?"),
            ),
            "revoke" => (Art::Monitor, l("移除这台设备？", "Revoke device?")),
            "grant" => (Art::Shield, l("修改好友权限？", "Change friend access?")),
            "permit" => (Art::Clock, l("允许本次连接？", "Allow this connection?")),
            "logout" => (Art::Avatar, l("退出此设备？", "Sign out on this device?")),
            "send" => match txt(&action["kind"]) {
                "allow" => (Art::Shield, l("允许执行一次？", "Allow this action once?")),
                "deny" => (Art::Shield, l("拒绝这次操作？", "Deny this action?")),
                "new" => (
                    Art::Write,
                    l("在电脑上新建对话？", "Start a new desktop chat?"),
                ),
                _ => (
                    Art::Terminal,
                    l("停止电脑上的当前任务？", "Stop the desktop task?"),
                ),
            },
            _ => (Art::Shield, l("确认操作", "Confirm")),
        };
        let explanation = match op {
            "send" if matches!(txt(&action["kind"]), "allow" | "deny") => {
                txt(&self.view["request"])
            }
            "send" => txt(&self.view["title"]),
            "logout" => l(
                "本机将断开连接并撤销共享。",
                "This disconnects your session and revokes this device’s shares.",
            ),
            _ => &title,
        };
        let width = ui.available_width().min(398.);
        let height = (ctx.content_rect().height() - 260.).clamp(64., 240.);
        let mut approved = false;
        let access_note = if self.mobile {
            if b["level"] == 2 {
                l(
                    "允许对方连接后向本机留言，不会授予手机系统控制权。",
                    "Once connected, they can send notes to this phone. They cannot control Android.",
                )
            } else {
                l(
                    "仅显示本机在线状态，不显示私人内容。",
                    "Only this phone’s status is visible. Personal content stays private.",
                )
            }
        } else if b["level"] == 2 {
            l(
                "可操作权限允许发送指令、批准工具调用并影响本机文件。",
                "Control allows prompts, tool approvals and changes to local files.",
            )
        } else {
            l(
                "只读权限可查看本机共享的会话内容。",
                "Read access shows the conversation shared by this device.",
            )
        };
        #[cfg(any(target_os = "android", test))]
        if self.mobile {
            let note = matches!(op, "grant" | "permit").then_some(access_note);
            match mobile::confirm(ui, en, icon, heading, explanation, note, &b) {
                Some(true) => {
                    self.confirm = None;
                    self.send(&ctx, b);
                }
                Some(false) => self.confirm = None,
                None => {}
            }
            return;
        }
        let modal = Modal::new(Id::new("link-confirm"))
            .backdrop_color(Color32::from_black_alpha(164))
            .frame(Frame::NONE)
            .show(&ctx, |ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing = vec2(8., 11.);
                card(ui, |ui| {
                    ui.horizontal(|ui| {
                        let (rect, _) = ui.allocate_exact_size(Vec2::splat(32.), Sense::hover());
                        paint(ui, icon, rect.center(), 30., 0.);
                        ui.add(Label::new(RichText::new(heading).size(18.).strong()).wrap());
                    });
                    ui.separator();
                    ScrollArea::vertical()
                        .id_salt(("confirmation", op, &title))
                        .max_height(height)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.label(explanation);
                            if matches!(op, "grant" | "permit") {
                                ui.weak(access_note);
                            }
                        });
                    ui.horizontal_wrapped(|ui| {
                        if button(ui, l("取消", "Cancel"), false) {
                            self.confirm = None;
                        }
                        if button(ui, l("确认", "Confirm"), true) {
                            self.confirm = None;
                            approved = true;
                        }
                    });
                });
            });
        if approved {
            self.send(&ctx, b);
        }
        if modal.should_close() {
            self.confirm = None;
        }
    }

    fn friends(&mut self, ui: &mut Ui, en: bool) {
        let l = |a, b| tr(en, a, b);
        let ctx = ui.ctx().clone();
        skin::heading(ui, l("添加好友", "Add a friend"));
        self.field(ui, 4, l("好友用户名", "Friend's username"));
        let sending = self.friend_pending.is_some();
        let title = if sending {
            l("发送中…", "Sending…")
        } else {
            l("＋ 发送好友申请", "+ Send request")
        };
        if ui
            .add_enabled_ui(!sending && !self.inputs[4].trim().is_empty(), |ui| {
                button(ui, title, true)
            })
            .inner
        {
            self.request_friend(&ctx, en)
        }
        ui.weak(l(
            "仅分享本设备。每次连接都需要本机同意。",
            "Sharing is per device. Every connection requires approval here.",
        ));
        let mut friends = array(&self.data["friends"]).to_owned();
        let (online, working) = self.presence().unwrap_or_default();
        friends.sort_by_key(|f| {
            if f["accepted"] != true && f["incoming"] == true {
                0
            } else if f["working"] == true {
                1
            } else if f["online"] == true {
                2
            } else {
                3
            }
        });
        skin::heading(
            ui,
            &format!(
                "{}  ·  {online} {}  /  {working} {}",
                l("好友", "Friends"),
                l("在线", "online"),
                l("工作中", "working")
            ),
        );
        if friends.is_empty() {
            card(ui, |ui| {
                skin::identity(
                    ui,
                    Art::Chat,
                    l("暂无好友", "No friends yet"),
                    l(
                        "接受申请后即可设置设备权限",
                        "Accept a request to share a device.",
                    ),
                )
            });
        }
        if !friends.is_empty() {
            ui.horizontal_wrapped(|ui| {
                for (mode, name) in [
                    (false, l("全部", "All")),
                    (true, l("只看在线", "Online only")),
                ] {
                    if button(ui, name, self.online_only == mode) {
                        self.online_only = mode;
                    }
                }
            });
            if self.online_only && online == 0 {
                ui.weak(l("暂时没有在线好友", "No friends online"));
            }
        }
        for f in friends {
            if self.online_only && f["accepted"] == true && (!self.online || f["online"] != true) {
                continue;
            }
            let user = txt(&f["user"]);
            card(ui, |ui| {
                let state = if f["accepted"] == true {
                    l("本机权限", "Access to this device")
                } else if f["incoming"] == true {
                    l("收到好友申请", "Incoming request")
                } else {
                    l("已发送申请", "Request sent")
                };
                skin::identity(ui, Art::agent(user), &format!("@{user}"), state);
                if f["accepted"] == true {
                    skin::activity(
                        ui,
                        en,
                        self.online && f["online"] == true,
                        f["working"] == true,
                        false,
                    );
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
        skin::heading(ui, l("我的账号", "My account"));
        card(ui, |ui| {
            skin::identity(
                ui,
                Art::Avatar,
                &format!("@{}", txt(&self.session["user"])),
                txt(&self.session["label"]),
            )
        });
        ui.horizontal_wrapped(|ui| {
            if button(ui, l("复制账号", "Copy username"), false) {
                if self.mobile {
                    self.copy_requested = true;
                } else {
                    ui.ctx().copy_text(txt(&self.session["user"]).into());
                    self.note = l("账号已复制", "Username copied").into();
                }
            }
            if button(ui, l("退出本机", "Sign out"), false) {
                self.confirm = Some((l("退出登录", "Sign out").into(), json!({"op":"logout"})));
            }
        });
        ui.weak(l(
            "退出或移除设备会清除该设备的授权。",
            "Signing out revokes this device and its shares.",
        ));
        let others = array(&self.data["devices"])
            .iter()
            .filter(|d| d["user"] == self.session["user"] && d["id"] != self.session["id"])
            .count();
        if others > 0 {
            skin::heading(ui, l("其他已登录设备", "Other signed-in devices"));
        }
        for d in array(&self.data["devices"]) {
            if d["user"] == self.session["user"] && d["id"] != self.session["id"] {
                card(ui, |ui| {
                    let online = self.online && d["online"] == true;
                    let state = if !online {
                        l("离线", "Offline")
                    } else if d["busy"] == true {
                        l("工作中", "Working")
                    } else {
                        l("在线", "Online")
                    };
                    let art = if d["mobile"] == true {
                        Art::Phone
                    } else {
                        Art::Monitor
                    };
                    let id = txt(&d["id"]);
                    let suffix = id.get(id.len().saturating_sub(6)..).unwrap_or_default();
                    skin::identity(ui, art, txt(&d["label"]), &format!("{state}  ·  #{suffix}"));
                    if button(ui, l("移除设备", "Revoke"), false) {
                        self.confirm = Some((
                            format!("{}  ·  #{suffix}", txt(&d["label"])),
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
            let online = peers
                .iter()
                .filter(|d| self.online && d["online"] == true)
                .count();
            skin::heading(
                ui,
                &format!(
                    "{}  ·  {online}/{}",
                    l("在线设备", "Devices online"),
                    peers.len()
                ),
            );
            if peers.is_empty() {
                ui.weak(if self.online {
                    l("正在同步设备…", "Syncing devices…")
                } else {
                    l("等待重新连接…", "Waiting for connection…")
                });
            }
            for d in peers {
                let id = txt(&d["id"]);
                let own = d["user"] == self.session["user"];
                let me = d["id"] == self.session["id"];
                let online = self.online && d["online"] == true;
                card(ui, |ui| {
                    let scope = if own {
                        l("我的设备", "Personal")
                    } else if d["level"] == 2 {
                        l("可操作", "Control")
                    } else {
                        l("只读", "View only")
                    };
                    let art = if self.mobile && me || d["mobile"] == true {
                        Art::Phone
                    } else {
                        Art::Monitor
                    };
                    skin::identity(
                        ui,
                        art,
                        txt(&d["label"]),
                        &format!("@{}  ·  {scope}", txt(&d["user"])),
                    );
                    skin::activity(ui, en, online, d["busy"] == true, me);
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
        if phone {
            card(ui, |ui| {
                skin::identity(
                    ui,
                    Art::Phone,
                    l("已连接到手机", "Phone connected"),
                    if control {
                        l("发送留言至这台设备", "Share a note with this phone.")
                    } else {
                        l("只读 · 仅显示在线状态", "View only · status only")
                    },
                )
            });
        } else {
            let title = match txt(&self.view["title"]) {
                "" => l("新对话", "New chat"),
                title => title,
            };
            skin::heading(ui, title);
            let busy = self.view["busy"] == true;
            ui.colored_label(
                if busy {
                    ui.visuals().warn_fg_color
                } else {
                    mint
                },
                format!(
                    "{}  ·  {}",
                    match txt(&self.view["model"]) {
                        "" => "Codex",
                        model => model,
                    },
                    if busy {
                        l("运行中", "Running")
                    } else {
                        l("就绪", "Ready")
                    }
                ),
            );
            if control {
                ui.horizontal_wrapped(|ui| {
                    if button(ui, l("＋ 新对话", "+ New chat"), false) {
                        self.action(&ctx, "new", "")
                    }
                    if self.view["busy"] == true && button(ui, l("停止任务", "Stop"), false) {
                        self.action(&ctx, "stop", "")
                    }
                });
                if let Some(id) = skin::thread_menu(ui, en, &self.target, &self.view) {
                    self.action(&ctx, "open", &id);
                }
            }
            let height = (ui.ctx().content_rect().height() * 0.4).clamp(156., 600.);
            ScrollArea::vertical()
                .id_salt(("remote", &self.target, txt(&self.view["thread"])))
                .max_height(height)
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    let rows = array(&self.view["rows"]);
                    if rows.is_empty() {
                        ui.weak(if busy {
                            l("正在等待回复…", "Waiting for a reply…")
                        } else {
                            l("此会话暂无消息", "No messages yet")
                        });
                    }
                    for row in rows {
                        let user = row["user"] == true;
                        card(ui, |ui| {
                            ui.horizontal(|ui| {
                                let (icon, _) =
                                    ui.allocate_exact_size(Vec2::splat(21.), Sense::hover());
                                paint(
                                    ui,
                                    if user { Art::Avatar } else { Art::Prompt },
                                    icon.center(),
                                    21.,
                                    0.,
                                );
                                ui.colored_label(
                                    if user {
                                        mint
                                    } else {
                                        ui.visuals().text_color()
                                    },
                                    if user { l("你", "You") } else { "Codex" },
                                );
                            });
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
                self.send_message(&ctx, en, phone);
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
    fn compact_layouts_keep_labels_and_buttons_inside_the_screen() {
        let ctx = Context::default();
        ctx.style_mut(|s| {
            s.text_styles
                .insert(TextStyle::Body, FontId::proportional(16.));
            s.spacing.interact_size.y = 42.;
            s.animation_time = 0.;
        });
        for mobile in [true, false] {
            let width = if mobile { 284. } else { 318. };
            for en in [true, false] {
                let mut l = Link::new(V::Null, mobile);
                let long = "W".repeat(72);
                l.inputs[0] = "W".repeat(32);
                l.inputs[3] = long.clone();
                for page in 0..6 {
                    match page {
                        0 => {}
                        1 => {
                            l.register = true;
                            l.error = "Invalid or expired invitation".into();
                        }
                        2 => {
                            l.account(json!({"user":l.inputs[0],"token":"test","id":"phone","label":long}));
                            l.data = json!({"devices":[{"user":l.inputs[0],"label":long,"id":"desktop","online":true,"connected":true,"busy":true,"level":2}],"friends":[{"user":l.inputs[0],"accepted":true,"online":true,"working":true}]});
                        }
                        3 => l.tab = 1,
                        4 => l.tab = 2,
                        _ => {
                            l.tab = 0;
                            l.target = "desktop".into();
                            l.change_view(json!({"thread":"one","model":long,"title":long,"rows":[{"text":long}],"threads":[{"title":long,"id":"one"}]}));
                        }
                    }
                    let output = ctx.run(
                        RawInput {
                            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 740.))),
                            ..Default::default()
                        },
                        |ctx| {
                            CentralPanel::default()
                                .frame(Frame::NONE)
                                .show(ctx, |ui| l.show(ui, en));
                        },
                    );
                    for item in output.shapes {
                        if let Shape::Text(text) = item.shape {
                            let r = text.visual_bounding_rect();
                            assert!(
                                r.right() < width + 2. || item.clip_rect.right() < width,
                                "page {page}, mobile={mobile}, en={en}, {:?} spills beyond {width} for {:?}",
                                r,
                                text.galley.text()
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn presence_excludes_requests_and_stale_profiles() {
        let mut link = Link::new(V::Null, true);
        link.data = json!({"friends":[{"accepted":true,"online":true,"working":true},{"accepted":true,"online":true},{"accepted":true,"online":false,"working":true},{"accepted":false,"online":true,"working":true}]});
        assert_eq!(link.presence(), None);
        link.online = true;
        assert_eq!(link.presence(), Some((2, 1)));
        link.online = false;
        assert_eq!(link.presence(), None);
    }
    #[test]
    fn user_password_counts_characters_and_preserves_the_byte_cap() {
        assert!(!password::valid("12345"));
        assert!(!password::valid("一二三四五"));
        assert!(password::valid("123456"));
        assert!(password::valid("一二三四五六"));
        assert!(password::valid("already-long-enough"));
        assert!(!password::valid("abcde\nf"));
        assert!(password::valid(&"é".repeat(128)));
        assert!(!password::valid(&"é".repeat(129)));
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
        l.action(&ctx, "message", "hello");
        assert_eq!(rx.try_recv().unwrap()["device"], "pc");
        assert!(rx.try_recv().is_err());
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
    fn friend_request_deduplicates_and_retry_preserves_the_current_input() {
        let (mut l, ctx, emit, mut rx) = fixture();
        l.inputs[4] = "friend".into();
        l.request_friend(&ctx, true);
        l.request_friend(&ctx, true);
        assert_eq!(rx.try_recv().unwrap()["user"], "friend");
        assert!(rx.try_recv().is_err());
        emit.send(Event::FriendResult(false)).unwrap();
        l.tick(&ctx);
        assert_eq!(l.inputs[4], "friend");
        l.request_friend(&ctx, true);
        assert_eq!(rx.try_recv().unwrap()["user"], "friend");
        l.inputs[4] = "someone_else".into();
        emit.send(Event::FriendResult(true)).unwrap();
        l.tick(&ctx);
        assert_eq!(l.inputs[4], "someone_else");
        assert!(l.friend_pending.is_none());
        l.inputs[4] = "##".into();
        l.request_friend(&ctx, true);
        assert!(!l.error.is_empty() && rx.try_recv().is_err());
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
        l.inputs[1] = "demo123".into();
        l.inputs[2] = "code".into();
        assert!(l.back(&ctx) && !l.register && l.inputs[2].is_empty() && l.inputs[1].is_empty());
        assert!(!l.back(&ctx));
    }
}
