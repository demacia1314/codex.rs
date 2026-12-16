//! Borrow an already-loaded document, or read a historical one through the
//! existing worker. No native navigation, focus change or draft migration.
use super::*;
#[cfg(test)]
use std::time::Duration;

// Track the worker RPC, not just delivery to the relay. A thread/start or
// resume succeeds before the engine has accepted its first turn.
pub(crate) struct LinkReceipt {
    pin: String,
    key: &'static str,
    id: String,
    request: Option<u64>,
    accepted: bool,
    target: Option<String>,
    early: Option<String>,
    expected_turn: Option<String>,
}

fn receipt_key(action: &Value) -> (&'static str, &Value) {
    if action["kind"] == "fork" {
        ("forkAck", &action["forkId"])
    } else if action["attachment"].is_object() {
        ("uploadAck", &action["attachment"]["id"])
    } else {
        ("messageAck", &action["messageId"])
    }
}

impl Chat {
    pub(crate) fn record_link_result(&mut self, envelope: &Value, sent: bool) {
        let action = &envelope["action"];
        if !matches!(action["kind"].as_str(), Some("message" | "fork")) {
            return;
        }
        let (key, id) = receipt_key(action);
        if let (Some(device), Some(pin), Some(id)) = (
            envelope["source"].as_str(),
            envelope["pin"].as_str(),
            id.as_str(),
        ) && !pin.is_empty()
            && !id.is_empty()
            && id.len() <= 64
        {
            // A redelivered command must not replace an in-flight (or already
            // confirmed) receipt with an immediate refusal.
            if !self.can_link_command(device, pin, action) {
                return;
            }
            self.link_receipts.insert(
                device.to_owned(),
                LinkReceipt {
                    pin: pin.to_owned(),
                    key,
                    id: id.to_owned(),
                    request: sent.then_some(self.serial),
                    accepted: false,
                    target: None,
                    expected_turn: action["turn"]
                        .as_str()
                        .filter(|_| action["steer"] == true)
                        .map(str::to_owned),
                    early: envelope["receipt"]
                        .as_str()
                        .filter(|s| {
                            !s.is_empty()
                                && s.len() <= 128
                                && action["steer"] == true
                                && !pin.starts_with("draft-")
                        })
                        .map(str::to_owned),
                },
            );
        }
    }

    pub(crate) fn finish_link_request(&mut self, id: u64, method: &str, ok: bool) {
        if let Some(receipt) = self
            .link_receipts
            .values_mut()
            .find(|r| r.request == Some(id))
        {
            if ok
                && self.serial > id
                && matches!(
                    (method, self.pending.get(&self.serial).copied()),
                    ("thread/start" | "thread/resume", Some("turn/start"))
                        | ("thread/unsubscribe", Some("thread/resume"))
                )
            {
                receipt.request = Some(self.serial);
            } else {
                receipt.request = None;
                self.link_ready = true;
                if receipt.key == "forkAck" {
                    // Failed validation leaves the temporary document empty.
                    receipt.accepted = ok
                        && method == "thread/fork"
                        && !self.active.id.is_empty()
                        && self.active.id != receipt.pin;
                    if receipt.accepted {
                        receipt.target = Some(self.active.id.clone());
                    }
                    return;
                }
                receipt.accepted =
                    ok && matches!(method, "turn/start" | "turn/steer" | "thread/queue/add");
            }
        }
    }

    pub(crate) fn can_link_command(&self, source: &str, pin: &str, action: &Value) -> bool {
        if !matches!(action["kind"].as_str(), Some("message" | "fork")) {
            return true;
        }
        let (key, id) = receipt_key(action);
        !self
            .link_receipts
            .get(source)
            .is_some_and(|r| r.pin == pin && (r.request.is_some() || (r.key == key && id == &r.id)))
    }

    pub(crate) fn mismatched_link_steer(&self, id: u64, result: &Value) -> bool {
        self.link_receipts.values().any(|r| {
            r.request == Some(id)
                && r.expected_turn
                    .as_ref()
                    .is_some_and(|turn| result["turnId"].as_str() != Some(turn.as_str()))
        })
    }

