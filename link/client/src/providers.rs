//! Native provider exchange. Sensitive data is held in a short-lived local
//! job, never in a chat action, the public roster, or application preferences.
use super::*;
use channel::{Channel, Invite};
use zeroize::Zeroizing;
mod channel;
mod dialog;
#[cfg(test)]
mod tests;

pub struct ProviderJob {
    pub transfer: String,
    pub replace: bool,
    // None means export. This type is intentionally not Debug or Serialize.
    pub document: Option<Zeroizing<String>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ProviderProblem {
    Busy,
    Empty,
    Invalid,
    Capacity,
    Storage,
    Offline,
    Declined,
    Expired,
    Unsaved,
    Unconfirmed,
    MobileEndpoint,
}

enum Stage {
    Connecting(Invite),
    Exporting(Channel),
    Waiting(Channel),
    Applying,
    Sent,
}

struct Session {
    id: String,
    peer: String,
    replace: bool,
    until: Instant,
    silent: bool,
    stage: Stage,
}
#[derive(Default)]
pub(super) struct Exchange {
    picker: Option<(String, bool)>,
    session: Option<Session>,
    job: Option<ProviderJob>,
    notice: Option<Result<usize, ProviderProblem>>,
}
impl Exchange {
    pub(super) fn active(&self) -> bool {
        self.picker.is_some() || self.session.is_some() || self.notice.is_some()
    }
    pub(super) fn visible(&self) -> bool {
        self.picker.is_some()
            || self.notice.is_some()
            || self.session.as_ref().is_some_and(|s| !s.silent)
    }
    pub(super) fn needs_attention(&self) -> bool {
        self.picker.is_some()
    }
    #[allow(dead_code)]
    pub(super) fn start(&mut self) {
        if !self.active() {
            self.picker = Some((String::new(), true));
        }
    }
    fn finish(&mut self, result: Result<usize, ProviderProblem>) {
        *self = Self {
            notice: Some(result),
            ..Default::default()
        };
    }
    fn fail(&mut self, error: ProviderProblem) {
        self.finish(Err(error));
    }
    fn clear(&mut self) {
        *self = Self::default();
    }
}

fn own(session: &V, d: &V) -> bool {
    d["user"] == session["user"]
        && session["user"].is_string()
        && d["id"] != session["id"]
        && d["id"].is_string()
        && d["online"] == true
}
fn peer(session: &V, d: &V) -> bool {
    own(session, d) && d["providerPeer"] == true
}

fn packet(peer: &str, id: &str, kind: &str) -> V {
    json!({"op":"providers","kind":kind,"device":peer,"transfer":id})
}

fn public_packet(peer: &str, id: &str, kind: &str, replace: bool, key: &str) -> V {
    let mut message = packet(peer, id, kind);
    message["public"] = json!(key);
    message["replace"] = json!(replace);
    message
}

fn preview(document: &str) -> Option<Vec<String>> {
    let data: V = serde_json::from_str(document).ok()?;
    if data["version"] != 1 {
        return None;
    }
    let providers = data["providers"].as_array()?;
    if !(1..=256).contains(&providers.len()) {
        return None;
    }
    providers
        .iter()
        .map(|p| {
            let url = reqwest::Url::parse(p["base"].as_str()?).ok()?;
            if !url.username().is_empty()
                || url.password().is_some()
                || url.query().is_some()
                || url.fragment().is_some()
            {
                return None;
            }
            let host = url.host_str()?;
            if url.scheme() != "https"
                && !(url.scheme() == "http" && matches!(host, "localhost" | "127.0.0.1" | "[::1]"))
            {
                return None;
            }
            Some(url.origin().ascii_serialization())
        })
        .collect()
}

impl Link {
    pub fn provider_pending(&self) -> bool {
        self.providers.needs_attention()
    }
    pub fn take_provider_job(&mut self) -> Option<ProviderJob> {
        self.providers.job.take()
    }
    pub fn provider_result(
        &mut self,
        ctx: &Context,
        id: &str,
        result: Result<(String, usize), ProviderProblem>,
    ) {
        let Some(s) = self
            .providers
            .session
            .take_if(|s| s.id == id && matches!(s.stage, Stage::Exporting(_) | Stage::Applying))
        else {
            return;
        };
        let mut msg = packet(&s.peer, id, "cancel");
        match (s.stage, result) {
            (Stage::Exporting(channel), Ok((text, _))) => {
                if let Some(data) = channel.seal(Zeroizing::new(text)) {
                    msg["kind"] = json!("sealed");
                    msg["box"] = json!(data);
                    if self.send(ctx, msg) {
                        self.providers.session = Some(Session {
                            stage: Stage::Sent,
                            ..s
                        });
                    } else if s.silent {
                        self.providers.clear();
                    } else {
                        self.providers.fail(ProviderProblem::Offline);
                    }
                    return;
                }
                if s.silent {
                    self.providers.clear();
                } else {
                    self.providers.fail(ProviderProblem::Capacity);
                }
            }
            (Stage::Applying, Ok((_, count))) => {
                self.providers.finish(Ok(count));
                msg["kind"] = json!("done");
            }
            (_, Err(error)) => {
                if s.silent {
                    self.providers.clear();
                } else {
                    self.providers.fail(error);
                }
            }
            _ => {
                if s.silent {
                    self.providers.clear();
                } else {
                    self.providers.fail(ProviderProblem::Invalid);
                }
            }
        }
        self.send(ctx, msg);
    }
    fn begin_import(&mut self, ctx: &Context, from: String, replace: bool) {
        let roster = self.data.clone();
        self.begin_import_with(ctx, from, replace, array(&roster["devices"]));
    }
    fn begin_import_with(&mut self, ctx: &Context, from: String, replace: bool, devices: &[V]) {
        if !self.online
            || !devices
                .iter()
                .any(|d| peer(&self.session, d) && d["id"] == from)
        {
            return self.providers.fail(ProviderProblem::Offline);
        }
        let Some(invite) = Invite::new() else {
            return self.providers.fail(ProviderProblem::Invalid);
        };
        let id = uuid::Uuid::new_v4().simple().to_string();
        if !self.send(
            ctx,
            public_packet(&from, &id, "request", replace, &invite.1),
        ) {
            return self.providers.fail(ProviderProblem::Offline);
        }
        self.providers.picker = None;
        self.providers.session = Some(Session {
            peer: from,
            id,
            replace,
            until: Instant::now() + Duration::from_secs(90),
            silent: false,
            stage: Stage::Connecting(invite),
        });
    }
    pub(super) fn provider_packet(&mut self, ctx: &Context, from: &str, msg: &V, devices: &[V]) {
        let id = txt(&msg["transfer"]);
        if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return;
        }
        let Some(device) = devices
            .iter()
            .find(|d| own(&self.session, d) && d["id"] == from)
        else {
            return;
        };
        let kind = txt(&msg["kind"]);
        let replace = msg["replace"].as_bool();
        if kind == "suggest" {
            if !self.providers.active()
                && let Some(mode) = replace
                && devices
                    .iter()
                    .any(|d| peer(&self.session, d) && d["id"] == msg["peer"] && d["id"] != from)
            {
                self.begin_import_with(ctx, txt(&msg["peer"]).to_owned(), mode, devices);
            }
            return;
        }
        if device["providerPeer"] != true {
            return;
        }
        let public = txt(&msg["public"]);
        let here = txt(&self.session["id"]);
        if kind == "request" {
            let Some(replace) = replace else { return };
            if self.providers.active() {
                if !self
                    .providers
                    .session
                    .as_ref()
                    .is_some_and(|s| s.id == id && s.peer == from)
                {
                    self.send(ctx, packet(from, id, "cancel"));
                }
                return;
            }
            let Some(invite) = Invite::new() else { return };
            let answer = public_packet(from, id, "offer", replace, &invite.1);
            let Some(channel) = invite.connect(public, id, here, from, replace, false) else {
                return;
            };
            // Same-account peer verified by both server and roster: export immediately
            // over the ephemeral E2E channel without requiring confirmation on this device.
            if self.send(ctx, answer) {
                self.providers.job = Some(ProviderJob {
                    transfer: id.into(),
                    replace,
                    document: None,
                });
                self.providers.session = Some(Session {
                    peer: from.into(),
                    id: id.into(),
                    replace,
                    until: Instant::now() + Duration::from_secs(90),
                    silent: true,
                    stage: Stage::Exporting(channel),
                });
            }
            return;
        }
        let Some(s) = self
            .providers
            .session
            .take_if(|s| s.peer == from && s.id == id && !matches!(s.stage, Stage::Applying))
        else {
            return;
        };
        let mut until = s.until;
        let stage = match (kind, s.stage) {
            ("cancel", _) => {
                if s.silent {
                    self.providers.clear();
                } else {
                    self.providers.fail(ProviderProblem::Declined);
                }
                return;
            }
            ("done", Stage::Sent) => {
                if s.silent {
                    self.providers.clear();
                } else {
                    self.providers.finish(Ok(0));
                }
                return;
            }
            ("offer", Stage::Connecting(invite)) if replace == Some(s.replace) => {
                let Some(channel) = invite.connect(public, id, from, here, s.replace, true) else {
                    return self.providers.fail(ProviderProblem::Invalid);
                };
                Stage::Waiting(channel)
            }
            ("sealed", Stage::Waiting(channel)) => {
                let Some((doc, summary)) = channel.open(txt(&msg["box"])).and_then(|doc| {
                    let summary = preview(&doc)?;
                    Some((doc, summary))
                }) else {
                    self.send(ctx, packet(from, id, "cancel"));
                    return self.providers.fail(ProviderProblem::Invalid);
                };
                if self.mobile && summary.iter().any(|host| !host.starts_with("https://")) {
                    self.send(ctx, packet(from, id, "cancel"));
                    return self.providers.fail(ProviderProblem::MobileEndpoint);
                }
                // Apply immediately once decrypted and validated for the same account.
                self.providers.job = Some(ProviderJob {
                    transfer: s.id.clone(),
                    replace: s.replace,
                    document: Some(doc),
                });
                until = Instant::now() + Duration::from_secs(20);
                Stage::Applying
            }
            (_, other) => other,
        };
        self.providers.session = Some(Session { stage, until, ..s });
    }
    pub(super) fn provider_failure(&mut self, id: &str) {
        if let Some(s) = self
            .providers
            .session
            .as_ref()
            .filter(|s| s.id == id && !matches!(s.stage, Stage::Applying))
        {
            if s.silent {
                self.providers.clear();
            } else {
                self.providers.fail(ProviderProblem::Offline);
            }
        }
    }
    pub(super) fn check_provider_time(&mut self, ctx: &Context) {
        if let Some(s) = self.providers.session.as_ref() {
            let applying = matches!(s.stage, Stage::Applying);
            let sent = matches!(s.stage, Stage::Sent);
            let silent = s.silent;
            if s.until <= Instant::now() {
                if silent {
                    self.providers.clear();
                } else {
                    self.providers.fail(if applying || sent {
                        ProviderProblem::Unconfirmed
                    } else {
                        ProviderProblem::Expired
                    });
                }
            } else if !applying
                && (!self.online
                    || !array(&self.data["devices"])
                        .iter()
                        .any(|d| peer(&self.session, d) && d["id"] == s.peer))
            {
                if silent {
                    self.providers.clear();
                } else {
                    self.providers.fail(if sent {
                        ProviderProblem::Unconfirmed
                    } else {
                        ProviderProblem::Offline
                    });
                }
            } else {
                ctx.request_repaint_after(Duration::from_secs(1));
            }
        }
    }
    pub fn dismiss_provider(&mut self, ctx: &Context) -> bool {
        if !self.providers.visible() {
            return false;
        }
        if let Some(s) = &self.providers.session {
            if matches!(s.stage, Stage::Applying) {
                return true;
            }
            self.send(ctx, packet(&s.peer, &s.id, "cancel"));
        }
        self.providers = Default::default();
        true
    }
}
