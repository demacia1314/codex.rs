//! Native device center shared by the Windows and Android builds.
mod access;
pub mod completions;
mod desktop;
pub mod hyperlink;
pub mod latest;
pub mod network;
mod options;
pub mod video;
pub mod voice;
pub use options::effort_color;
#[path = "../../email.rs"]
mod email;
#[path = "../../password.rs"]
mod password;
pub mod pixel;
mod providers;
pub use providers::{ProviderJob, ProviderProblem};
pub mod questions;
pub mod release;
use questions::ReplyDraft;
mod remote_branch;
mod remote_send;
mod remote_sync;
pub mod snippet;
mod tokens;
pub mod topic;
pub use tokens::Tokens;
mod transcript;
pub use transcript::{attachment_label, plain_links, voice_note};
mod transfer;
mod transport;
use egui::*;
use pixel::{Art, paint, panel};
use remote_send::SendMode;
use serde_json::{Value as V, json};
use std::sync::Arc;
use std::time::{Duration, Instant};
use transport::{Event, Transport};
// Preserve sibling recency. A new reply to a deep fork lifts its whole family.
// Missing parents (filtered, archived or on a later page) stay visible as roots.
pub fn thread_order<'a>(links: impl Iterator<Item = (&'a str, &'a str)>) -> Vec<(usize, usize)> {
    let rows: Vec<_> = links.collect();
    let ids: std::collections::HashMap<_, _> = rows
        .iter()
        .enumerate()
        .filter(|(_, t)| !t.0.is_empty())
        .map(|(i, t)| (t.0, i))
        .collect();
    let mut children = vec![Vec::new(); rows.len()];
    let mut roots = vec![None; rows.len()];
    let mut seen = vec![false; rows.len()];
    let mut out = Vec::with_capacity(rows.len());
    let mut stack = Vec::new();
    for (i, t) in rows.iter().enumerate() {
        if let Some(&p) = ids.get(t.1)
            && p != i
        {
            children[p].push(i);
            roots[i] = Some(p);
        }
    }
    for i in 0..rows.len() {
        if seen[i] {
            continue;
        }
        let mut root = i;
        for _ in 0..rows.len() {
            let Some(p) = roots[root] else {
                break;
            };
            if seen[p] {
                break;
            }
            root = p;
        }
        stack.push((root, 0));
        while let Some((at, depth)) = stack.pop() {
            if std::mem::replace(&mut seen[at], true) {
                continue;
            }
            out.push((at, depth));
            stack.extend(children[at].iter().rev().map(|&child| (child, depth + 1)));
        }
    }
    out
}