    pub(crate) fn start_link_fork(
        &mut self,
        device: &str,
        id: &str,
        after: Option<&str>,
        before: Option<&str>,
    ) -> bool {
        if !self.can_branch()
            || device.is_empty()
            || id.is_empty()
            || id.len() > 64
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            || self
                .link_forks
                .iter()
                .any(|(d, key)| d == device && key == id)
            || self
                .background
                .iter()
                .filter(|s| s.branch.is_some())
                .count()
                >= 4
        {
            return false;
        }
        let Some(spec) = self.branch_spec(&self.active.id, after, before) else {
            return false;
        };
        // Route just the fork RPC to a fresh document. No foreground swap,
        // no implicit submit, no copy of a developer's draft or permission.
        let params = spec.params(self);
        self.rpc("thread/fork", params);
        let Some(method) = self.pending.remove(&self.serial) else {
            return false;
        };
        let mut new = Session::empty();
        new.active.cwd.clone_from(&self.active.cwd);
        new.branch = Some(spec);
        new.busy = true;
        new.link_origin = format!("{device}/fork-{id}");
        new.pending.insert(self.serial, method);
        self.background.push(new);
        if self.link_forks.len() >= 128 {
            self.link_forks.pop_front();
        }
        self.link_forks.push_back((device.into(), id.into()));
        true
    }

    pub(crate) fn take_steer_receipts(&mut self) -> Vec<Value> {
        self.link_receipts
            .values_mut()
            .filter(|r| r.request.is_none())
            .filter_map(|r| {
                let receipt = r.early.take()?;
                Some(json!({"receipt":receipt,"accepted":r.accepted}))
            })
            .collect()
    }

    pub(crate) fn attach_link_receipt(&self, device: &str, pin: &str, view: &mut Value) {
        if let Some(r) = self.link_receipts.get(device)
            && r.request.is_none()
            && r.pin == pin
        {
            view[r.key] = json!({"id":r.id, "accepted":r.accepted});
            if let Some(target) = &r.target {
                view[r.key]["thread"] = json!(target);
            }
        }
    }
}

// Only a Link placeholder can expire. Remove just the matching request, so a
// delayed response cannot replace a more recent read or finish a running turn.
fn expire_read(
    ctx: &Context,
    read: &mut Option<(u64, Instant)>,
    requests: &mut HashMap<u64, &'static str>,
    busy: &mut bool,
) -> Option<u64> {
    let (id, start) = (*read)?;
    let left = READ_TIMEOUT.saturating_sub(start.elapsed());
    if !left.is_zero() {
        ctx.request_repaint_after(left);
        return None;
    }
    if requests.get(&id) == Some(&"thread/read") {
        requests.remove(&id);
        *busy = false;
    }
    *read = None;
    Some(id)
}

fn matches_pin(id: &str, owner: &str, device: &str, pin: &str) -> bool {
    if pin.starts_with("draft-") {
        owner.strip_prefix(device).and_then(|v| v.strip_prefix('/')) == Some(pin)
    } else {
        !id.is_empty() && id == pin
    }
}

impl Chat {
    pub(super) fn poll_link_reads(&mut self, ctx: &Context) {
        if self.link_loading && self.turn.is_empty() {
            expire_read(ctx, &mut self.link_read, &mut self.pending, &mut self.busy);
        }
        let mut failed = None;
        for doc in &mut self.background {
            if doc.link_loading
                && doc.turn.is_empty()
                && let Some(id) =
                    expire_read(ctx, &mut doc.link_read, &mut doc.pending, &mut doc.busy)
                && let Some((_, thread)) = self.loading.take_if(|(request, _)| *request == id)
            {
                failed = Some(thread);
            }
        }
        if let Some(thread) = failed {
            self.read_failed(thread, &Value::Null);
        }
    }

