//! Native device center shared by the Windows and Android builds.
mod access;
#[path = "../../password.rs"]
mod password;
pub mod pixel;
pub mod snippet;
mod transcript;
mod transport;
use egui::*;
use pixel::{Art, paint, panel};
use serde_json::{Value as V, json};
use std::sync::Arc;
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
#[cfg(any(target_os = "android", test))]
pub mod updates;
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
    data: Arc<V>,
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
    publishing: Option<V>,
    publish_retry: Option<Instant>,
    confirm: Option<(String, V)>,
    note: String,
    destination: Option<DraftKey>,
    drafts: std::collections::VecDeque<(DraftKey, String)>,
    send_pending: Option<(DraftKey, String)>,
    friend_pending: Option<String>,
    pub mobile: bool,
    #[cfg(any(target_os = "android", test))]
    pub updater: updates::Updater,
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
            data: Arc::default(),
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
            publishing: None,
            publish_retry: None,
            confirm: None,
            note: String::new(),
            destination: None,
            drafts: Default::default(),
            send_pending: None,
            friend_pending: None,
            mobile,
            #[cfg(any(target_os = "android", test))]
            updater: Default::default(),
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
    /// Android's native activity owns clipboard integration. Leave unrelated
    /// events (including OpenUrl / CopyImage) in the platform output.
    #[cfg(any(target_os = "android", test))]
    pub fn take_text_copies(&self, ctx: &Context) -> Vec<String> {
        let mut copies = Vec::new();
        if self.mobile {
            ctx.output_mut(|o| {
                o.commands.retain_mut(|command| {
                    if let OutputCommand::CopyText(text) = command {
                        copies.push(std::mem::take(text));
                        false
                    } else {
                        true
                    }
                });
            });
        }
        copies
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
        // next turn. Retire the transient receipt once it catches up.
        if self.queued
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
        self.data = Arc::default();
        self.save = true;
        self.busy = false;
        self.confirm = None;
        self.note.clear();
        self.published = V::Null;
        self.publishing = None;
        self.publish_retry = None;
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
    // Both renderers use the same ordering. Take a cheap snapshot while drawing
    // so an action can update Link without cloning every device on every frame.
    fn update_roster(&mut self, mut data: V) {
        if let Some(devices) = data.get_mut("devices").and_then(V::as_array_mut) {
            devices.sort_by_key(|d| {
                (
                    d["user"] != self.session["user"],
                    d["id"] == self.session["id"],
                    d["online"] != true,
                )
            });
        }
        if let Some(friends) = data.get_mut("friends").and_then(V::as_array_mut) {
            friends.sort_by_key(|f| {
                (
                    f["accepted"] == true || f["incoming"] != true,
                    f["online"] != true,
                    f["working"] != true,
                )
            });
        }
        self.data = Arc::new(data);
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
                Event::Published(result) => {
                    if let Some(snapshot) = self.publishing.take() {
                        match result {
                            Ok(()) => self.published = snapshot,
                            Err(after) => {
                                // The server may have applied a request whose reply
                                // was lost. Do not rely on the previous baseline.
                                self.published = V::Null;
                                self.publish_retry = Some(Instant::now() + after);
                            }
                        }
                    }
                }
                Event::SyncLost => {
                    self.online = false;
                    self.queued = false;
                    if self
                        .confirm
                        .as_ref()
                        .is_some_and(|(_, b)| b["op"] != "logout")
                    {
                        self.confirm = None;
                    }
                    if self.error.is_empty() {
                        self.error = transport::OFFLINE.into();
                    }
                }
                Event::Error(msg) => {
                    self.busy = false;
                    self.error = if !self.logged_in() && msg == transport::OFFLINE {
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
                    let resuming = !self.online;
                    self.online = true;
                    if self.error == transport::OFFLINE {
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
                        } else if resuming {
                            // Never re-enable commands using a pre-disconnect view.
                            self.change_view(V::Null);
                            self.send(ctx, json!({"op":"watch","device":self.target}));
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
                    self.update_roster(data);
                }
            }
        }
        if self.mobile {
            self.publish(ctx, || json!({"mobile":true,"title":"Android"}))
        }
        actions
    }
    pub fn publish(&mut self, ctx: &Context, build: impl FnOnce() -> V) {
        if !self.logged_in() || !self.online || self.publishing.is_some() {
            return;
        }
        let now = Instant::now();
        let due = self
            .publish_retry
            .unwrap_or(self.last + Duration::from_millis(500));
        if due > now {
            ctx.request_repaint_after(due - now);
            return;
        }
        self.publish_retry = None;
        self.last = now;
        let new = build();
        if self.published != new && self.send(ctx, json!({"op":"publish","view":new})) {
            self.publishing = Some(new);
        }
    }
    fn field(&mut self, ui: &mut Ui, i: usize, hint: &str) -> bool {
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
            return false;
        }
        {
            let edit = if i == 5 {
                TextEdit::multiline(&mut self.inputs[i]).desired_rows(3)
            } else {
                TextEdit::singleline(&mut self.inputs[i])
            };
            let response = skin::editor(ui, art, edit.hint_text(hint).password(secret), hint);
            if response.changed() && i == 5 {
                self.queued = false;
            }
            i != 5 && response.lost_focus() && ui.input(|v| v.key_pressed(Key::Enter))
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
        if !self.online || !self.view.is_object() {
            return;
        }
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
            if !self.error.is_empty() && (self.online || self.error != transport::OFFLINE) {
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
                let submit = ui
                    .add_enabled_ui(!self.busy, |ui| {
                        let mut enter = if self.register {
                            ui.label(RichText::new(l("注册账号", "Choose a username")).strong());
                            self.field(
                                ui,
                                0,
                                l(
                                    "账号 · 3–32 位字母、数字、_ 或 -",
                                    "Username · 3–32 letters, digits, _ or -",
                                ),
                            )
                        } else {
                            self.field(ui, 0, l("Link 登录账号", "Link username"))
                        };
                        enter |=
                            self.field(ui, 1, l("密码 · 至少 6 位", "Password · 6+ characters"));
                        if self.register {
                            enter |= self.field(
                                ui,
                                2,
                                l("管理员邀请码 · 4 位", "Invite code · 4 characters"),
                            );
                        }
                        enter |= self.field(ui, 3, l("设备名", "Device name"));
                        enter
                    })
                    .inner;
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
                        || submit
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
        let roster = self.data.clone();
        for link in array(&roster["links"]) {
            card(ui, |ui| {
                let active = link["allowed"] == true;
                ui.label(
                    RichText::new(format!("@{} · {}", txt(&link["user"]), txt(&link["label"])))
                        .strong(),
                );
                let share = access::scope(en, false, &link["level"]);
                let state = if active {
                    l("正在共享", "Sharing now")
                } else {
                    l("连接申请", "Connection request")
                };
                ui.colored_label(
                    if active {
                        tint(ui)
                    } else {
                        ui.visuals().warn_fg_color
                    },
                    format!("{state} · {share}"),
                );
                ui.horizontal_wrapped(|ui| {
                    if !active && button(ui, l("允许 30 分钟", "Allow 30 min"), true) {
                        self.confirm = Some((
                            format!("@{} · {} · {share} · {}", txt(&link["user"]), txt(&link["label"]), l("30 分钟","30 min")),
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
            && (!self.online
                || !self.view.is_object()
                || self.target != b["device"]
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
                v["id"] == b["device"]
                    && v["request"] == b["request"]
                    && v["allowed"] == false
                    && v["level"] == b["level"]
                    && self.online
            })
        {
            self.confirm = None;
            self.error = l("这次申请已失效", "This request has expired").into();
            ctx.request_repaint();
            return;
        }
        let friend = if matches!(op, "grant" | "remove") {
            let Some(friend) = array(&self.data["friends"])
                .iter()
                .find(|f| f["user"] == b["user"] && (op != "grant" || f["accepted"] == true))
            else {
                self.confirm = None;
                self.error = l(
                    "好友状态已变化，请重新选择。",
                    "Friend status changed. Choose the action again.",
                )
                .into();
                ctx.request_repaint();
                return;
            };
            Some(friend)
        } else {
            None
        };
        let (icon, heading) = match op {
            "remove" if friend.is_some_and(|f| f["accepted"] == true) => {
                (Art::Chat, l("移除这位好友？", "Remove this friend?"))
            }
            "remove" if friend.is_some_and(|f| f["incoming"] == true) => {
                (Art::Chat, l("拒绝好友申请？", "Decline this request?"))
            }
            "remove" => (Art::Chat, l("撤回好友申请？", "Cancel this request?")),
            "revoke" => (
                Art::Network,
                l("让这台设备退出登录？", "Sign out this device?"),
            ),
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
        let note = match op {
            "remove" if friend.is_some_and(|f| f["accepted"] == true) => Some(l(
                "双方的连接和共享权限都会撤销。",
                "This ends connections and revokes device sharing in both directions.",
            )),
            "revoke" => Some(l(
                "这台设备将无法继续同步，已有共享权限会被撤销。",
                "This ends sync and revokes sharing permissions on that device.",
            )),
            "grant" | "permit" => Some(access::explain(en, self.mobile, &b["level"])),
            _ => None,
        };
        #[cfg(any(target_os = "android", test))]
        if self.mobile {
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
                            if op == "send" && matches!(txt(&action["kind"]), "allow" | "deny") {
                                transcript::approval(ui, en, false, explanation);
                            } else {
                                ui.label(explanation);
                            }
                            if let Some(text) = note {
                                ui.weak(text);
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
        let enter = self.field(ui, 4, l("好友的 Link 账号", "Friend’s Link username"));
        let sending = self.friend_pending.is_some();
        let title = if sending {
            l("发送中…", "Sending…")
        } else {
            l("发送好友申请", "Send friend request")
        };
        if ui
            .add_enabled_ui(
                self.online && !sending && !self.inputs[4].trim().is_empty(),
                |ui| button(ui, title, true),
            )
            .inner
            || (enter && self.online)
        {
            self.request_friend(&ctx, en)
        }
        ui.weak(l(
            "成为好友后可查看彼此的在线状态。设备默认不共享。",
            "Friends can see each other's presence. Devices stay private until you share them.",
        ));
        let roster = self.data.clone();
        let friends = array(&roster["friends"]);
        let (online, working) = self.presence().unwrap_or_default();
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
            ui.push_id(("friend", user), |ui| {
                card(ui, |ui| {
                    let state = if f["accepted"] == true {
                        access::scope(en, false, &f["level"])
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
                        ui.separator();
                        ui.strong(l("对方能在本机做什么", "Access to this computer"));
                        ui.add_enabled_ui(self.online, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                for (level, name) in access::choices(en, false).iter().enumerate() {
                                    if button(ui, name, f["level"] == level) && f["level"] != level
                                    {
                                        let b = json!({"op":"grant","user":user,"level":level});
                                        if level == 0 {
                                            self.send(&ctx, b);
                                        } else {
                                            self.confirm = Some((format!("@{user} · {name}"), b));
                                        }
                                    }
                                }
                            })
                        });
                        ui.label(access::explain(en, false, &f["level"]));
                        ui.weak(access::grant_note(en));
                    } else if f["incoming"] == true {
                        if ui
                            .add_enabled_ui(self.online, |ui| {
                                button(ui, l("接受申请", "Accept"), true)
                            })
                            .inner
                        {
                            self.send(&ctx, json!({"op":"accept","user":user}));
                        }
                    } else {
                        ui.weak(l("等待对方接受", "Pending acceptance"));
                    }
                    if ui
                        .add_enabled_ui(self.online, |ui| {
                            button(
                                ui,
                                if f["accepted"] == true {
                                    l("移除好友", "Remove friend")
                                } else if f["incoming"] == true {
                                    l("拒绝申请", "Decline request")
                                } else {
                                    l("撤回申请", "Cancel request")
                                },
                                false,
                            )
                        })
                        .inner
                    {
                        self.confirm =
                            Some((format!("@{user}"), json!({"op":"remove","user":user})));
                    }
                })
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
                &format!(
                    "{} · {}",
                    l("本机", "This computer"),
                    txt(&self.session["label"])
                ),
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
                    let art = access::device_art(d);
                    let id = txt(&d["id"]);
                    let suffix = id.get(id.len().saturating_sub(6)..).unwrap_or_default();
                    skin::identity(ui, art, txt(&d["label"]), &format!("{state}  ·  #{suffix}"));
                    if ui
                        .add_enabled_ui(self.online, |ui| {
                            button(ui, l("退出此设备", "Sign out device"), false)
                        })
                        .inner
                    {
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
        let roster = self.data.clone();
        let peers = array(&roster["devices"]);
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
            let mut group = None;
            for d in peers {
                let id = txt(&d["id"]);
                let own = d["user"] == self.session["user"];
                let me = d["id"] == self.session["id"];
                let online = self.online && d["online"] == true;
                if group != Some(own) {
                    let heading = if own {
                        l("我的设备", "My devices")
                    } else {
                        l("好友共享", "Shared by friends")
                    };
                    ui.label(RichText::new(heading).strong().color(mint));
                    if !own {
                        ui.weak(l(
                            "每次连接都需对方同意，最长 30 分钟。",
                            "Each connection needs approval and lasts up to 30 minutes.",
                        ));
                    }
                    group = Some(own);
                }
                ui.push_id(("device", id), |ui| {
                    card(ui, |ui| {
                        let scope = if me {
                            l("当前电脑", "This computer")
                        } else {
                            access::peer_scope(en, d)
                        };
                        let art = if me {
                            Art::Monitor
                        } else {
                            access::device_art(d)
                        };
                        let description = if own && !online && !me {
                            format!("@{}", txt(&d["user"]))
                        } else {
                            format!("@{}  ·  {scope}", txt(&d["user"]))
                        };
                        skin::identity(ui, art, txt(&d["label"]), &description);
                        skin::activity(ui, en, online, d["busy"] == true, false);
                        if !me && online {
                            if d["connected"] == true {
                                let action = match (d["mobile"] == true, d["level"] == 2) {
                                    (true, true) => l("给手机留言", "Send a note"),
                                    (true, false) => l("查看手机状态", "View phone status"),
                                    (false, true) => l("打开远程对话", "Open remote chat"),
                                    (false, false) => l("查看对话", "View chat"),
                                };
                                if button(ui, action, true) {
                                    self.watch(&ctx, id)
                                }
                            } else if d["waiting"] == true {
                                ui.weak(l("已发送，等待对方同意", "Waiting for their approval"));
                                if button(ui, l("撤回申请", "Cancel request"), false) {
                                    self.send(&ctx, json!({"op":"leave","device":id}));
                                }
                            } else if button(ui, l("申请连接", "Request access"), false) {
                                self.send(&ctx, json!({"op":"connect","device":id}));
                            }
                        }
                    })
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
        let shared = d["user"] != self.session["user"];
        let leave = ui
            .horizontal_wrapped(|ui| {
                let back = if shared {
                    l("断开并返回", "Disconnect")
                } else {
                    l("返回设备", "Back to devices")
                };
                if button(ui, back, false) {
                    self.leave(&ctx);
                    return true;
                }
                ui.strong(txt(&d["label"]));
                false
            })
            .inner;
        if leave {
            return;
        }
        if !self.view.is_object() {
            if self.online {
                ui.weak(l("正在同步会话…", "Loading conversation…"));
            }
            return;
        }
        let control = self.online && d["level"] == 2;
        let phone = self.view["mobile"] == true;
        ui.weak(format!(
            "@{}  ·  {}",
            txt(&d["user"]),
            if self.online {
                access::scope(en, phone, &d["level"])
            } else {
                l("上次同步 · 只读", "Last snapshot · Read only")
            }
        ));
        if phone {
            card(ui, |ui| {
                skin::identity(
                    ui,
                    Art::Phone,
                    if self.online {
                        l("已连接到手机", "Phone connected")
                    } else {
                        l("手机", "Phone")
                    },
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
            if self.online {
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
            }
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
                    if rows.is_empty() && !(control && self.view["approval"].is_string()) {
                        ui.weak(if busy {
                            l("正在等待回复…", "Waiting for a reply…")
                        } else {
                            l("此会话暂无消息", "No messages yet")
                        });
                    }
                    for (index, row) in rows.iter().enumerate() {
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
                            if user {
                                if row["truncated"] == true {
                                    transcript::partial(ui, en);
                                }
                                ui.add(Label::new(txt(&row["text"])).wrap().selectable(true));
                            } else {
                                ui.push_id(("link-message", index, txt(&row["text"])), |ui| {
                                    transcript::reply(ui, row, en, false)
                                });
                            }
                        });
                    }
                });
            if control && self.view["approval"].is_string() {
                // Keep the approval buttons close to long requests. The
                // confirmation dialog provides its own scrollable viewport.
                ui.push_id(("pending", txt(&self.view["approval"])), |ui| {
                    snippet::limited(
                        ui,
                        txt(&self.view["request"]),
                        snippet::Kind::Command,
                        en,
                        false,
                        (ui.ctx().content_rect().height() * 0.23).clamp(78., 210.),
                    );
                });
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
        l.online = true;
        l.target = "pc".into();
        l.change_view(json!({"thread":"one"}));
        (l, Context::default(), emit, rx)
    }

    #[test]
    fn roster_orders_shared_groups_and_stays_immutable_while_drawing() {
        let (mut link, _, _, _) = fixture();
        link.update_roster(json!({"devices":[
            {"user":"b","id":"shared","online":true},
            {"user":"a","id":"phone","online":true},
            {"user":"a","id":"away","online":false},
            {"user":"a","id":"desk","online":true}],
            "friends":[
                {"user":"bob","accepted":true,"online":true},
                {"user":"jen","accepted":true,"online":true,"working":true},
                {"user":"tom","accepted":false,"incoming":true}]}));
        let old = link.data.clone();
        let names = |key: &str, field: &str| {
            array(&old[key])
                .iter()
                .map(|v| txt(&v[field]))
                .collect::<Vec<_>>()
        };
        assert_eq!(names("devices", "id"), ["desk", "away", "phone", "shared"]);
        assert_eq!(names("friends", "user"), ["tom", "jen", "bob"]);
        link.update_roster(json!({"devices":[]}));
        assert_eq!(old["devices"][0]["id"], "desk");
        assert!(array(&link.data["devices"]).is_empty());
    }

    #[test]
    fn login_errors_give_an_actionable_fix_in_both_languages() {
        for error in [
            "Registration paused",
            "Check username and password",
            "Invalid or expired invitation",
            "Username unavailable",
            "Network unavailable",
            "TLS unavailable",
        ] {
            assert_ne!(skin::notice_text(false, error), error);
            assert_ne!(skin::notice_text(true, error), error);
        }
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
                            l.update_roster(json!({"devices":[{"user":l.inputs[0],"label":long,"id":"desktop","online":true,"connected":true,"busy":true,"level":2}],"friends":[{"user":l.inputs[0],"accepted":true,"online":true,"working":true}]}));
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
        link.update_roster(json!({"friends":[{"accepted":true,"online":true,"working":true},{"accepted":true,"online":true},{"accepted":true,"online":false,"working":true},{"accepted":false,"online":true,"working":true}]}));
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
        emit.send(Event::SyncLost).unwrap();
        l.tick(&ctx);
        assert!(l.view.is_object() && l.send_pending.is_none());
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
    fn publish_retries_the_newest_snapshot_and_waits_for_confirmation() {
        let (mut l, ctx, emit, mut rx) = fixture();
        l.mobile = false;
        l.last -= Duration::from_secs(1);
        l.publish(&ctx, || json!({"busy":true}));
        assert_eq!(rx.try_recv().unwrap()["view"], json!({"busy":true}));
        assert!(l.published.is_null());
        l.publish(&ctx, || panic!("second publish in flight"));
        emit.send(Event::Published(Err(Duration::from_secs(30))))
            .unwrap();
        l.tick(&ctx);
        l.publish(&ctx, || panic!("retry sent too early"));
        l.publish_retry = Some(Instant::now());
        let latest = json!({"busy":false});
        l.publish(&ctx, || latest.clone());
        assert_eq!(rx.try_recv().unwrap()["view"], latest);
        emit.send(Event::Published(Ok(()))).unwrap();
        l.tick(&ctx);
        assert_eq!(l.published, latest);
        l.last -= Duration::from_secs(1);
        l.publish(&ctx, || latest.clone());
        assert!(rx.try_recv().is_err());
        emit.send(Event::State(json!({"needsPublish":true})))
            .unwrap();
        l.tick(&ctx);
        l.last -= Duration::from_secs(1);
        l.publish(&ctx, || latest.clone());
        assert_eq!(rx.try_recv().unwrap()["view"], latest);
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn offline_snapshot_is_read_only_and_revocation_clears_it() {
        let (mut l, ctx, emit, mut rx) = fixture();
        l.action(&ctx, "new", "");
        assert!(l.confirm.is_some());
        emit.send(Event::SyncLost).unwrap();
        l.tick(&ctx);
        assert!(l.confirm.is_none());
        assert_eq!(l.view["thread"], "one");
        for kind in ["new", "open", "message", "stop", "allow", "deny"] {
            l.action(&ctx, kind, "");
        }
        assert!(rx.try_recv().is_err() && l.confirm.is_none());
        emit.send(Event::State(
            json!({"device":"pc","devices":[{"id":"pc","online":true,"connected":false}]}),
        ))
        .unwrap();
        l.tick(&ctx);
        assert!(l.online && l.target.is_empty() && l.view.is_null());
        assert_eq!(rx.try_recv().unwrap(), json!({"op":"watch","device":""}));
    }

    #[test]
    fn back_respects_confirmations_tabs_peer_and_registration() {
        let (mut l, ctx, _emit, mut rx) = fixture();
        l.tab = 1;
        l.update_roster(json!({"devices":[{"id":"pc","user":"friend"}]}));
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