fn txt(v: &V) -> &str {
    v.as_str().unwrap_or_default()
}
fn array(v: &V) -> &[V] {
    v.as_array().map(Vec::as_slice).unwrap_or(&[])
}
fn tr(english: bool, zh: &'static str, en: &'static str) -> &'static str {
    if english { en } else { zh }
}
pub(crate) fn display_title(raw: &str, en: bool, waiting: bool) -> &str {
    match raw {
        "" if waiting => tr(en, "会话", "Conversation"),
        "" | "新对话" | "New conversation" | "New chat" => tr(en, "新对话", "New conversation"),
        "临时对话" | "Temporary chat" => tr(en, "临时对话", "Temporary chat"),
        other => other,
    }
}
fn phase_label(phase: &str, en: bool) -> &'static str {
    match phase {
        "Sending" => tr(en, "发送中", "Sending"),
        "Thinking" | "Waiting" => tr(en, "思考中", "Thinking"),
        "Answer" => tr(en, "等你回复", "Your reply"),
        "Writing" => tr(en, "生成中", "Writing"),
        "Preparing" => tr(en, "准备中", "Preparing"),
        "Tool" => tr(en, "执行工具", "Tool"),
        "Approval" => tr(en, "等待审批", "Approval"),
        "Retry" => tr(en, "重试中", "Retrying"),
        "Stopping" => tr(en, "停止中", "Stopping"),
        _ => "",
    }
}
fn task_label(row: &V, en: bool) -> &'static str {
    let phase = phase_label(txt(&row["phase"]), en);
    if !phase.is_empty() {
        return phase;
    }
    match txt(&row["state"]) {
        "running" => tr(en, "运行中", "Running"),
        "review" => tr(en, "待确认", "Review"),
        "queued" => tr(en, "已排队", "Queued"),
        "finished" => tr(en, "已完成", "Done"),
        "failed" => tr(en, "失败", "Failed"),
        _ => "",
    }
}
fn valid_username(user: &str) -> bool {
    (3..=32).contains(&user.len())
        && user
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}
fn tint(ui: &Ui) -> Color32 {
    let dark = ui.visuals().dark_mode;
    let link = ui.visuals().hyperlink_color;
    let default = if dark {
        Visuals::dark().hyperlink_color
    } else {
        Visuals::light().hyperlink_color
    };
    if link != default {
        return link;
    }
    if dark {
        Color32::from_rgb(53, 237, 150)
    } else {
        Color32::from_rgb(0, 120, 90)
    }
}
#[cfg(any(target_os = "android", test))]
mod mobile;
#[cfg(any(target_os = "android", test))]
pub use mobile::{OnDevice, RetainedDrafts};
mod skin;
#[cfg(any(target_os = "android", test))]
pub mod updates;
use skin::{button, card};
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
enum AuthMode {
    #[default]
    SignIn,
    Register,
    Reset,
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
    pub fn field_id(&self) -> usize {
        self.id
    }
    pub fn multiline(&self) -> bool {
        self.id == 5
    }
}
pub struct Link {
    net: Option<Transport>,
    transfers: transfer::Transfers,
    #[cfg(any(target_os = "android", test))]
    capture: mobile::capture::Capture,
    #[cfg(any(target_os = "android", test))]
    mobile_echo: Option<mobile::LocalEcho>,
    #[cfg(any(target_os = "android", test))]
    confirmed_echoes: std::collections::VecDeque<mobile::LocalEcho>,
    #[cfg(any(target_os = "android", test))]
    last_mobile_send: Option<Instant>,
    #[cfg(any(target_os = "android", test))]
    messages: mobile::rows::Cache,
    pub session: V,
    providers: providers::Exchange,
    data: Arc<V>,
    target: String,
    pin: String,
    #[cfg(any(target_os = "android", test))]
    pub(crate) deleting: Option<(String, String, Instant)>,
    #[cfg(any(target_os = "android", test))]
    pub(crate) selection: Option<String>,
    view: V,
    sync_wait: Option<remote_sync::Wait>,
    text_receipt: Option<remote_send::Receipt>,
    answered: Option<(String, String)>,
    branch: Option<remote_branch::Pending>,
    tab: usize,
    workspace: Option<desktop::ProjectPicker>,
    auth_mode: AuthMode,
    reset_sent: bool,
    reset_cooldown: Option<Instant>,
    auth_info: String,
    email_editing: bool,
    email_sent: bool,
    email_cooldown: Option<Instant>,
    email_busy: bool,
    email_info: String,
    inputs: [String; 12],
    busy: bool,
    online: bool,
    online_only: bool,
    pub pinned: bool,
    copy_requested: bool,
    error: String,
    queued: bool,
    save: bool,
    pub edit: Option<Editor>,
    choice_filter: Option<(Context, Id)>,
    last: Instant,
    published: V,
    publishing: Option<V>,
    urgent_publish: bool,
    loading_since: Option<Instant>,
    publish_retry: Option<Instant>,
    confirm: Option<(String, V)>,
    note: String,
    destination: Option<DraftKey>,
    drafts: std::collections::VecDeque<(DraftKey, String)>,
    send_pending: Option<(DraftKey, String)>,
    friend_pending: Option<String>,
    config_results: std::collections::VecDeque<V>,
    pub mobile: bool,
    #[cfg(any(target_os = "android", test))]
    pub updater: updates::Updater,
}
impl Link {
    pub fn new(session: V, mobile: bool) -> Self {
        let mut inputs: [String; 12] = Default::default();
        inputs[3] = if mobile {
            "Android".into()
        } else {
            std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Windows".into())
        };
        Self {
            net: None,
            transfers: Default::default(),
            #[cfg(any(target_os = "android", test))]
            capture: Default::default(),
            #[cfg(any(target_os = "android", test))]
            mobile_echo: None,
            #[cfg(any(target_os = "android", test))]
            confirmed_echoes: Default::default(),
            #[cfg(any(target_os = "android", test))]
            last_mobile_send: None,
            #[cfg(any(target_os = "android", test))]
            messages: Default::default(),
            session,
            providers: Default::default(),
            data: Arc::default(),
            target: String::new(),
            pin: String::new(),
            #[cfg(any(target_os = "android", test))]
            deleting: None,
            #[cfg(any(target_os = "android", test))]
            selection: None,
            view: V::Null,
            sync_wait: None,
            text_receipt: None,
            answered: None,
            branch: None,
            tab: 0,
            workspace: None,
            auth_mode: AuthMode::SignIn,
            reset_sent: false,
            reset_cooldown: None,
            auth_info: String::new(),
            email_editing: false,
            email_sent: false,
            email_cooldown: None,
            email_busy: false,
            email_info: String::new(),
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
            choice_filter: None,
            last: Instant::now(),
            published: V::Null,
            publishing: None,
            urgent_publish: false,
            loading_since: None,
            publish_retry: None,
            confirm: None,
            note: String::new(),
            destination: None,
            drafts: Default::default(),
            send_pending: None,
            friend_pending: None,
            config_results: Default::default(),
            mobile,
            #[cfg(any(target_os = "android", test))]
            updater: Default::default(),
        }
    }
    pub fn logged_in(&self) -> bool {
        self.session["token"].is_string()
    }
    pub fn is_online(&self) -> bool {
        self.online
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
            + usize::from(self.providers.needs_attention())
    }
    pub fn commit_edit(&mut self, text: Option<String>) {
        if let Some(edit) = self.edit.take()
            && let Some(text) = text
        {
            if edit.id == 6 {
                if let Some((ctx, key)) = self.choice_filter.take() {
                    ctx.data_mut(|d| d.insert_temp(key, text.chars().take(64).collect::<String>()));
                    ctx.request_repaint();
                }
                return;
            }
            if edit.multiline() && edit.destination != self.destination {
                if let Some(key) = edit.destination {
                    self.cache_draft(key, text);
                }
                return;
            }
            if edit.multiline() {
                self.queued = false;
            }
            if edit.id < self.inputs.len() {
                self.inputs[edit.id] = text;
            }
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

    /// Read a versioned cloud configuration owned by the signed-in Link
    /// account. The relay returns metadata only for accounts and keeps bearer
    /// credentials on each device.
    pub fn config_read(&mut self, ctx: &Context, section: &str) -> bool {
        let client = txt(&self.session["id"]).to_owned();
        if !self.logged_in() || client.is_empty() || !matches!(section, "accounts" | "providers") {
            return false;
        }
        self.send(
            ctx,
            json!({"op":"configRead","section":section,"client":client}),
        )
    }

    /// Write a validated cloud configuration using optimistic revisioning.
    /// Callers must keep provider keys local unless they have explicitly
    /// chosen an encrypted provider document policy.
    pub fn config_write(&mut self, ctx: &Context, section: &str, base: u64, document: V) -> bool {
        let client = txt(&self.session["id"]).to_owned();
        if !self.logged_in() || client.is_empty() || !matches!(section, "accounts" | "providers") {
            return false;
        }
        self.send(
            ctx,
            json!({"op":"configWrite","section":section,"client":client,"base":base,"document":document}),
        )
    }

    pub fn config_revision(&self, section: &str) -> Option<u64> {
        self.data["configRevisions"][section].as_u64()
    }

    pub fn take_config_result(&mut self) -> Option<V> {
        self.config_results.pop_front()
    }
    fn cache_draft(&mut self, key: DraftKey, text: String) {
        self.drafts.retain(|(k, _)| k != &key);
        if !text.is_empty() {
            self.drafts.push_front((key, text));
        }
    }

    fn change_view(&mut self, mut view: V) {
        // Routing and grants use the authoritative task state. An older
        // metrics sample must not resurrect a completed turn in the footer.
        if view["busy"] == false
            && let Some(stats) = view["stats"].as_object_mut()
        {
            stats.remove("elapsed");
            stats.remove("phase");
        }
        if !self.target.is_empty() && (!view.is_object() || view["loading"] == true) {
            self.sync_wait.get_or_insert_with(Default::default);
        } else {
            self.sync_wait = None;
        }
        self.text_ack(&view);
        #[cfg(any(target_os = "android", test))]
        self.upload_ack(&view);
        let next = (view.is_object() && view["loading"] != true && view["unavailable"] != true)
            .then(|| DraftKey {
                device: self.target.clone(),
                thread: match txt(&view["thread"]) {
                    "" if !self.pin.is_empty() => &self.pin,
                    "" => txt(&view["scope"]),
                    id => id,
                }
                .to_owned(),
            });
        #[cfg(any(target_os = "android", test))]
        let next = if self.mobile
            && view["loading"] == true
            && !self.pin.is_empty()
            && self.capture.can_wait_for_sync()
            && self
                .destination
                .as_ref()
                .is_some_and(|key| key.device == self.target && key.thread == self.pin)
        {
            // A temporary missing revision is not a change of destination.
            // Keep the local picker alive without granting upload permission.
            self.destination.clone()
        } else {
            next
        };
        #[cfg(any(target_os = "android", test))]
        if self.mobile
            && next.is_some()
            && next == self.destination
            && view["uploads"] == true
            && self.view["uploads"] != true
            && !self.capture.active()
            && self.send_pending.is_none()
        {
            // The public snapshot knows the destination, but only the private
            // one can grant uploads and restore its parked attachment.
            self.capture.switch_draft(None, next.as_ref());
        }
        if next != self.destination {
            self.answered = None;
            #[cfg(any(target_os = "android", test))]
            {
                self.clear_mobile_echoes();
                // An implicit scope change must not turn an in-flight transfer
                // into a second sendable attachment. Back/Cancel is explicit.
                self.abandon_upload();
                self.capture.switch_draft(
                    self.destination.as_ref(),
                    next.as_ref().filter(|_| view["uploads"] == true),
                );
            }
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
        #[cfg(any(target_os = "android", test))]
        if self.mobile && self.destination.is_some() && view["uploads"] == false {
            let target = self.target.clone();
            self.retain_attachment_devices(|id| id != target);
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
        #[cfg(any(target_os = "android", test))]
        if self.mobile
            && let Some(rows) = view["rows"].as_array()
        {
            self.confirmed_echoes.retain(|e| !e.seen(rows));
        }
        questions::retire(&mut view, self.answered.as_ref());
        self.view = view;
    }

    fn watch(&mut self, ctx: &Context, id: &str) {
        if !self.send(ctx, json!({"op":"watch","device":id})) && !id.is_empty() {
            return;
        }
        self.branch = None;
        self.change_view(V::Null);
        self.target = id.into();
        self.pin.clear();
        self.sync_wait = (!id.is_empty()).then(remote_sync::Wait::default);
    }

    pub fn refresh(&mut self, ctx: &Context) {
        if self.logged_in() {
            self.published = V::Null;
            if self.send(
                ctx,
                json!({"op":"watch","device":self.target,"pin":self.pin,"wake":true}),
            ) && self.online
                && !self.pin.is_empty()
                && self.view["independent"] == true
                && self.view["thread"] == self.pin
                && !self.waiting_for_view()
            {
                // Keep text, scroll and the draft visible while revalidating.
                // No approval or message is enabled by the pre-resume snapshot.
                self.sync_wait.get_or_insert_with(Default::default);
            }
        }
    }

    fn leave(&mut self, ctx: &Context) {
        #[cfg(any(target_os = "android", test))]
        if self.mobile && self.cancel_upload() {
            // System Back cancels the transfer before leaving its owning draft.
            ctx.request_repaint();
            return;
        }
        #[cfg(any(target_os = "android", test))]
        if self.guard_delivery("back", "") {
            ctx.request_repaint();
            return;
        }
        let shared = array(&self.data["devices"])
            .iter()
            .any(|d| d["id"] == self.target && d["user"] != self.session["user"]);
        if shared {
            #[cfg(any(target_os = "android", test))]
            {
                let target = self.target.clone();
                self.retain_attachment_devices(|id| id != target);
            }
            self.send(ctx, json!({"op":"leave","device":self.target}));
        }
        self.watch(ctx, "");
    }

    fn set_auth_mode(&mut self, mode: AuthMode) {
        self.auth_mode = mode;
        self.reset_sent = false;
        self.auth_info.clear();
        for i in [1, 2, 9, 10, 11] {
            self.inputs[i].clear();
        }
        if mode == AuthMode::Reset
            && self.inputs[8].trim().is_empty()
            && !self.inputs[0].trim().is_empty()
        {
            self.inputs[8] = self.inputs[0].trim().to_owned();
        }
        self.error.clear();
    }
    fn open_email_editor(&mut self, open: bool) {
        self.email_editing = open;
        self.email_sent = false;
        self.email_busy = false;
        self.email_info.clear();
        self.inputs[1].clear();
        self.inputs[9].clear();
        if open {
            self.inputs[7] = txt(&self.data["email"]).to_owned();
        } else {
            self.inputs[7].clear();
        }
        self.error.clear();
    }
    fn cooldown_left(ctx: &Context, until: Option<Instant>) -> u64 {
        let Some(at) = until else {
            return 0;
        };
        let now = Instant::now();
        if at <= now {
            return 0;
        }
        let rem = at.duration_since(now);
        ctx.request_repaint_after(Duration::from_millis(500).min(rem));
        rem.as_secs() + u64::from(rem.subsec_millis() > 0)
    }
    pub fn back(&mut self, ctx: &Context) -> bool {
        if self.dismiss_provider(ctx) {
            return true;
        }
        if self.confirm.take().is_some() {
            return true;
        }
        #[cfg(any(target_os = "android", test))]
        if self.mobile && self.capture.voice {
            self.capture.clear();
            self.capture.voice = false;
            return true;
        }
        #[cfg(any(target_os = "android", test))]
        if self.mobile && mobile::dismiss_threads(ctx) {
            return true;
        }
        if !self.logged_in() {
            if self.auth_mode == AuthMode::SignIn {
                return false;
            }
            if !self.busy {
                self.set_auth_mode(AuthMode::SignIn);
            }
        } else if self.tab == 2 && self.email_editing {
            if !self.email_busy {
                self.open_email_editor(false);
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
        if self.logged_in() || !v["token"].is_string() {
            self.workspace = None;
        }
        self.providers = Default::default();
        self.transfers = Default::default();
        #[cfg(any(target_os = "android", test))]
        {
            self.retain_attachment_devices(|_| false);
            self.deleting = None;
            self.clear_mobile_echoes();
        }
        self.edit = None;
        self.drafts.clear();
        self.destination = None;
        self.auth_mode = AuthMode::SignIn;
        self.reset_sent = false;
        self.reset_cooldown = None;
        self.auth_info.clear();
        self.email_editing = false;
        self.email_sent = false;
        self.email_cooldown = None;
        self.email_busy = false;
        self.email_info.clear();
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
        self.urgent_publish = false;
        self.loading_since = None;
        self.publish_retry = None;
        self.view = V::Null;
        self.target.clear();
        self.pin.clear();
        self.sync_wait = None;
        self.text_receipt = None;
        self.answered = None;
        self.branch = None;
        self.tab = 0;
        self.error.clear();
        self.queued = false;
        self.send_pending = None;
        self.friend_pending = None;
        self.config_results.clear();
        self.copy_requested = false;
        for i in [1, 2, 4, 5, 7, 8, 9, 10, 11] {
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
        #[cfg(any(target_os = "android", test))]
        if self.mobile {
            // A grant can be withdrawn while viewing another peer or tab.
            self.retain_attachment_devices(|id| {
                array(&data["devices"])
                    .iter()
                    .any(|d| d["id"] == id && d["level"] == 2 && d["connected"] == true)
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
                            Ok(()) => {
                                self.published = snapshot;
                            }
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
                    #[cfg(any(target_os = "android", test))]
                    {
                        self.cancel_upload();
                        self.delivery_unknown();
                    }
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
                    self.email_busy = false;
                    self.error = if !self.logged_in() && msg == transport::OFFLINE {
                        "Could not reach Link. Check your connection and try again.".into()
                    } else {
                        msg
                    };
                }
                Event::Done => self.error.clear(),
                Event::ResetSent => {
                    self.busy = false;
                    self.error.clear();
                    self.reset_sent = true;
                    self.reset_cooldown = Some(Instant::now() + Duration::from_secs(60));
                    self.auth_info = "RESET_CODE_SENT".into();
                }
                Event::ResetDone(user) => {
                    self.busy = false;
                    self.error.clear();
                    self.reset_sent = false;
                    self.reset_cooldown = None;
                    self.auth_mode = AuthMode::SignIn;
                    if !user.is_empty() {
                        self.inputs[0] = user;
                    }
                    for i in [1, 2, 8, 9, 10, 11] {
                        self.inputs[i].clear();
                    }
                    self.auth_info = "RESET_PASSWORD_DONE".into();
                }
                Event::EmailCodeSent => {
                    self.email_busy = false;
                    self.error.clear();
                    self.email_sent = true;
                    self.email_cooldown = Some(Instant::now() + Duration::from_secs(60));
                    self.email_info = "EMAIL_CODE_SENT".into();
                }
                Event::EmailUpdated(addr) => {
                    self.email_busy = false;
                    self.error.clear();
                    self.email_editing = false;
                    self.email_sent = false;
                    self.email_cooldown = None;
                    self.inputs[1].clear();
                    self.inputs[7].clear();
                    self.inputs[9].clear();
                    if !addr.is_empty() {
                        Arc::make_mut(&mut self.data)["email"] = json!(addr);
                    }
                    self.email_info = "EMAIL_UPDATED".into();
                }
                Event::ProviderFailed(id) => self.provider_failure(&id),
                Event::ForkRejected(id) => self.reject_fork(&id),
                Event::TextRejected(id) => self.finish_text(&id, None),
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
                Event::ConfigResult(data) => {
                    self.config_results.push_back(data);
                    if self.config_results.len() > 8 {
                        self.config_results.pop_front();
                    }
                }
                Event::ConfigFailed {
                    section,
                    message,
                    retry_after,
                    conflict,
                } => {
                    self.config_results.push_back(json!({
                        "section": section,
                        "revision": 0,
                        "error": true,
                        "message": message,
                        "retryAfter": retry_after,
                        "conflict": conflict,
                    }));
                    if self.config_results.len() > 8 {
                        self.config_results.pop_front();
                    }
                }
                #[cfg(any(target_os = "android", test))]
                Event::UploadRejected { id, definite } => {
                    if self.delivery_id() == Some(id.as_str()) {
                        self.complete_delivery(definite.then_some(false));
                    }
                }
                Event::MessageResult(ok) => {
                    if self.text_receipt.is_some() {
                        continue;
                    }
                    #[cfg(any(target_os = "android", test))]
                    if self.delivery_id().is_some() {
                        continue;
                    }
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
                    let selected = data["device"] == self.target && txt(&data["pin"]) == self.pin;
                    if self.target.is_empty() || selected {
                        self.online = true;
                    }
                    if self.online && self.error == transport::OFFLINE {
                        self.error.clear();
                    }
                    // A new subscription must not wait for the next streaming tick.
                    if !self.mobile
                        && (data["needsPublish"] == true
                            || data["watchers"] != self.data["watchers"]
                            || !array(&data["actions"]).is_empty())
                    {
                        self.urgent_publish = true;
                    }
                    if data["needsPublish"] == true {
                        self.published = V::Null;
                    }
                    if !self.target.is_empty()
                        && selected
                        && !array(&data["devices"]).iter().any(|d| {
                            d["id"] == self.target && d["online"] == true && d["connected"] == true
                        })
                    {
                        // Invalidate the remote content even on the Account or Friends tab.
                        self.watch(ctx, "");
                    } else if selected {
                        let control = array(&data["devices"]).iter().any(|d| {
                            d["id"] == self.target && d["connected"] == true && d["level"] == 2
                        });
                        if control
                            && !self.pin.is_empty()
                            && self.pending_here()
                            && data["delivery"].is_object()
                        {
                            self.text_ack(&data["delivery"]);
                            #[cfg(any(target_os = "android", test))]
                            self.upload_ack(&data["delivery"]);
                        }
                        if !self.pin.is_empty() && !control {
                            // A read-only peer can only fetch the public view.
                            // Never leave or re-request the connection here.
                            self.pin.clear();
                            self.change_view(V::Null);
                            self.send(ctx, json!({"op":"watch","device":self.target}));
                        } else if data["revision"].as_u64().is_none() {
                            if control && !self.pin.is_empty() {
                                self.loading_pin();
                            } else {
                                self.change_view(V::Null);
                            }
                        } else if let Some(view) = data.get_mut("view").map(V::take) {
                            self.synced_view(ctx, view, control);
                        } else if resuming {
                            // Never re-enable commands using a pre-disconnect view.
                            if control && !self.pin.is_empty() {
                                self.loading_pin();
                            } else {
                                self.change_view(V::Null);
                            }
                            self.send(
                                ctx,
                                json!({"op":"watch","device":self.target,"pin":self.pin}),
                            );
                        }
                    }
                    for action in array(&data["actions"]) {
                        if action["provider"].is_object() {
                            self.provider_packet(
                                ctx,
                                txt(&action["source"]),
                                &action["provider"],
                                array(&data["devices"]),
                            );
                        } else if action["action"]["kind"] == "note" {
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
                    // Consume private envelopes once. Do not retain them in the UI snapshot.
                    if let Some(items) = data["actions"].as_array_mut() {
                        items.retain(|item| !item["provider"].is_object());
                    }
                    self.update_roster(data);
                }
            }
        }
        self.check_provider_time(ctx);
        self.poll_fork(ctx);
        self.poll_view(ctx);
        self.poll_text(ctx);
        #[cfg(any(target_os = "android", test))]
        self.poll_upload(ctx);
        if self.mobile {
            self.publish(ctx, || json!({"mobile":true,"title":"Android"}))
        }
        actions
    }
    // The normal snapshot still carries the same receipt for older relays
    // and for clients that missed this out-of-band update during reconnect.
    pub fn report_deliveries(&mut self, ctx: &Context, items: Vec<V>) {
        if self.logged_in() && self.online && !items.is_empty() {
            self.send(ctx, json!({"op":"deliveries","items":items}));
        }
    }

    pub fn prioritize_publish(&mut self) {
        self.urgent_publish = true;
    }

    pub fn publish(&mut self, ctx: &Context, build: impl FnOnce() -> V) {
        if !self.logged_in() || !self.online || self.publishing.is_some() {
            return;
        }
        let now = Instant::now();
        let due = self.publish_retry.unwrap_or_else(|| {
            if self.urgent_publish {
                now
            } else if self
                .loading_since
                .is_some_and(|since| since.elapsed() < Duration::from_millis(500))
            {
                self.last + Duration::from_millis(60)
            } else {
                self.last + Duration::from_millis(500)
            }
        });
        if due > now {
            ctx.request_repaint_after(due - now);
            return;
        }
        self.publish_retry = None;
        self.last = now;
        self.urgent_publish = false;
        let new = build();
        let loading = new
            .get("private")
            .and_then(V::as_object)
            .is_some_and(|views| views.values().any(|entry| entry["view"]["loading"] == true));
        if loading {
            // The relay already shows "loading". Let a quick local history read
            // finish before spending two network round trips on the same placeholder.
            let started = *self.loading_since.get_or_insert(now);
            ctx.request_repaint_after(Duration::from_millis(
                if now.duration_since(started) < Duration::from_millis(500) {
                    60
                } else {
                    500
                },
            ));
            if now.duration_since(started) < Duration::from_millis(110) {
                // Suppress placeholder-only frames, never hold a completed
                // read or a receipt behind a different device's slow pin.
                let ready = new["private"].as_object().is_some_and(|views| {
                    views.iter().any(|(device, entry)| {
                        entry["view"]["loading"] != true
                            && self.published["private"].get(device) != Some(entry)
                    })
                });
                if !ready {
                    return;
                }
            }
            if self.published.get("private") == new.get("private")
                && now.duration_since(started) < Duration::from_millis(500)
            {
                return;
            }
        } else {
            self.loading_since = None;
        }
        if self.published != new {
            if self.send(ctx, json!({"op":"publish","view":new})) {
                self.publishing = Some(new);
            } else {
                ctx.request_repaint_after(Duration::from_millis(500));
            }
        }
    }
    fn field(&mut self, ui: &mut Ui, i: usize, hint: &str) -> bool {
        let secret = matches!(i, 1 | 2 | 10 | 11);
        let accent = if i == 5 {
            self.composer_color(ui.visuals().dark_mode)
        } else {
            None
        };
        let art = match i {
            0 | 8 => Art::Avatar,
            1 | 10 | 11 => Art::Shield,
            2 | 9 => Art::Star,
            3 if !self.mobile => Art::Monitor,
            3 => Art::Phone,
            4 => Art::Agent(1),
            7 => Art::Globe,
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
            if mobile::field(ui, i, art, val, hint, self.inputs[i].is_empty(), accent) {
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
            let edit_id = ui.id().with(("link-field", i));
            let mut enter_submit = false;
            if i == 5 && ui.memory(|m| m.has_focus(edit_id)) {
                ui.input_mut(|input| {
                    if !input
                        .events
                        .iter()
                        .any(|e| matches!(e, egui::Event::Ime(_)))
                    {
                        input.events.retain(|e| {
                            if let egui::Event::Key {
                                key: Key::Enter,
                                pressed: true,
                                repeat,
                                modifiers,
                                ..
                            } = e
                                && modifiers.is_none()
                            {
                                enter_submit |= !repeat;
                                return false;
                            }
                            true
                        });
                    }
                });
            }
            let edit = if i == 5 {
                TextEdit::multiline(&mut self.inputs[i])
                    .id(edit_id)
                    .desired_rows(2)
            } else {
                TextEdit::singleline(&mut self.inputs[i]).id(edit_id)
            };
            let response =
                skin::editor(ui, art, edit.hint_text(hint).password(secret), hint, accent);
            if response.changed() && i == 5 {
                self.queued = false;
            }
            if i == 5 {
                enter_submit
            } else {
                response.lost_focus() && ui.input(|v| v.key_pressed(Key::Enter))
            }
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
    fn envelope(&self, kind: &str, value: &str) -> V {
        let mut act = json!({"kind":kind,"text":value,"thread":self.view["thread"],"turn":self.view["turn"],"approval":self.view["approval"],"scope":self.view["scope"]});
        if matches!(kind, "settings" | "message")
            && self.view["prefs"].is_object()
            && !self.pin.is_empty()
        {
            act["preferences"] = self.view["prefs"].clone();
        }
        json!({"op":"send","device":self.target,"pin":self.pin,"action":act})
    }
    pub(crate) fn host_update_summary(
        view: &V,
        en: bool,
    ) -> Option<(String, String, String, &'static str, bool)> {
        let u = view["hostUpdate"].as_object()?;
        let state = u.get("state").and_then(V::as_str).unwrap_or("idle");
        let current = u.get("current").and_then(V::as_str).unwrap_or("");
        let target = u.get("target").and_then(V::as_str).unwrap_or("");
        let blocker = u.get("blocker").and_then(V::as_str).unwrap_or("");
        let err = u.get("error").and_then(V::as_str).unwrap_or("");
        let size = u.get("size").and_then(V::as_u64).unwrap_or(0);
        let received = u.get("received").and_then(V::as_u64).unwrap_or(0);
        let total = u.get("total").and_then(V::as_u64).unwrap_or(size);
        let l = |a, b| tr(en, a, b);
        let ver_tag = if current.is_empty() {
            String::new()
        } else {
            format!("v{current}")
        };
        let (title, detail, badge, cmd, enabled) = match state {
            "checking" => (
                l("正在检查电脑更新…", "Checking desktop update…").into(),
                ver_tag,
                l("取消", "Cancel").into(),
                "cancel",
                true,
            ),
            "available" => {
                let sz = if size > 0 {
                    format!("{:.1} MiB", size as f64 / 1048576.)
                } else {
                    String::new()
                };
                (
                    format!("{} v{target}", l("远程更新到", "Update PC to")),
                    if sz.is_empty() {
                        ver_tag
                    } else {
                        format!("{ver_tag} · {sz}")
                    },
                    l("更新", "Update").into(),
                    "install",
                    true,
                )
            }
            "downloading" => {
                let pct = received
                    .min(total)
                    .saturating_mul(100)
                    .checked_div(total)
                    .unwrap_or(0);
                (
                    format!("{} {pct}%", l("电脑正在下载更新", "Downloading update")),
                    if target.is_empty() {
                        ver_tag
                    } else {
                        format!("v{target}")
                    },
                    l("取消", "Cancel").into(),
                    "cancel",
                    true,
                )
            }
            "verifying" => (
                l("电脑正在校验更新包…", "Verifying update…").into(),
                if target.is_empty() {
                    ver_tag
                } else {
                    format!("v{target}")
                },
                "...".into(),
                "check",
                false,
            ),
            "ready" => {
                if !blocker.is_empty() {
                    (
                        format!("{} v{target}", l("更新就绪 · 等待重启", "Ready to install")),
                        blocker.into(),
                        l("重试", "Retry").into(),
                        "install",
                        true,
                    )
                } else {
                    (
                        format!(
                            "{} v{target}",
                            l("安装并重启电脑端", "Install & restart PC")
                        ),
                        l("已通过签名与 SHA-256 校验", "Signed & verified").into(),
                        l("重启", "Install").into(),
                        "install",
                        true,
                    )
                }
            }
            "installing" | "restarting" => (
                l("电脑正在安装并重启…", "Desktop installing & restarting…").into(),
                l("重启后将自动重连", "Reconnects automatically").into(),
                "...".into(),
                "check",
                false,
            ),
            "current" => (
                l("远程检查电脑更新", "Check desktop updates").into(),
                if ver_tag.is_empty() {
                    l("已是最新版本", "Up to date").into()
                } else {
                    format!("{ver_tag} · {}", l("已是最新", "Up to date"))
                },
                l("检查", "Check").into(),
                "check",
                true,
            ),
            "checkFailed" | "failed" => (
                l("远程更新未完成", "Desktop update failed").into(),
                if !err.is_empty() {
                    err.into()
                } else {
                    l("点此重试检查或更新", "Tap to retry").into()
                },
                l("重试", "Retry").into(),
                "check",
                true,
            ),
            _ => (
                l("远程检查电脑更新", "Check desktop updates").into(),
                ver_tag,
                l("检查", "Check").into(),
                "check",
                true,
            ),
        };
        Some((title, detail, badge, cmd, enabled))
    }

    pub(crate) fn remote_update(&mut self, ctx: &Context, command: &str) {
        if !self.online
            || !self.view.is_object()
            || self.waiting_for_view()
            || self.binding_pin()
            || !matches!(command, "check" | "install" | "cancel")
        {
            return;
        }
        let mut b = self.envelope("update", "");
        b["action"]["command"] = json!(command);
        if command == "install" {
            let target = txt(&self.view["hostUpdate"]["target"]);
            let current = txt(&self.view["hostUpdate"]["current"]);
            let label = if !target.is_empty() {
                format!("v{current} → v{target}")
            } else if !current.is_empty() {
                format!("v{current}")
            } else {
                String::new()
            };
            self.confirm = Some((label, b));
            return;
        }
        self.send(ctx, b);
    }

    fn action(&mut self, ctx: &Context, kind: &str, value: &str) {
        if !self.online || !self.view.is_object() {
            return;
        }
        if matches!(kind, "open" | "new") {
            if self.branch.is_some() {
                return;
            }
            #[cfg(any(target_os = "android", test))]
            if self.mobile && (self.upload_percent().is_some() || self.guard_delivery(kind, value))
            {
                return;
            }
            if self.view["independent"] == true && (kind == "new" || !value.is_empty()) {
                self.select_remote(ctx, if kind == "new" { "" } else { value }, false);
            }
            return;
        }
        if self.waiting_for_view() || self.binding_pin() {
            return;
        }
        if kind == "message" {
            self.submit_text(ctx, value, self.primary_send());
            return;
        }
        if self.send_pending.is_some() && kind == "note" {
            return;
        }
        let b = self.envelope(kind, value);
        if matches!(kind, "allow" | "deny" | "stop" | "new") {
            self.confirm = Some((kind.to_owned(), b));
            return;
        }
        if self.send(ctx, b) && kind == "note" {
            self.queued = false;
            self.send_pending = self.destination.clone().map(|key| (key, value.into()));
        }
    }
    pub fn show(&mut self, ui: &mut Ui, en: bool) {
        #[cfg(any(target_os = "android", test))]
        if self.mobile {
            self.show_mobile(ui, en);
        } else {
            self.show_desktop(ui, en);
        }
        #[cfg(not(any(target_os = "android", test)))]
        self.show_desktop(ui, en);
        if let Some(value) = hyperlink::take(ui.ctx()) {
            if let Some((id, "")) = topic::thread_reference(&value)
                && array(&self.view["threads"])
                    .iter()
                    .any(|row| row["id"] == id)
            {
                self.action(ui.ctx(), "open", id);
            } else {
                self.error(tr(
                    en,
                    "请在原设备上打开此链接，长按可复制地址",
                    "Open this link on its host or copy the address",
                ));
            }
        }
        self.provider_dialog(ui, en);
    }
    fn authenticate(&mut self, ctx: &Context, en: bool) {
        let l = |a, b| tr(en, a, b);
        if self.busy {
            return;
        }
        let register = self.auth_mode == AuthMode::Register;
        let user = self.inputs[0].trim();
        let mail = email::normalize(&self.inputs[7]);
        let invalid = if !valid_username(user) {
            Some(l(
                "用户名需为 3–32 位字母、数字、短横线或下划线",
                "Use 3–32 letters, digits, dashes or underscores",
            ))
        } else if register && !email::valid(&mail) {
            Some(l("请输入有效的绑定邮箱地址", "Enter a valid email address"))
        } else if !password::valid(&self.inputs[1]) {
            Some(l(
                "密码至少 6 个字符，最多 256 字节",
                "Use at least 6 characters and at most 256 bytes",
            ))
        } else if register && !matches!(self.inputs[2].trim().len(), 4 | 24) {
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
            return;
        }
        let mut body = json!({
            "op": if register { "register" } else { "login" },
            "user": user,
            "password": self.inputs[1],
            "invite": self.inputs[2].trim(),
            "label": self.inputs[3].trim()
        });
        if register {
            body["email"] = json!(mail);
        }
        self.error.clear();
        self.auth_info.clear();
        self.busy = self.send(ctx, body);
    }

    fn request_reset_code(&mut self, ctx: &Context, en: bool) {
        let l = |a, b| tr(en, a, b);
        if self.busy || Self::cooldown_left(ctx, self.reset_cooldown) > 0 {
            return;
        }
        let account = self.inputs[8].trim().to_ascii_lowercase();
        if !valid_username(&account) && !email::valid(&account) {
            self.error = l(
                "请输入有效的 codex.rs 账号或绑定邮箱",
                "Enter a valid codex.rs username or bound email",
            )
            .into();
            return;
        }
        self.error.clear();
        self.auth_info.clear();
        self.busy = self.send(ctx, json!({"op":"resetRequest","account":account}));
    }

    fn confirm_reset_password(&mut self, ctx: &Context, en: bool) {
        let l = |a, b| tr(en, a, b);
        if self.busy {
            return;
        }
        let account = self.inputs[8].trim().to_ascii_lowercase();
        let code = self.inputs[9].trim();
        let invalid = if !valid_username(&account) && !email::valid(&account) {
            Some(l(
                "请输入有效的 codex.rs 账号或绑定邮箱",
                "Enter a valid codex.rs username or bound email",
            ))
        } else if !email::valid_code(code) {
            Some(l(
                "请输入 6 位数字邮箱验证码",
                "Enter the 6-digit email verification code",
            ))
        } else if !password::valid(&self.inputs[10]) {
            Some(l(
                "新密码至少 6 个字符，最多 256 字节",
                "Use at least 6 characters and at most 256 bytes",
            ))
        } else if self.inputs[10] != self.inputs[11] {
            Some(l("两次输入的新密码不一致", "Passwords do not match"))
        } else {
            None
        };
        if let Some(msg) = invalid {
            self.error = msg.into();
            return;
        }
        self.error.clear();
        self.busy = self.send(
            ctx,
            json!({
                "op":"resetConfirm",
                "account":account,
                "code":code,
                "password":self.inputs[10]
            }),
        );
    }

    fn request_email_code(&mut self, ctx: &Context, en: bool) {
        let l = |a, b| tr(en, a, b);
        if self.email_busy || !self.online || Self::cooldown_left(ctx, self.email_cooldown) > 0 {
            return;
        }
        let mail = email::normalize(&self.inputs[7]);
        if !email::valid(&mail) {
            self.error = l("请输入有效的邮箱地址", "Enter a valid email address").into();
            return;
        }
        if !password::valid(&self.inputs[1]) {
            self.error = l("请输入当前账号密码", "Enter your current password").into();
            return;
        }
        self.error.clear();
        self.email_info.clear();
        self.email_busy = self.send(
            ctx,
            json!({"op":"emailCode","email":mail,"password":self.inputs[1]}),
        );
    }

    fn confirm_email_bind(&mut self, ctx: &Context, en: bool) {
        let l = |a, b| tr(en, a, b);
        if self.email_busy || !self.online {
            return;
        }
        let mail = email::normalize(&self.inputs[7]);
        let code = self.inputs[9].trim();
        if !email::valid(&mail) {
            self.error = l("请输入有效的邮箱地址", "Enter a valid email address").into();
            return;
        }
        if !email::valid_code(code) {
            self.error = l(
                "请输入 6 位数字邮箱验证码",
                "Enter the 6-digit verification code",
            )
            .into();
            return;
        }
        self.error.clear();
        self.email_busy = self.send(ctx, json!({"op":"setEmail","email":mail,"code":code}));
    }

    fn status_banner(en: bool, code: &str) -> &str {
        let l = |a, b| tr(en, a, b);
        match code {
            "RESET_CODE_SENT" => l(
                "若该账号已绑定邮箱，6 位验证码已发送（10 分钟内有效）。未绑定邮箱请联系管理员重置。",
                "If this account has a bound email, a 6-digit code was sent (valid 10 min). Contact your admin if unbound.",
            ),
            "RESET_PASSWORD_DONE" => l(
                "密码已重置，所有旧设备已登出。请使用新密码登录。",
                "Password reset. All sessions were signed out. Sign in with your new password.",
            ),
            "EMAIL_CODE_SENT" => l(
                "6 位验证码已发送至新邮箱（10 分钟内有效），请查收并填写。",
                "A 6-digit verification code was sent to the new email (valid 10 min).",
            ),
            "EMAIL_UPDATED" => l(
                "绑定邮箱已更新，可用于日后找回密码。",
                "Recovery email updated.",
            ),
            other => other,
        }
    }
    fn send_message(&mut self, ctx: &Context, en: bool, mode: SendMode) {
        let l = |a, b| tr(en, a, b);
        let phone = self.view["mobile"] == true;
        let text = self.inputs[5].clone();
        if phone && text.chars().count() > 1200 {
            self.error = l(
                "手机留言最多 1200 个字符",
                "Use up to 1,200 characters for notes",
            )
            .into();
        } else if !phone && text.len() > 16000 {
            self.error = l("消息最多 16000 字节", "Use up to 16,000 bytes per message").into();
        } else if phone {
            self.action(ctx, "note", &text)
        } else {
            self.submit_text(ctx, &text, mode);
        }
    }
    fn has_control(&self) -> bool {
        self.online
            && array(&self.data["devices"]).iter().any(|d| {
                d["id"] == self.target
                    && d["level"] == 2
                    && d["connected"] == true
                    && d["online"] == true
            })
    }
    fn confirm_action(&mut self, ui: &mut Ui, en: bool, title: String, b: V) {
        let l = |a, b| tr(en, a, b);
        let ctx = ui.ctx().clone();
        let action = &b["action"];
        let op = txt(&b["op"]);
        #[cfg(any(target_os = "android", test))]
        if self.mobile && op == "leave_upload" {
            self.confirm_delivery(ui, en, &b);
            return;
        }
        if op == "send"
            && (!self.online
                || (self.mobile && !self.has_control())
                || !self.view.is_object()
                || self.target != b["device"]
                || txt(&b["pin"]) != self.pin
                || (action["kind"] != "update"
                    && (action["scope"] != self.view["scope"]
                        || action["turn"] != self.view["turn"]
                        || action["approval"] != self.view["approval"])))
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
                "update" => (
                    Art::Globe,
                    l("远程更新这台电脑？", "Update this computer remotely?"),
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
            "send" if action["kind"] == "update" => &title,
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
            "send" if action["kind"] == "update" => Some(l(
                "电脑端将自动校验签名与 SHA-256 并重启；如有运行中任务、终端或草稿，下载完成后会暂停等待空闲。",
                "The PC verifies the signature and SHA-256 before restarting. Active tasks, terminals or drafts pause restart until idle.",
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
                desktop::theme(ui);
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

    fn desktop_remote(&mut self, ui: &mut Ui, en: bool) {
        let l = |a, b| tr(en, a, b);
        let ctx = ui.ctx().clone();
        let mint = tint(ui);
        let roster = self.data.clone();
        let peers = array(&roster["devices"]);
        let Some(d) = peers
            .iter()
            .find(|v| v["id"] == self.target && v["connected"] == true && v["online"] == true)
        else {
            self.watch(&ctx, "");
            return;
        };
        let shared = d["user"] != self.session["user"];
        let centered = |ui: &mut Ui, content: &mut dyn FnMut(&mut Ui)| {
            let avail = ui.available_width();
            let width = avail.min(960.);
            let pad = ((avail - width) * 0.5).max(0.);
            ui.horizontal_top(|ui| {
                if pad > 0. {
                    ui.add_space(pad);
                }
                ui.allocate_ui_with_layout(
                    vec2(width.max(1.), 0.),
                    Layout::top_down(Align::Min),
                    content,
                );
            });
        };
        let mut leave = false;
        let control = self.online && d["level"] == 2;
        let phone = self.view["mobile"] == true;
        centered(ui, &mut |ui| {
            ui.horizontal_wrapped(|ui| {
                let back = if shared {
                    l("断开并返回", "Disconnect")
                } else {
                    l("返回设备", "Back to devices")
                };
                if button(ui, back, false) {
                    self.leave(&ctx);
                    leave = true;
                    return;
                }
                ui.strong(txt(&d["label"]));
                ui.weak(format!(
                    "@{}  ·  {}",
                    txt(&d["user"]),
                    if self.online {
                        access::scope(en, phone, &d["level"])
                    } else {
                        l("上次同步 · 只读", "Last snapshot · Read only")
                    }
                ));
            });
        });
        if leave {
            return;
        }
        if !self.view.is_object() {
            centered(ui, &mut |ui| {
                ui.add_space(6.);
                ui.weak(self.wait_title(en));
                if self.can_retry_view() && button(ui, l("重新同步", "Retry sync"), true) {
                    self.retry_view(&ctx);
                }
            });
            return;
        }
        if phone {
            ScrollArea::vertical()
                .id_salt(("remote-phone", &self.target))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    centered(ui, &mut |ui| {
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
                        if control {
                            let enter = self.field(
                                ui,
                                5,
                                l("给手机发送一条消息", "Send a note to this phone"),
                            );
                            let enabled = !self.binding_pin()
                                && !self.inputs[5].trim().is_empty()
                                && self.send_pending.is_none();
                            if ui
                                .add_enabled_ui(enabled, |ui| button(ui, l("发送", "Send"), true))
                                .inner
                                || (enter && enabled)
                            {
                                self.send_message(&ctx, en, SendMode::Send);
                            }
                        }
                    });
                });
            return;
        }
        let title = display_title(txt(&self.view["title"]), en, self.waiting_for_view()).to_owned();
        let busy = self.view["busy"] == true;
        let unsigned = self.codex_unsigned();
        let routed = self.view["prefs"]["pool"] == true;
        let model_display = match options::model_label(txt(&self.view["model"])) {
            "" => "Codex".to_owned(),
            model if routed => format!("{} · {model}", l("路由", "Routed")),
            model => model.to_owned(),
        };
        centered(ui, &mut |ui| {
            skin::heading(ui, &title);
            ui.horizontal_wrapped(|ui| {
                if self.online && !self.waiting_for_view() {
                    let (state_text, state_color) = if busy {
                        (l("运行中", "Running"), ui.visuals().warn_fg_color)
                    } else if unsigned {
                        (
                            l("未登录 Codex", "Codex not signed in"),
                            ui.visuals().warn_fg_color,
                        )
                    } else {
                        (l("就绪", "Ready"), mint)
                    };
                    ui.colored_label(state_color, format!("{model_display}  ·  {state_text}"));
                    if let Some(n) = self.view["queuedCount"].as_u64().filter(|n| *n > 0) {
                        ui.weak(format!("{} {n}", l("排队中", "Queued")));
                    }
                }
                if control && self.view["independent"] == true {
                    if self.can_fork() && button(ui, l("分支对话", "Fork"), false) {
                        self.request_fork(&ctx, None);
                    } else if self.branch.is_some() {
                        ui.weak(l("创建分支…", "Forking…"));
                    }
                    if button(ui, l("＋ 新对话", "+ New chat"), false) {
                        if !shared && !array(&self.view["projects"]).is_empty() {
                            self.workspace =
                                Some(desktop::ProjectPicker::Folders(self.target.clone()));
                        } else {
                            self.action(&ctx, "new", "")
                        }
                    }
                    if !self.binding_pin()
                        && self.view["busy"] == true
                        && button(ui, l("停止任务", "Stop"), false)
                    {
                        self.action(&ctx, "stop", "")
                    }
                    if !shared
                        && !self.binding_pin()
                        && let Some((title, detail, badge, cmd, enabled)) =
                            Self::host_update_summary(&self.view, en)
                    {
                        let label = if matches!(cmd, "install" | "cancel") {
                            title.clone()
                        } else {
                            format!("{badge} · {detail}")
                        };
                        if ui
                            .add_enabled(enabled && self.online, egui::Button::new(label))
                            .on_hover_text(format!("{title}\n{detail}"))
                            .clicked()
                        {
                            self.remote_update(&ctx, cmd);
                        }
                    }
                }
            });
            if control
                && self.view["independent"] == true
                && let Some(id) = skin::thread_menu(ui, en, &self.target, &self.view)
            {
                self.action(&ctx, "open", &id);
            }
        });
        if self.waiting_for_view() {
            centered(ui, &mut |ui| {
                ui.add_space(6.);
                ui.weak(self.wait_title(en));
                if self.can_retry_view() && button(ui, l("重新同步", "Retry sync"), true) {
                    self.retry_view(&ctx);
                }
            });
            return;
        }
        let pinned = (control
            && !self.binding_pin()
            && self.view["messageAckSupported"] == true
            && self.supports_send(SendMode::Steer))
        .then(|| questions::pending(&self.view).map(|(i, _)| i))
        .flatten();
        let mut follow_latest = false;
        let first_routed = self.first_routed_choice();
        TopBottomPanel::bottom(Id::new(("link-remote-dock", &self.target)))
            .frame(
                Frame::NONE
                    .fill(ui.visuals().panel_fill)
                    .inner_margin(Margin {
                        left: 0,
                        right: 0,
                        top: 6,
                        bottom: 4,
                    }),
            )
            .show_separator_line(false)
            .show_inside(ui, |ui| {
                centered(ui, &mut |ui| {
                    ui.separator();
                    if control && !self.binding_pin() && unsigned {
                        let warn = ui.visuals().warn_fg_color;
                        Frame::new()
                            .fill(warn.gamma_multiply(0.09))
                            .stroke(Stroke::new(1_f32, warn.gamma_multiply(0.45)))
                            .inner_margin(Margin::symmetric(10, 6))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal_wrapped(|ui| {
                                    ui.add(
                                        Label::new(
                                            RichText::new(l(
                                                "主机尚未登录 Codex 官方账号，发送官方模型将因未授权失败。",
                                                "Host is not signed in to Codex. Official models will fail with [AUTH].",
                                            ))
                                            .size(13.)
                                            .color(warn),
                                        )
                                        .wrap(),
                                    );
                                    if let Some(ref choice) = first_routed {
                                        let name = options::model_label(txt(&choice["id"]));
                                        let label = if en {
                                            format!("Switch to routed ({name})")
                                        } else {
                                            format!("切换到服务商路由 ({name})")
                                        };
                                        if button(ui, &label, true) {
                                            self.switch_to_choice(&ctx, choice, true);
                                        }
                                    } else {
                                        ui.weak(l(
                                            "请在主机「账号」页登录，或配置服务商模型。",
                                            "Sign in under Account on the host, or configure a routed provider.",
                                        ));
                                    }
                                });
                            });
                    }
                    if self.view["stats"].is_object() {
                        self.remote_stats(ui, en);
                    }
                    if control {
                        self.remote_preferences(ui, en);
                    }
                    if let Some(i) = pinned {
                        let row = &self.view["rows"][i];
                        let key = (
                            &self.target,
                            &self.pin,
                            txt(&row["turnId"]),
                            txt(&row["questionId"]),
                        );
                        let picked = ScrollArea::vertical()
                            .id_salt(("link-question", key))
                            .max_height((ui.ctx().content_rect().height() * 0.28).clamp(96., 240.))
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                ui.add_enabled_ui(self.send_pending.is_none(), |ui| {
                                    questions::Choices::new(
                                        false,
                                        en,
                                        (ui.ctx().content_rect().height() * 0.28).clamp(96., 240.),
                                        row["multiAnswer"] == true,
                                    )
                                    .show(ui, key, &row["questions"])
                                })
                                .inner
                            })
                            .inner;
                        if let Some(picks) = picked
                            && let Some(text) = questions::assemble(&row["questions"], &picks)
                        {
                            let id = txt(&row["questionId"]).to_owned();
                            self.submit_bound(&ctx, &text, SendMode::Steer, Some((&id, &picks)));
                            follow_latest |= self.pending_here();
                        }
                    }
                    if control && !self.binding_pin() && self.view["approval"].is_string() {
                        ui.push_id(("pending", txt(&self.view["approval"])), |ui| {
                            snippet::limited(
                                ui,
                                txt(&self.view["request"]),
                                snippet::Kind::Command,
                                en,
                                false,
                                (ui.ctx().content_rect().height() * 0.22).clamp(72., 190.),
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
                    if control {
                        let enter_send = self.field(
                            ui,
                            5,
                            l(
                                "给这台电脑的 Codex 发消息（Enter 发送，Shift+Enter 换行）",
                                "Message Codex on this device (Enter to send, Shift+Enter for newline)",
                            ),
                        );
                        let primary = self.primary_send();
                        let enabled = !self.binding_pin()
                            && !self.inputs[5].trim().is_empty()
                            && self.send_pending.is_none();
                        if enter_send && enabled && self.supports_send(primary) {
                            self.send_message(&ctx, en, primary);
                            follow_latest |= self.pending_here();
                        }
                        ui.horizontal_wrapped(|ui| {
                            for mode in [primary, SendMode::Queue] {
                                let main = mode == primary;
                                if !main && !self.supports_send(mode) {
                                    continue;
                                }
                                if ui
                                    .push_id((mode, &self.pin, txt(&self.view["turn"])), |ui| {
                                        ui.add_enabled_ui(
                                            enabled && self.supports_send(mode),
                                            |ui| button(ui, mode.label(en), main),
                                        )
                                        .inner
                                    })
                                    .inner
                                {
                                    self.send_message(&ctx, en, mode);
                                    follow_latest |= self.pending_here();
                                }
                                if primary == SendMode::Queue {
                                    break;
                                }
                            }
                            if self.binding_pin() {
                                ui.weak(self.wait_title(en));
                                if self.can_retry_view()
                                    && button(ui, l("重新同步", "Retry sync"), true)
                                {
                                    self.retry_view(&ctx);
                                }
                            } else if let Some(pending) = &self.text_receipt {
                                ui.weak(pending.label(en));
                            } else if self.send_pending.is_some() {
                                ui.weak(l("发送中…", "Sending…"));
                            } else if self.queued {
                                ui.weak(l("已入队，等待设备处理", "Queued for the device"));
                            } else if self.view["busy"] == true && primary == SendMode::Send {
                                ui.weak(l(
                                    "电脑任务进行中，完成后可发送",
                                    "Send when the desktop task finishes",
                                ));
                            }
                        });
                    }
                });
            });
        let mut recovery_action: Option<String> = None;
        let mut switch_routed = false;
        let transcript = CentralPanel::default()
            .frame(Frame::NONE.fill(ui.visuals().panel_fill))
            .show_inside(ui, |ui| {
                ScrollArea::vertical()
                    .id_salt(("remote", &self.target, txt(&self.view["thread"])))
                    .auto_shrink([false, false])
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        centered(ui, &mut |ui| {
                            ui.add_space(4.);
                            let rows = array(&self.view["rows"]);
                            if rows.is_empty() && !(control && self.view["approval"].is_string()) {
                                ui.weak(if busy {
                                    l("正在等待回复…", "Waiting for a reply…")
                                } else {
                                    l("此会话暂无消息", "No messages yet")
                                });
                            }
                            let mut reply =
                                if control && !self.binding_pin() && self.send_pending.is_none() {
                                    ReplyDraft::new(
                                        (
                                            "link-pc",
                                            &self.target,
                                            &self.pin,
                                            txt(&self.view["thread"]),
                                        ),
                                        &self.inputs[5],
                                    )
                                } else {
                                    ReplyDraft::default()
                                };
                            for (index, row) in rows.iter().enumerate() {
                                if pinned == Some(index) || transcript::notice(ui, row, en) {
                                    continue;
                                }
                                let user = row["user"] == true;
                                card(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        let (icon, _) = ui
                                            .allocate_exact_size(Vec2::splat(21.), Sense::hover());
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
                                        transcript::files(ui, row, en);
                                        if !txt(&row["text"]).is_empty() {
                                            let body = WidgetText::from(txt(&row["text"]))
                                                .into_galley(
                                                    ui,
                                                    Some(TextWrapMode::Wrap),
                                                    ui.available_width(),
                                                    TextStyle::Body,
                                                );
                                            let r =
                                                ui.add(Label::new(body.clone()).selectable(true));
                                            plain_links(
                                                ui,
                                                &body,
                                                r.rect.min,
                                                r.id,
                                                |r, label, url| {
                                                    hyperlink::handle(r, url, label, en, false)
                                                },
                                            );
                                        }
                                    } else {
                                        ui.push_id(
                                            ("link-message", index, txt(&row["text"])),
                                            |ui| {
                                                if row["truncated"] == true
                                                    || !row["kind"].is_null()
                                                    || !reply.show(
                                                        ui,
                                                        (
                                                            txt(&row["questionId"]),
                                                            txt(&row["turnId"]),
                                                            row["questionId"]
                                                                .is_null()
                                                                .then_some(index),
                                                        ),
                                                        txt(&row["text"]),
                                                        &row["questions"],
                                                        en,
                                                        false,
                                                    )
                                                {
                                                    transcript::reply(ui, row, en, false)
                                                }
                                            },
                                        );
                                    }
                                });
                            }
                            if let Some(text) = reply.picked {
                                self.inputs[5] = text;
                                self.queued = false;
                            }
                            if control
                                && !self.binding_pin()
                                && !busy
                                && self.send_pending.is_none()
                                && self.supports_send(SendMode::Send)
                                && let Some(last) = rows.last()
                                && last["user"] != true
                                && matches!(
                                    txt(&last["kind"]),
                                    "failed" | "interrupted" | "missing"
                                )
                            {
                                let last_kind = txt(&last["kind"]);
                                let retry_prompt = (last_kind == "failed")
                                    .then(|| {
                                        let prev = rows.get(rows.len().checked_sub(2)?)?;
                                        (prev["user"] == true
                                            && prev["truncated"] != true
                                            && array(&prev["files"]).is_empty()
                                            && !txt(&prev["text"]).trim().is_empty())
                                        .then(|| txt(&prev["text"]).to_owned())
                                    })
                                    .flatten();
                                ui.add_space(4.);
                                ui.horizontal_wrapped(|ui| {
                                    if unsigned
                                        && first_routed.is_some()
                                        && button(
                                            ui,
                                            l("切换到服务商路由", "Switch to routed model"),
                                            true,
                                        )
                                    {
                                        switch_routed = true;
                                    }
                                    if let Some(prompt) = retry_prompt {
                                        if button(ui, l("重试上一条", "Retry"), !unsigned) {
                                            recovery_action = Some(prompt);
                                        }
                                    } else if button(ui, l("继续", "Continue"), !unsigned) {
                                        recovery_action = Some("continue".into());
                                    }
                                });
                            }
                            ui.add_space(8.);
                        });
                    })
            })
            .inner;
        if switch_routed && let Some(choice) = first_routed {
            self.switch_to_choice(&ctx, &choice, true);
        }
        if let Some(text) = recovery_action {
            self.submit_text(&ctx, &text, SendMode::Send);
            follow_latest |= self.pending_here();
        }
        if follow_latest {
            latest::follow(&ctx, &transcript);
        }
        latest::show(
            ui,
            &transcript,
            l("回到底部", "Jump to latest"),
            mint,
            false,
            0.,
        );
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
                for page in 0..8 {
                    match page {
                        0 => {}
                        1 => {
                            l.auth_mode = AuthMode::Register;
                            l.error = "Invalid or expired invitation".into();
                        }
                        2 => {
                            l.auth_mode = AuthMode::Reset;
                            l.reset_sent = true;
                            l.auth_info = "RESET_CODE_SENT".into();
                            l.error.clear();
                        }
                        3 => {
                            l.account(json!({"user":l.inputs[0],"token":"test","id":"phone","label":long}));
                            l.update_roster(json!({"email":"demo@example.com","devices":[{"user":l.inputs[0],"label":long,"id":"desktop","online":true,"connected":true,"busy":true,"level":2}],"friends":[{"user":l.inputs[0],"accepted":true,"online":true,"working":true}]}));
                        }
                        4 => l.tab = 1,
                        5 => l.tab = 2,
                        6 => {
                            l.tab = 2;
                            l.email_editing = true;
                            l.email_sent = true;
                        }
                        _ => {
                            l.email_editing = false;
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
    fn immediate_watcher_publish_skips_short_lived_placeholders() {
        let (mut l, ctx, _emit, mut rx) = fixture();
        l.mobile = false;
        l.prioritize_publish();
        l.publish(
            &ctx,
            || json!({"private":{"phone":{"view":{"loading":true}}}}),
        );
        assert!(rx.try_recv().is_err());
        l.last -= Duration::from_millis(61);
        l.publish(
            &ctx,
            || json!({"private":{"phone":{"view":{"thread":"a"}}}}),
        );
        assert_eq!(
            rx.try_recv().unwrap()["view"]["private"]["phone"]["view"]["thread"],
            "a"
        );
    }
    #[test]
    fn a_late_completion_bypasses_the_idle_interval_but_not_transport_backoff() {
        let (mut l, ctx, _emit, mut rx) = fixture();
        l.mobile = false;
        l.last = Instant::now();
        l.loading_since = Some(l.last - Duration::from_secs(2));
        l.publish(&ctx, || panic!("no work on an idle frame"));
        l.prioritize_publish();
        l.publish_retry = Some(Instant::now() + Duration::from_secs(5));
        l.publish(&ctx, || panic!("retry window is still in effect"));
        l.publish_retry = None;
        l.publish(
            &ctx,
            || json!({"private":{"phone":{"view":{"thread":"slow"}}}}),
        );
        assert_eq!(
            rx.try_recv().unwrap()["view"]["private"]["phone"]["view"]["thread"],
            "slow"
        );
        assert!(l.loading_since.is_none());
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn one_fast_reader_is_not_blocked_by_another_loading_thread() {
        let (mut l, ctx, _emit, mut rx) = fixture();
        l.mobile = false;
        let mut views = json!({"private":{
            "a":{"pin":"slow","view":{"loading":true}},
            "b":{"pin":"fast","view":{"loading":true}},
        }});
        l.prioritize_publish();
        l.publish(&ctx, || views.clone());
        assert!(rx.try_recv().is_err());
        views["private"]["b"]["view"] = json!({"thread":"fast","rows":[]});
        l.prioritize_publish();
        l.publish(&ctx, || views.clone());
        assert_eq!(rx.try_recv().unwrap()["view"], views);
    }
    #[test]
    fn streaming_publishes_coalesce_without_waiting_a_full_poll_for_a_receipt() {
        let (mut l, ctx, emit, mut rx) = fixture();
        l.mobile = false;
        l.prioritize_publish();
        l.publish(&ctx, || json!({"sequence":1}));
        assert_eq!(rx.try_recv().unwrap()["view"]["sequence"], 1);
        for _ in 0..8 {
            l.prioritize_publish();
            l.publish(&ctx, || panic!("a second upload would race the first"));
        }
        emit.send(Event::Published(Ok(()))).unwrap();
        l.tick(&ctx);
        l.publish(&ctx, || json!({"sequence":10}));
        assert_eq!(rx.try_recv().unwrap()["view"]["sequence"], 10);
        assert!(rx.try_recv().is_err());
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
        l.action(&ctx, "stop", "");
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
        l.auth_mode = AuthMode::Register;
        l.inputs[1] = "demo123".into();
        l.inputs[2] = "code".into();
        assert!(
            l.back(&ctx)
                && l.auth_mode == AuthMode::SignIn
                && l.inputs[2].is_empty()
                && l.inputs[1].is_empty()
        );
        l.auth_mode = AuthMode::Reset;
        l.inputs[10] = "newpass".into();
        assert!(l.back(&ctx) && l.auth_mode == AuthMode::SignIn && l.inputs[10].is_empty());
        assert!(!l.back(&ctx));
    }
    #[test]
    fn private_fork_selects_exactly_once_and_keeps_the_original_draft() {
        let (mut l, ctx, emit, mut rx) = fixture();
        l.mobile = false;
        l.pin = "one".into();
        let update = |id: &str, ack: V, level: u64| {
            Event::State(json!({
                "device":"pc","pin":id,"revision":50,"devices":[{"id":"pc","level":level,"connected":true,"online":true}],
                "view":{"thread":id,"turn":"","scope":"s","forkSupported":true,"forkAck":ack,"independent":true,
                        "rows":[{"text":"Hello","turnId":"one-turn"}]}
            }))
        };
        emit.send(update("one", V::Null, 2)).unwrap();
        l.tick(&ctx);
        l.inputs[5] = "private draft".into();
        l.request_fork(&ctx, Some("missing"));
        assert!(rx.try_recv().is_err());
        l.request_fork(&ctx, Some("one-turn"));
        let first = rx.try_recv().unwrap();
        assert_eq!(first["action"]["afterTurnId"], "one-turn");
        assert_eq!(first["action"]["kind"], "fork");
        assert!(first["action"].get("text").is_none());
        let ack = json!({"id":first["action"]["forkId"],"accepted":true,"thread":"created"});
        l.request_fork(&ctx, None);
        l.action(&ctx, "new", "");
        emit.send(update(
            "one",
            json!({"id":"delayed","accepted":true,"thread":"wrong"}),
            2,
        ))
        .unwrap();
        l.tick(&ctx);
        assert_eq!(l.pin, "one");
        assert!(rx.try_recv().is_err() && l.branch.is_some());
        emit.send(update("one", ack.clone(), 2)).unwrap();
        l.tick(&ctx);
        assert_eq!(rx.try_recv().unwrap()["pin"], "created");
        assert!(l.branch.is_none());
        emit.send(update("created", V::Null, 2)).unwrap();
        l.tick(&ctx);
        assert!(l.inputs[5].is_empty());
        l.action(&ctx, "open", "one");
        assert_eq!(rx.try_recv().unwrap()["pin"], "one");
        emit.send(update("one", ack, 2)).unwrap();
        l.tick(&ctx);
        assert_eq!(l.inputs[5], "private draft");
        assert!(rx.try_recv().is_err());
        l.request_fork(&ctx, None);
        assert!(
            rx.try_recv().unwrap()["action"]
                .get("afterTurnId")
                .is_none()
        );
        emit.send(update("one", V::Null, 1)).unwrap();
        l.tick(&ctx);
        assert!(l.pin.is_empty() && !l.can_fork() && l.branch.is_none());
    }
    #[test]
    fn browsing_pins_locally_and_drops_late_views() {
        let (mut l, ctx, emit, mut rx) = fixture();
        l.action(&ctx, "open", "b");
        assert!(rx.try_recv().is_err(), "old hosts cannot be navigated");
        let view = |pin: &str, id: &str| {
            Event::State(
                json!({"device":"pc","pin":pin,"revision":42,"devices":[{"id":"pc","level":2,"connected":true,"online":true}],"view":{"thread":id,"independent":true,"scope":"scope","rows":[]}}),
            )
        };
        emit.send(view("", "one")).unwrap();
        l.tick(&ctx);
        assert_eq!(rx.try_recv().unwrap()["pin"], "one");
        emit.send(view("one", "one")).unwrap();
        l.tick(&ctx);
        l.inputs[5] = "draft one".into();
        l.action(&ctx, "open", "b");
        assert_eq!(
            rx.try_recv().unwrap(),
            json!({"op":"watch","device":"pc","pin":"b"})
        );
        emit.send(view("one", "one")).unwrap();
        l.tick(&ctx);
        assert_eq!(l.view["loading"], true);
        emit.send(view("b", "b")).unwrap();
        l.tick(&ctx);
        assert_eq!(l.view["thread"], "b");
        assert!(l.inputs[5].is_empty());
        l.action(&ctx, "open", "one");
        emit.send(view("one", "one")).unwrap();
        l.tick(&ctx);
        assert_eq!(l.inputs[5], "draft one");
    }

    #[test]
    fn desktop_remote_displays_auth_reason_unsigned_banner_routed_switch_and_retry() {
        let (mut l, ctx, emit, mut rx) = fixture();
        ctx.style_mut(|s| s.animation_time = 0.);
        l.mobile = false;
        l.pin = "chat-1".into();
        let state = Event::State(json!({
            "device":"pc",
            "pin":"chat-1",
            "revision":10,
            "devices":[{"id":"pc","label":"windows","user":"demacia1314","level":2,"connected":true,"online":true}],
            "view":{
                "thread":"chat-1",
                "turn":"",
                "title":"New conversation",
                "scope":"s1",
                "model":"gpt-6.3-astra",
                "independent":true,
                "busy":false,
                "adjustable":true,
                "codexSignedIn":false,
                "messageAckSupported":true,
                "prefs":{"model":"gpt-6.3-astra","pool":false,"effort":"high","tier":"","plan":false},
                "choices":[
                    {"pool":false,"id":"gpt-6.3-astra","levels":["high"],"fast":false,"ultra":false,"saved":"high","tier":""},
                    {"pool":true,"id":"gpt-6.3-astra","levels":["low","medium","high","xhigh"],"fast":false,"ultra":false,"saved":"high","tier":""}
                ],
                "rows":[
                    {"user":true,"text":"hi","turnId":"t1"},
                    {"user":false,"kind":"failed","reason":"AUTH","text":"本轮执行失败"}
                ],
                "stats":{}
            }
        }));
        emit.send(state).unwrap();
        l.tick(&ctx);
        let draw = |l: &mut Link, events| {
            ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280., 720.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().show(ctx, |ui| l.show(ui, false));
                },
            )
        };
        let out = draw(&mut l, vec![]);
        let texts: Vec<String> = out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                Shape::Text(t) => Some(t.galley.text().to_owned()),
                _ => None,
            })
            .collect();
        assert!(texts.iter().any(|t| t == "新对话"), "{texts:?}");
        assert!(
            texts
                .iter()
                .any(|t| t.contains("[AUTH]") && t.contains("服务未授权")),
            "{texts:?}"
        );
        assert!(
            texts.iter().any(|t| t.contains("切换到服务商路由")),
            "{texts:?}"
        );
        assert!(texts.iter().any(|t| t == "重试上一条"), "{texts:?}");
        let switch_pos = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text().starts_with("切换到服务商路由 (") => {
                    Some(t.visual_bounding_rect().center())
                }
                _ => None,
            })
            .unwrap();
        for pressed in [true, false] {
            draw(
                &mut l,
                vec![
                    egui::Event::PointerMoved(switch_pos),
                    egui::Event::PointerButton {
                        pos: switch_pos,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ],
            );
        }
        let sent = rx.try_recv().unwrap();
        assert_eq!(sent["op"], "send");
        assert_eq!(sent["action"]["kind"], "settings");
        assert_eq!(sent["action"]["preferences"]["pool"], true);
        assert_eq!(sent["action"]["preferences"]["model"], "gpt-6.3-astra");
        let out2 = draw(&mut l, vec![]);
        let retry_pos = out2
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text() == "重试上一条" => {
                    Some(t.visual_bounding_rect().center())
                }
                _ => None,
            })
            .unwrap();
        for pressed in [true, false] {
            draw(
                &mut l,
                vec![
                    egui::Event::PointerMoved(retry_pos),
                    egui::Event::PointerButton {
                        pos: retry_pos,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ],
            );
        }
        let retry = rx.try_recv().unwrap();
        assert_eq!(retry["op"], "send");
        assert_eq!(retry["action"]["kind"], "message");
        assert_eq!(retry["action"]["text"], "hi");
    }
}