    pub(crate) fn pin_link_documents(&mut self, watchers: &[Value]) {
        let previous = std::mem::take(&mut self.link_lifetimes);
        self.link_lifetimes = watchers
            .iter()
            .take(4)
            .filter_map(|w| {
                let epoch = w["lifetime"].as_str()?;
                (w["owner"] == true
                    && epoch.len() == 32
                    && epoch.bytes().all(|b| b.is_ascii_hexdigit()))
                .then_some((w["id"].as_str()?.to_owned(), epoch.to_owned()))
            })
            .collect();
        self.link_deletions.retain(|dev, _| {
            self.link_lifetimes.contains_key(dev)
                && previous.get(dev) == self.link_lifetimes.get(dev)
        });
        // Revoke the old document before servicing a freshly opened client.
        let mut expired = Vec::new();
        for doc in &mut self.background {
            if doc.temporary && !doc.link_origin.is_empty() {
                let owner = doc.link_origin.split_once('/').map(|v| v.0).unwrap_or("");
                if self
                    .link_lifetimes
                    .get(owner)
                    .is_none_or(|epoch| !doc.active.draft_key.starts_with(epoch))
                {
                    expired.push((
                        doc.active.draft_key.clone(),
                        doc.active.id.clone(),
                        doc.turn.clone(),
                        doc.busy,
                    ));
                }
            }
        }
        for (key, id, turn, busy) in expired {
            if !busy {
                self.close_temporary(&key);
            } else if !id.is_empty()
                && !turn.is_empty()
                && !self.waiting("turn/interrupt")
                && let Some(doc) = self.background.iter_mut().find(|d| {
                    d.active.draft_key == key && !d.pending.values().any(|m| *m == "turn/interrupt")
                })
            {
                self.serial += 1;
                doc.pending.insert(self.serial, "turn/interrupt");
                self.engine.send(json!({"id":self.serial,"method":"turn/interrupt","params":{"threadId":id,"turnId":turn}}));
            }
        }
        let watching = |device: &String, pin: &String| {
            watchers
                .iter()
                .take(4)
                .any(|w| w["id"] == device.as_str() && w["pin"] == pin.as_str())
        };
        self.link_receipts
            .retain(|device, r| watching(device, &r.pin));
        self.link_refreshes
            .retain(|device, (pin, _)| watching(device, pin));
        let held = |id: &str, key: &str| {
            watchers.iter().take(4).any(|w|
            matches!((w["id"].as_str(),w["pin"].as_str()),(Some(d),Some(p)) if matches_pin(id,key,d,p)))
        };
        self.link_hold = held(&self.active.id, &self.link_origin);
        for doc in &mut self.background {
            doc.link_hold = held(&doc.active.id, &doc.link_origin);
            if doc.link_hold {
                doc.cached = false;
            }
        }
        for watcher in watchers.iter().take(4) {
            if let (Some(device), Some(pin), Some(refresh)) = (
                watcher["id"].as_str(),
                watcher["pin"].as_str(),
                watcher["refreshId"].as_u64(),
            ) && self.ready
                && !self
                    .link_refreshes
                    .get(device)
                    .is_some_and(|(p, id)| p == pin && *id == refresh)
            {
                self.link_refreshes
                    .insert(device.into(), (pin.into(), refresh));
                self.with_link_document(device, pin, false, |c| {
                    if c.link_loading && !c.busy && c.turn.is_empty() && c.link_read.is_none() {
                        c.reload_current();
                    }
                });
            }
        }
        // Unsubmitted mobile drafts live on the viewing device. The host
        // only needs the associated project while that draft is selected.
        self.background.retain(|s| {
            s.temporary
                || s.link_hold
                || s.busy
                || !s.pending.is_empty()
                || !s.approvals.is_empty()
                || !s.link_loading && (s.link_origin.is_empty() || !s.active.id.is_empty())
        });
    }

    pub(crate) fn with_link_document<R>(
        &mut self,
        device: &str,
        pin: &str,
        load: bool,
        run: impl FnOnce(&mut Chat) -> R,
    ) -> Option<R> {
        self.with_link_project(device, pin, load, None, run)
    }

