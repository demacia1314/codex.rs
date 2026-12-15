//! Offline Android workspace. It uses the same native layout, IME, scrolling,
//! media store and theme as Link. No session token, roster or remote socket is
//! available to this instance. Operations travel only to our NativeActivity.
use super::*;
use std::collections::VecDeque;

mod chat;
mod followups;
#[cfg(test)]
mod tests;
mod workspace;

#[derive(Default, Clone, Copy, Hash, PartialEq, Eq)]
enum Page {
    #[default]
    Chat,
    Menu,
    History,
    Project,
    Folders,
    NewProject,
    File,
    Diff,
    Extensions,
    Catalog,
    Plugin,
    Server,
    Sources,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum CoreRoute {
    #[default]
    Ready,
    Waiting,
    Changing,
    Failed,
}

impl CoreRoute {
    fn detail(self, en: bool) -> &'static str {
        match self {
            Self::Ready => "",
            Self::Waiting => tr(en, "任务结束后切换", "Switch when idle"),
            Self::Changing => tr(en, "正在切换网络…", "Switching network…"),
            Self::Failed => tr(en, "网络切换失败", "Switch failed"),
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Boot {
    #[default]
    Launch,
    Initialize,
    Models,
    Chat,
}

struct Prompt {
    title: String,
    body: String,
    action: V,
}

struct Recurring {
    thread: String,
    text: String,
    delay: Duration,
    due: Instant,
}

struct Echo {
    choice: bool,
    expected_turn: Option<String>,
    preparing: Option<String>,
    row: V,
    start: Instant,
    turn: Option<String>,
}

// Project, transient thread id and local account alias. No login data is
// serialized with a parked draft or shared with the paired Link device.
type BlankDraft = (String, String, String);

#[derive(Default)]
pub struct OnDevice {
    page: Page,
    route: CoreRoute,
    ask: Option<Prompt>,
    outbox: VecDeque<V>,
    profile: V,
    directory: V,
    blanks: VecDeque<BlankDraft>,
    recovering: Option<BlankDraft>,
    work: V,
    file: V,
    catalog: V,
    detail: V,
    catalog_tab: String,
    loading: bool,
    waiting: bool,
    switching: bool,
    fatal: bool,
    boot: Boot,
    exiting: bool,
    echo: Option<Echo>,
    reveal_sent: bool,
    start: Option<Instant>,
    first: Option<Duration>,
    recurring: Option<Recurring>,
    next_turns: followups::FollowUps,
    prefs: VecDeque<(String, V)>,
}

pub(super) struct BlankDrafts {
    parked: VecDeque<BlankDraft>,
    current: Option<BlankDraft>,
    next_turns: followups::FollowUps,
}

impl OnDevice {
    pub(super) fn park_blanks(&mut self, link: &mut Link) -> BlankDrafts {
        if self.pending()
            && self.next_turns.sending.is_none()
            && self.echo.as_ref().is_none_or(|e| !e.choice)
        {
            if self
                .echo
                .as_ref()
                .is_some_and(|e| e.row["text"] == link.inputs[5])
            {
                link.inputs[5].clear();
            }
            link.capture.clear();
        }
        self.keep_blank(link);
        BlankDrafts {
            // A recreated process starts with an unsigned API chat.
            current: self
                .blanks
                .iter()
                .find(|(_, id, owner)| owner.is_empty() && *id == link.pin)
                .cloned(),
            parked: std::mem::take(&mut self.blanks),
            next_turns: self.next_turns.park(),
        }
    }

    pub(super) fn restore_blanks(&mut self, saved: BlankDrafts) {
        self.blanks = saved.parked;
        self.next_turns = saved.next_turns;
        self.switching = saved.current.is_some();
        self.recovering = saved.current;
    }

    pub fn start() -> (Self, Link) {
        let mut link = Link::new(V::Null, true);
        link.capture.on_device();
        link.target = "on-device".into();
        link.online = true;
        let mut state = Self::default();
        state.outbox.push_back(json!({"op":"start"}));
        (state, link)
    }

    pub fn take_command(&mut self) -> Option<String> {
        self.outbox.pop_front().map(|v| v.to_string())
    }

    pub fn closed(&self) -> bool {
        self.exiting
    }

    pub fn bridge_failed(&mut self, link: &mut Link, en: bool) {
        self.open(link, Page::Chat);
        self.fatal = true;
        self.next_turns.pause();
        self.next_turns.visible = false;
        self.next_turns.sending = None;
        link.capture.voice = false;
        if !link.capture.ready() {
            link.capture.clear();
        }
        self.outbox.clear();
        self.echo = None;
        self.switching = false;
        self.recurring = None;
        link.error(tr(en, "本机核心连接中断", "On-device Core unavailable"));
    }

    fn pending(&self) -> bool {
        self.echo.as_ref().is_some_and(|e| e.turn.is_none())
    }

    fn account_locked(&self, link: &Link) -> bool {
        !txt(&link.view["owner"]).is_empty() && self.profile["key"] != true
    }

    fn available(&self, link: &Link) -> bool {
        !self.fatal
            && self.route == CoreRoute::Ready
            && self.profile["authPending"] != true
            && !self.switching
            && !self.pending()
            && !link.pin.is_empty()
            && link.view["busy"] != true
            && (!link.capture.active() || link.capture.ready())
    }

    fn open(&mut self, link: &mut Link, page: Page) {
        link.commit_edit(None);
        self.page = page;
        self.next_turns.visible = false;
        self.ask = None;
    }

    fn confirm(&mut self, title: &str, body: &str, action: V) {
        self.ask = Some(Prompt {
            title: title.into(),
            body: body.into(),
            action,
        });
    }

    fn queue(&mut self, link: &Link, mut request: V) {
        request["thread"] = json!(link.pin);
        self.outbox.push_back(request);
    }

    fn dispatch(&mut self, link: &mut Link, request: V) {
        match txt(&request["op"]) {
            "close" => {
                link.capture.clear();
                self.exiting = true;
            }
            "start" => {
                if !self.fatal {
                    return;
                }
                let mut saved = self.park_blanks(link);
                if link.pin.is_empty() {
                    saved.current = self.recovering.take();
                } else {
                    self.prefs.retain(|(k, _)| k != &link.pin);
                    self.prefs
                        .push_front((link.pin.clone(), link.view["prefs"].clone()));
                    self.prefs.truncate(64);
                }
                let mut fresh = recreation::restart_local(link);
                fresh.prefs = std::mem::take(&mut self.prefs);
                fresh.restore_blanks(saved);
                *self = fresh;
                return;
            }
            "recover" => {
                if self.available(link)
                    && let Some(entry) = self
                        .blanks
                        .iter()
                        .find(|(p, id, owner)| {
                            link.view["project"] == *p
                                && request["id"] == *id
                                && (owner.is_empty() || self.profile["account"] == *owner)
                        })
                        .cloned()
                {
                    let action = if !entry.2.is_empty() {
                        json!({"op":"newAccount","account":entry.2})
                    } else if !txt(&link.view["owner"]).is_empty() {
                        json!({"op":"newApi"})
                    } else {
                        json!({"op":"new"})
                    };
                    self.dispatch(link, action);
                    self.recovering = Some(entry);
                }
                return;
            }
            "fork" | "rewind" | "new" | "newApi" | "newAccount" | "resume" | "archive"
            | "project" => {
                if !self.available(link) {
                    return;
                }
                self.open(link, Page::Chat);
                link.error.clear();
                self.switching = true;
                self.recurring = None;
            }
            "signIn" | "signOut" => {
                if !self.available(link) || self.profile["phone"] == true || self.loading {
                    return;
                }
                self.recurring = None;
                link.commit_edit(None);
            }
            "key" | "speech" | "phone" | "stop" => {
                self.recurring = None;
                self.next_turns.pause();
            }
            "catalog" | "catalogAction" => {
                if !self.available(link) || self.loading {
                    return;
                }
                self.loading = true;
            }
            "queueVoice" => {
                self.enqueue(link, Some(&request));
                return;
            }
            "submit" => {
                self.submit_with_consent(link, Some(&request));
                return;
            }
            _ => {}
        }
        self.queue(link, request);
    }

    fn accepts_steer(&self, link: &Link) -> bool {
        link.view["busy"] == true
            && link.view["steerSupported"] != false
            && !txt(&link.view["turn"]).is_empty()
            && !link.pin.is_empty()
            && link.view["thread"] == link.pin
            && self.profile["key"] == true
            && !self.switching
            && !self.fatal
            && !self.pending()
            && self.profile["thread"] == link.pin
            && self.profile["authPending"] != true
            && !txt(&self.profile["route"]).is_empty()
            && !link.capture.voice
            && (!link.capture.active() || (link.capture.ready() && self.route == CoreRoute::Ready))
    }

    fn can_steer(&self, link: &Link) -> bool {
        self.accepts_steer(link) && (!link.inputs[5].trim().is_empty() || link.capture.ready())
    }

    fn submit_answer(&mut self, link: &mut Link, choice: remote::Answer) {
        if !self.accepts_steer(link)
            || questions::pending(&link.view).is_none_or(|(_, r)| {
                r["questionId"] != choice.id
                    || questions::assemble(&r["questions"], &choice.picks).as_ref()
                        != Some(&choice.text)
            })
        {
            return;
        }
        let id = txt(&link.view["turn"]).to_owned();
        self.queue(
            link,
            json!({"op":"steer","turn":id,"route":self.profile["route"],"text":choice.text,
            "answerTo":choice.id,"picks":choice.picks}),
        );
        self.echo = Some(Echo {
            expected_turn: Some(id),
            preparing: None,
            choice: true,
            row: json!({"user":true,"text":choice.text}),
            start: Instant::now(),
            turn: None,
        });
        self.reveal_sent = true;
        link.error.clear();
    }

    fn account_action(&mut self, link: &mut Link, en: bool) {
        if self.profile["phone"] == true {
            link.error(tr(en, "请先关闭手机操作", "Turn off Phone Use first"));
        } else if txt(&self.profile["account"]).is_empty() {
            link.commit_edit(None);
            self.confirm(tr(en,"登录 ChatGPT？","Sign in to ChatGPT?"),
                tr(en,"仅当前 Core 会话有效。使用设备码登录，当前 API 服务和草稿不变。",
                "Use a device code for this Core session. Your API provider and draft stay unchanged."),
                json!({"op":"signIn"}));
        } else {
            self.dispatch(
                link,
                json!({"op":"newAccount","account":self.profile["account"]}),
            );
        }
    }

    // A voice prompt grants one clip to one service in one conversation.
    // This snapshot stays in the local modal. Only the two route identifiers
    // and the normal attachment capability cross the native bridge.
    fn voice_consent(&self, link: &Link) -> Option<V> {
        if !link.capture.recorded()
            || (!self.available(link) && !self.can_steer(link))
            || self.profile["key"] != true
            || self.profile["thread"] != link.pin
            || txt(&self.profile["route"]).is_empty()
            || txt(&self.profile["speechId"]).is_empty()
            || txt(&self.profile["speech"]).is_empty()
        {
            return None;
        }
        Some(json!({"op":"submit","turn":link.view["turn"],
            "thread":link.pin,"route":self.profile["route"],
            "speechId":self.profile["speechId"],"speech":self.profile["speech"],
            "token":link.capture.ready_token()?,"generation":link.capture.generation(),
            "text":link.inputs[5],"prefs":link.view["prefs"]}))
    }

    fn speech_setup(&mut self, link: &mut Link, en: bool) {
        if self.profile["phone"] == true {
            link.error(tr(en, "请先关闭手机操作", "Turn off Phone Use first"));
        } else if self.available(link) && !txt(&link.view["owner"]).is_empty() {
            link.commit_edit(None);
            self.dispatch(link, json!({"op":"speech","route":self.profile["route"]}));
        }
    }

    fn ask_voice(&mut self, link: &mut Link, en: bool) {
        link.commit_edit(None);
        let Some(consent) = self.voice_consent(link) else {
            if link.view["busy"] == true {
                link.error(tr(
                    en,
                    "本轮结束后请先设置语音转写",
                    "Set up transcription after this turn",
                ));
            } else {
                self.speech_setup(link, en);
            }
            return;
        };
        let destination = txt(&consent["speech"]);
        let note = if txt(&link.view["owner"]).is_empty() {
            tr(
                en,
                "将这段录音发给该服务转写，再把文字发给模型。",
                "Send this recording to this provider, then send its transcript to the model.",
            )
        } else {
            tr(
                en,
                "仅将这段录音发给该服务转写。文字会发给 ChatGPT。",
                "Only this recording goes to the provider. Its transcript goes to ChatGPT.",
            )
        };
        self.confirm(
            tr(en, "转写并发送？", "Transcribe and send?"),
            &format!("{destination}\n{note}"),
            consent,
        );
    }

    fn submit(&mut self, link: &mut Link) {
        self.submit_with_consent(link, None);
    }

    fn submit_with_consent(&mut self, link: &mut Link, consent: Option<&V>) {
        if link.capture.recorded() != consent.is_some()
            || consent.is_some() && consent != self.voice_consent(link).as_ref()
        {
            return;
        }
        let steering = self.can_steer(link);
        if !steering && !self.available(link)
            || self.profile["key"] != true
            || (link.inputs[5].trim().is_empty() && !link.capture.ready())
        {
            return;
        }
        let prefs = &link.view["prefs"];
        let mut req = json!({"op":"send","text":link.inputs[5],"model":prefs["model"],
            "effort":prefs["effort"],"tier":prefs["tier"],"plan":prefs["plan"],"route":self.profile["route"]});
        let expected_turn = steering.then(|| txt(&link.view["turn"]).to_owned());
        if let Some(id) = &expected_turn {
            req =
                json!({"op":"steer","turn":id,"text":link.inputs[5],"route":self.profile["route"]});
        }
        let mut row = json!({"user":true,"text":link.inputs[5]});
        if let Some(grant) = consent {
            req["voiceService"] = grant["speechId"].clone();
        }
        if let Some(token) = link.capture.ready_token() {
            req["token"] = json!(token);
            row["files"] = json!([link.capture.display_name()]);
        }
        self.queue(link, req);
        link.commit_edit(None);
        link.error.clear();
        let start = Instant::now();
        if !steering {
            self.first = None;
            self.start = Some(start);
        }
        self.reveal_sent = true;
        self.echo = Some(Echo {
            choice: false,
            expected_turn,
            preparing: None,
            row,
            start,
            turn: None,
        });
    }

    fn recurring_tick(&mut self, link: &mut Link, ui: &Ui) {
        let Some(job) = &self.recurring else {
            return;
        };
        let now = Instant::now();
        if job.due > now {
            ui.ctx().request_repaint_after(job.due - now);
            return;
        }
        if self.profile["key"] != true
            || self.profile["phone"] == true
            || job.thread != link.pin
            || !ui.input(|i| i.focused)
        {
            self.recurring = None;
            return;
        }
        let text = job.text.clone();
        let delay = job.delay;
        let due = job.due;
        if let Some(job) = &mut self.recurring {
            job.due = now + delay;
        }
        ui.ctx().request_repaint_after(delay);
        if now.duration_since(due) < Duration::from_secs(2)
            && self.available(link)
            && self.next_turns.count(link) == 0
            && self.page == Page::Chat
            && self.ask.is_none()
            && link.edit.is_none()
            && !link.capture.active()
            && !link.capture.voice
            && link.inputs[5].is_empty()
            && !Popup::is_any_open(ui.ctx())
            && link.error.is_empty()
        {
            link.inputs[5] = text;
            self.submit(link);
        }
    }

    // Core doesn't necessarily persist a new thread until the first turn.
    // Track empty chats separately from the paged server index. Contents
    // remain only in Link's bounded text and attachment draft stores.
    fn keep_blank(&mut self, link: &Link) {
        let project = txt(&link.view["project"]);
        if !project.is_empty()
            && !link.pin.is_empty()
            && array(&link.view["rows"]).is_empty()
            && (!link.inputs[5].is_empty() || link.capture.ready())
        {
            self.blanks.retain(|(_, id, _)| id != &link.pin);
            self.blanks.push_front((
                project.to_owned(),
                link.pin.clone(),
                txt(&link.view["owner"]).to_owned(),
            ));
        }
    }

    fn recover_blank(&mut self, link: &mut Link, view: &V) -> Option<(String, bool)> {
        let (project, id, owner) = self.recovering.take()?;
        let thread = txt(&view["thread"]);
        if !self.switching
            || view["project"] != project
            || txt(&view["owner"]) != owner
            || !array(&view["rows"]).is_empty()
            || thread.is_empty()
            || thread == id
            || thread == link.pin
        {
            return None;
        }
        let old = DraftKey {
            device: link.target.clone(),
            thread: id.clone(),
        };
        let new = DraftKey {
            device: link.target.clone(),
            thread: thread.to_owned(),
        };
        if let Some(i) = link.drafts.iter().position(|(k, _)| k == &old)
            && let Some((_, text)) = link.drafts.remove(i)
        {
            link.cache_draft(new.clone(), text);
        }
        Some((id, link.capture.rekey(&old, new)))
    }

    fn accept_view(&mut self, link: &mut Link, mut event: V, en: bool) {
        let mut view = event["view"].take();
        let thread = txt(&view["thread"]).to_string();
        if thread.is_empty() {
            return;
        }
        let changed = thread != link.pin;
        let model_defaults = view["prefs"].clone();
        let mut restoring_file = false;
        let rewound = changed && self.switching && event["rewound"] == true;
        if changed {
            if self.pending() {
                return;
            }
            self.next_turns.pause();
            let recovered = if rewound {
                None
            } else {
                self.keep_blank(link);
                self.recover_blank(link, &view)
            };
            if !link.pin.is_empty() {
                self.prefs.retain(|(k, _)| k != &link.pin);
                self.prefs
                    .push_front((link.pin.clone(), link.view["prefs"].clone()));
                self.prefs.truncate(64);
            }
            let prefs_for = recovered.as_ref().map_or(&thread, |(id, _)| id);
            if let Some((_, p)) = self.prefs.iter().find(|(k, _)| k == prefs_for) {
                view["prefs"] = p.clone();
            } else if self.switching && link.view["prefs"].is_object() {
                view["prefs"] = link.view["prefs"].clone();
            }
            self.open(link, Page::Chat);
            self.work = V::Null;
            self.file = V::Null;
            self.catalog = V::Null;
            self.detail = V::Null;
            self.echo = None;
            self.reveal_sent = false;
            self.start = None;
            self.first = None;
            self.profile = V::Null;
            self.recurring = None;
            self.loading = false;
            self.waiting = false;
            link.error.clear();
            restoring_file = recovered.is_some_and(|(_, file)| file);
            if rewound && let Some(old) = link.destination.as_ref() {
                let before = txt(&event["before"]);
                let had_file = array(&link.view["rows"]).iter().any(|row| {
                    row["user"] == true
                        && txt(&row["turnId"]) == before
                        && !array(&row["files"]).is_empty()
                });
                if !link.capture.rewind(old, before) {
                    link.error(tr(
                        en,
                        "已保留草稿附件，请重新选择原附件",
                        "Draft attachment kept. Reselect the original attachment.",
                    ));
                }
                if had_file && !link.capture.ready() {
                    link.error(tr(
                        en,
                        "已恢复文字，请重新选择原附件",
                        "Text restored. Reselect the original attachment.",
                    ));
                }
                let prior = txt(&event["restore"]);
                if !prior.is_empty() && prior != link.inputs[5] {
                    if link.inputs[5].is_empty() {
                        link.inputs[5] = prior.to_owned();
                    } else {
                        link.inputs[5] = format!("{}\n{}", prior, link.inputs[5]);
                    }
                }
                // The edit moves into the verified fork. A normal fork always
                // parks the source draft, including its attachment.
                link.destination = Some(DraftKey {
                    device: link.target.clone(),
                    thread: thread.clone(),
                });
            }
            link.pin = thread;
        } else {
            // Metrics, pin changes and completion must never reset a selection
            // made in the composer while the turn was running.
            view["prefs"] = link.view["prefs"].clone();
        }
        // Never carry an API provider's fixed model to another binding or
        // let cached preferences bypass a service-specific selection.
        let selected = txt(&view["prefs"]["model"]);
        let fixed = txt(&view["fixedModel"]);
        let choices = array(&view["choices"]);
        if ((!fixed.is_empty() && selected != fixed)
            || (!choices.is_empty() && !choices.iter().any(|option| option["id"] == selected)))
            && model_defaults["model"].is_string()
        {
            for key in ["model", "tier", "effort"] {
                view["prefs"][key] = model_defaults[key].clone();
            }
        }
        self.switching = false;
        if !changed
            && event["accepted"] == true
            && self.pending()
            && let Some(sent) = array(&view["rows"])
                .iter()
                .rev()
                .find(|r| r["user"] == true)
            && let turn = txt(&sent["turnId"])
            && !turn.is_empty()
            && let Some(echo) = &mut self.echo
            && echo.row["text"] == sent["text"]
            && echo
                .expected_turn
                .as_deref()
                .is_none_or(|expected| expected == turn)
            && let Some(src) = link.destination.clone()
            && event["queueTicket"].as_u64().unwrap_or(0) == self.next_turns.sending.unwrap_or(0)
        {
            if let Some(id) = self.next_turns.sending {
                if !self.next_turns.receipt(link, src, id, turn) {
                    return;
                }
            } else if !echo.choice {
                if echo.expected_turn.is_none() || echo.row["files"].is_array() {
                    link.capture.accepted(src, turn);
                }
                if echo.row["text"] == link.inputs[5] {
                    link.inputs[5].clear();
                }
            }
            echo.turn = Some(turn.to_owned());
        }
        if view["busy"] != true {
            self.start = None;
        }
        if view["busy"] == true
            && !view["stats"]["first"].is_number()
            && let Some(first) = self.first
        {
            view["stats"]["first"] = json!(first.as_secs_f64());
        }
        view["uploads"] = json!(true);
        link.change_view(view);
        if restoring_file && !link.capture.ready() {
            link.error(tr(
                en,
                "附件已失效，请重新选择",
                "Attachment expired. Choose it again.",
            ));
        }
        if changed {
            self.blanks.retain(|(_, id, _)| {
                link.drafts
                    .iter()
                    .any(|(k, _)| k.thread == *id && k.device == link.target)
                    || link.capture.parked(&link.target, id)
            });
        }
    }

    // An unmaterialized thread can receive a new id on Core handoff.
    // Retain the exact composer, picker and local media, never a different chat.
    fn rekey_blank(&mut self, link: &mut Link, event: &V) {
        let next = txt(&event["thread"]);
        if self.route != CoreRoute::Changing
            || next.is_empty()
            || next == link.pin
            || link.pin.is_empty()
            || event["from"] != link.pin
            || link.view["thread"] != link.pin
            || !event["project"].is_string()
            || event["project"] != link.view["project"]
            || !array(&link.view["rows"]).is_empty()
            || link.view["busy"] == true
        {
            return;
        }
        let Some(key) = link
            .destination
            .as_mut()
            .filter(|key| key.thread == link.pin && key.device == link.target)
        else {
            return;
        };
        key.thread = next.to_owned();
        link.pin = next.to_owned();
        link.view["thread"] = json!(next);
        self.recurring = None;
        if self.profile.is_object() {
            self.profile["thread"] = json!(next);
        }
    }

    pub fn event(&mut self, link: &mut Link, data: &str, en: bool) {
        let Ok(mut m) = serde_json::from_str::<V>(data) else {
            return;
        };
        if self.exiting || self.fatal {
            return;
        }
        let kind = txt(&m["type"]);
        match kind {
            "boot" if link.pin.is_empty() => {
                self.boot = match txt(&m["phase"]) {
                    "init" => Boot::Initialize,
                    "models" => Boot::Models,
                    "chat" => Boot::Chat,
                    _ => return,
                };
            }
            "pause" => {
                self.recurring = None;
                self.next_turns.pause();
            }
            "coreRoute" => {
                self.next_turns.pause();
                if self
                    .ask
                    .as_ref()
                    .is_some_and(|p| matches!(txt(&p.action["op"]), "submit" | "queueVoice"))
                {
                    self.ask = None;
                }
                self.route = match txt(&m["phase"]) {
                    "waiting" => CoreRoute::Waiting,
                    "changing" => CoreRoute::Changing,
                    "failed" => CoreRoute::Failed,
                    "" => CoreRoute::Ready,
                    _ => return,
                };
            }
            "accountChanged" if m["thread"] == link.pin => {
                self.next_turns.pause();
                self.catalog = V::Null;
                self.detail = V::Null;
                self.ask = None;
                self.directory = V::Null;
                self.loading = false;
                self.waiting = false;
                self.recurring = None;
                if matches!(self.page, Page::Catalog | Page::Plugin | Page::Sources) {
                    self.open(link, Page::Extensions);
                }
            }
            "rekey" => self.rekey_blank(link, &m),
            "view" => self.accept_view(link, m, en),
            "state" => {
                if m["thread"].is_string() && m["thread"] != link.pin {
                    return;
                }
                if m["key"] != true || m["phone"] == true || m["route"] != self.profile["route"] {
                    self.recurring = None;
                }
                if m["route"] != self.profile["route"]
                    || m["key"] != true
                    || m["phone"] != self.profile["phone"]
                {
                    self.next_turns.pause();
                }
                self.profile = m;
                if self.ask.as_ref().is_some_and(|p| {
                    matches!(txt(&p.action["op"]), "submit" | "queueVoice")
                        && self.voice_consent(link).as_ref() != Some(&p.action)
                }) {
                    self.ask = None;
                }
            }
            "listPending" | "list" => {
                let Some(revision) = m["revision"].as_u64() else {
                    return;
                };
                let prior = self.directory["revision"].as_u64().unwrap_or_default();
                if revision < prior || !m["project"].is_string() {
                    return;
                }
                if kind == "listPending" {
                    if m["project"] != self.directory["project"] {
                        self.directory = m;
                    }
                    self.directory["loading"] = json!(true);
                } else if m["project"] == self.directory["project"] && revision > prior {
                    self.directory = m;
                }
            }
            "error" => {
                if self.next_turns.sending.take().is_some() {
                    self.next_turns.pause();
                }
                if !link.pin.is_empty() {
                    self.recovering = None;
                }
                if m["fatal"] == true {
                    self.bridge_failed(link, en);
                }
                if self.pending() && self.echo.take().is_some_and(|e| e.expected_turn.is_none()) {
                    self.start = None;
                }
                self.switching = !self.fatal && link.pin.is_empty() && self.recovering.is_some();
                self.recurring = None;
                self.loading = false;
                link.error(txt(&m["message"]));
            }
            _ if m["thread"] != link.pin || link.pin.is_empty() => {}
            "turnEnded" => self.advance(link, &m, en),
            "turnReady"
                if link.view["busy"] == true
                    && m["thread"] == link.pin
                    && link.view["thread"] == link.pin
                    && !txt(&m["turn"]).is_empty()
                    && m["turn"] == link.view["turn"] =>
            {
                link.view["steerSupported"] = true.into();
            }
            "preparing"
                if self.pending()
                    && (link.capture.ready() || self.next_turns.sending.is_some()) =>
            {
                let id = txt(&m["id"]);
                if !id.is_empty()
                    && let Some(echo) = &mut self.echo
                    && echo.preparing.is_none()
                {
                    echo.preparing = Some(id.to_owned());
                }
            }
            "usage" if link.view["busy"] == true => {
                let latest = array(&link.view["rows"])
                    .iter()
                    .rev()
                    .find(|v| v["user"] == true);
                if latest.is_some_and(|row| m["turn"].is_string() && row["turnId"] == m["turn"])
                    && m["usage"].as_u64().is_some_and(|n| n > 0)
                {
                    link.view["stats"]["usage"] = m["usage"].take();
                    if m["window"].as_u64().is_some_and(|n| n > 0) {
                        link.view["stats"]["window"] = m["window"].take();
                    }
                }
            }
            "stream" if link.view["busy"] == true => {
                if let Some(rows) = link.view["rows"].as_array_mut()
                    && let Some(i) = m["at"].as_u64().map(|v| v as usize)
                    && let Some(turn) = rows
                        .iter()
                        .rev()
                        .find(|v| v["user"] == true)
                        .map(|v| &v["turnId"])
                    && m["row"]["turnId"] == *turn
                    && m["row"]["user"] != true
                    && i <= rows.len()
                    && (i == rows.len() || rows[i]["user"] != true && rows[i]["turnId"] == *turn)
                {
                    let first_text =
                        self.first.is_none() && !txt(&m["row"]["text"]).trim().is_empty();
                    if i == rows.len() {
                        rows.push(m["row"].take());
                    } else {
                        rows[i] = m["row"].take();
                    }
                    if first_text {
                        self.first = m["first"]
                            .as_f64()
                            .and_then(|s| Duration::try_from_secs_f64(s).ok())
                            .or_else(|| self.start.map(|s| s.elapsed()));
                        if !link.view["stats"]["first"].is_number()
                            && let Some(first) = self.first
                        {
                            link.view["stats"]["first"] = json!(first.as_secs_f64());
                        }
                    }
                }
            }
            "interval"
                if self.available(link)
                    && self.profile["key"] == true
                    && self.profile["phone"] != true =>
            {
                if let Some(min) = m["minutes"]
                    .as_u64()
                    .filter(|n| matches!(n, 5 | 15 | 30 | 60 | 120))
                {
                    let delay = Duration::from_secs(min * 60);
                    self.recurring = Some(Recurring {
                        thread: link.pin.clone(),
                        text: txt(&m["text"]).into(),
                        delay,
                        due: Instant::now() + delay,
                    });
                    self.open(link, Page::Chat);
                }
            }
            _ => self.workspace_event(link, m, en),
        }
    }

    pub fn back(&mut self, link: &mut Link, ctx: &Context, en: bool) {
        if self.ask.take().is_some() || capture::dismiss(ctx) {
            return;
        }
        if std::mem::take(&mut self.next_turns.visible) {
            return;
        }
        if Popup::is_any_open(ctx) {
            Popup::close_all(ctx);
            return;
        }
        if self.page == Page::Chat {
            if link.capture.voice {
                link.capture.clear();
                link.capture.voice = false;
                return;
            }
            if link.view["busy"] == true
                || self.pending()
                || !link.inputs[5].is_empty()
                || link.capture.active()
                || !link.drafts.is_empty()
                || self.next_turns.active()
                || self.profile["key"] == true
                || self.switching
            {
                self.confirm(tr(en,"退出本机模式？","Leave on-device mode?"),
                    tr(en,"本机任务将停止，临时密钥、草稿和排队消息会清除。已保存的对话和项目保留。",
                       "Stops the local task and clears temporary keys, drafts and queued messages. Saved chats and projects stay on this device."),
                    json!({"op":"close"}));
            } else {
                self.dispatch(link, json!({"op":"close"}));
            }
            return;
        }
        let page = match self.page {
            Page::History | Page::Menu | Page::NewProject => Page::Chat,
            Page::File | Page::Folders => Page::Project,
            Page::Diff => Page::File,
            Page::Catalog => Page::Extensions,
            Page::Plugin | Page::Server | Page::Sources => Page::Catalog,
            _ => Page::Menu,
        };
        self.open(link, page);
    }

    pub fn show(&mut self, link: &mut Link, ui: &mut Ui, en: bool) {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        ui.spacing_mut().interact_size.y = 22.;
        self.recurring_tick(link, ui);
        let safe = ui.available_rect_before_wrap();
        let bounds =
            Rect::from_center_size(safe.center(), vec2(safe.width().min(720.), safe.height()));
        let mut bounds = bounds;
        if self.page == Page::Chat
            && bounds.height() >= 380.
            && !link.composing()
            && (!link.capture.active() || link.capture.ready())
            && !link.capture.voice
        {
            let tab = tab_bar(bounds);
            bounds.max.y = tab.top();
            let selected = navigation(ui, tab, en, CHAT_TAB, 0, false);
            if selected != CHAT_TAB && self.ask.is_none() && !self.next_turns.visible {
                link.commit_edit(None);
                ui.ctx()
                    .data_mut(|d| d.insert_temp(Id::new("pocket-home"), selected));
            }
        }
        let page = ui.id().with(("on-device", self.page));
        let mut body = area(ui, inset(bounds), page);
        skin::enter(&mut body, page);
        if self.page == Page::Chat {
            self.chat(link, &mut body, en);
            if let Some(target) = crate::hyperlink::take(ui.ctx()) {
                if let Some((id, "")) = crate::topic::thread_reference(&target) {
                    if self.available(link)
                        && array(&self.directory["threads"])
                            .iter()
                            .any(|row| row["id"] == id)
                    {
                        self.dispatch(
                            link,
                            json!({"op":"resume","id":id,"revision":self.directory["revision"]}),
                        );
                    } else {
                        self.open(link, Page::History);
                        self.queue(link, json!({"op":"history","direction":0}));
                        link.error(tr(
                            en,
                            "请在当前项目的历史对话中打开",
                            "Choose a chat from this project's history",
                        ));
                    }
                } else if self.page == Page::Chat
                    && !self.switching
                    && !self.fatal
                    && !link.pin.is_empty()
                    && self.ask.is_none()
                    && !self.loading
                    && !target.starts_with("//")
                    && !target.contains(['\0', '\r', '\n'])
                {
                    self.open(link, Page::Project);
                    self.work = V::Null;
                    self.queue(link, json!({"op":"fileOpen","link":target}));
                }
            }
        } else {
            self.workspace(link, &mut body, en);
        }
        self.queue_sheet(link, ui, en);
        if let Some(p) = self.ask.as_ref()
            && let Some(ok) = confirm(ui, en, Art::Shield, &p.title, &p.body, None, &p.action)
            && let Some(p) = self.ask.take()
            && ok
        {
            self.dispatch(link, p.action);
        }
        if !self.outbox.is_empty() {
            ui.ctx().request_repaint();
        }
    }
}