    pub(crate) fn with_link_project<R>(
        &mut self,
        device: &str,
        pin: &str,
        load: bool,
        project: Option<&str>,
        run: impl FnOnce(&mut Chat) -> R,
    ) -> Option<R> {
        if device.is_empty() || pin.is_empty() || !self.ready || self.managing(pin) {
            return None;
        }
        if matches_pin(&self.active.id, &self.link_origin, device, pin) {
            return (!self.temporary).then(|| run(self));
        }
        let current = self
            .background
            .iter()
            .position(|doc| matches_pin(&doc.active.id, &doc.link_origin, device, pin));
        let mut read = false;
        let index = if let Some(index) = current {
            index
        } else {
            if !load
                || self.reading_history(pin)
                || self
                    .background
                    .iter()
                    .filter(|s| s.link_loading && s.busy)
                    .count()
                    >= 4
            {
                return None;
            }
            let mut doc = Session::empty();
            doc.link_hold = true;
            if pin.starts_with("draft-") {
                // A project reference must have been resolved against the host's
                // saved settings by the authenticated controller view.
                let parent = pin.split_once('_').map_or("", |(_, tail)| tail);
                let cwd = if parent.starts_with("p-") {
                    project?.to_owned()
                } else if parent.is_empty() || parent == self.active.id {
                    self.active.cwd.clone()
                } else {
                    self.history
                        .iter()
                        .take(24)
                        .chain(
                            self.background
                                .iter()
                                .filter(|s| {
                                    !s.temporary
                                        || s.link_origin
                                            .starts_with(&format!("{device}/draft-temp-"))
                                })
                                .map(|s| &s.active),
                        )
                        .find(|t| t.id == parent)?
                        .cwd
                        .clone()
                };
                if cwd.is_empty() {
                    return None;
                }
                doc.active = Thread {
                    cwd,
                    title: crate::i18n::text("新对话").into(),
                    ..Default::default()
                };
                if pin.starts_with("draft-temp-") {
                    let epoch = self.link_lifetimes.get(device)?;
                    doc.temporary = true;
                    doc.media_root = tempfile::Builder::new()
                        .prefix("codex-chat-")
                        .tempdir()
                        .ok();
                    doc.active.ephemeral = true;
                    doc.active.draft_key = format!("{epoch}-{}", uuid::Uuid::new_v4());
                    doc.active.title = if crate::i18n::english() {
                        "Temporary chat"
                    } else {
                        "临时对话"
                    }
                    .into();
                }
                doc.model = self.model.clone();
                doc.pool = self.pool;
                doc.effort = self.effort.clone();
                doc.tier = self.tier.clone();
                doc.link_origin = format!("{device}/{pin}");
            } else {
                doc.active = self.history.iter().take(24).find(|t| t.id == pin)?.clone();
                doc.pool = doc.active.provider == POOL;
                doc.busy = true;
                doc.link_loading = true;
                read = true;
            }
            doc.access = self.access_for(&doc.active.cwd);
            self.background.push(doc);
            self.background.len() - 1
        };
        let selected = &self.background[index];
        if selected.temporary
            && (!selected
                .link_origin
                .starts_with(&format!("{device}/draft-temp-"))
                || self
                    .link_lifetimes
                    .get(device)
                    .is_none_or(|epoch| !selected.active.draft_key.starts_with(epoch)))
        {
            return None;
        }
        let mut doc = self.background.swap_remove(index);
        let loading = self.loading.take();
        doc.exchange(self);
        // A pinned cached conversation can have its local draft parked
        // separately. Restore it before checking whether a remote send is safe.
        if !self.link_loading {
            self.restore_input();
        }
        if read {
            self.reload_current();
        }
        let answer = run(self);
        doc.exchange(self);
        self.loading = loading;
        doc.cached = false;
        let last = self.background.len();
        self.background.push(doc);
        self.background.swap(index, last);
        Some(answer)
    }
}

#[tokio::test]
async fn stalled_link_read_retries_once_per_refresh_without_accepting_a_late_reply() {
    let (engine, mut wire) = Engine::test_channel();
    let mut c = Chat::with_engine(engine, &Settings::default());
    c.ready = true;
    c.active.id = "desktop".into();
    c.history.push(Thread {
        id: "pinned".into(),
        cwd: "C:/project".into(),
        ..Default::default()
    });
    let mut watchers = [json!({"id":"phone","pin":"pinned"})];
    c.with_link_document("phone", "pinned", true, |doc| {
        doc.link_read.as_mut().unwrap().1 -= Duration::from_secs(11);
    })
    .unwrap();
    let old = wire.try_recv().unwrap();
    c.poll(&Context::default());
    c.pin_link_documents(&watchers);
    assert!(!c.background[0].busy);
    watchers[0]["refreshId"] = json!(42);
    c.pin_link_documents(&watchers);
    c.pin_link_documents(&watchers);
    let current = wire.try_recv().unwrap();
    assert!(wire.try_recv().is_err());
    assert_ne!(old["id"], current["id"]);
    let ctx = Context::default();
    let reply = |msg: &Value, cwd: &str| json!({"id":msg["id"],"result":{"thread":{"id":"pinned","cwd":cwd,"turns":[]}}});
    c.dispatch_packet(&ctx, reply(&old, "C:/wrong"));
    assert!(c.background[0].link_loading);
    c.dispatch_packet(&ctx, reply(&current, "C:/correct"));
    assert_eq!(c.active.id, "desktop");
    assert!(!c.background[0].link_loading);
    assert_eq!(c.background[0].active.cwd, "C:/correct");
    c.dispatch_packet(&ctx, reply(&old, "C:/wrong"));
    assert_eq!(c.background[0].active.cwd, "C:/correct");
}
