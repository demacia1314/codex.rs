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
}

impl Chat {
    pub(crate) fn record_link_result(&mut self, envelope: &Value, sent: bool) {
        let action = &envelope["action"];
        if action["kind"] != "message" {
            return;
        }
        let (key, id) = if action["attachment"].is_object() {
            ("uploadAck", &action["attachment"]["id"])
        } else {
            ("messageAck", &action["messageId"])
        };
        if let (Some(device), Some(pin), Some(id)) = (
            envelope["source"].as_str(),
            envelope["pin"].as_str(),
            id.as_str(),
        ) && !pin.is_empty()
            && !id.is_empty()
            && id.len() <= 64
        {
            self.link_receipts.insert(
                device.to_owned(),
                LinkReceipt {
                    pin: pin.to_owned(),
                    key,
                    id: id.to_owned(),
                    request: sent.then_some(self.serial),
                    accepted: false,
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
                && matches!(method, "thread/start" | "thread/resume")
                && self.serial > id
                && self.pending.get(&self.serial) == Some(&"turn/start")
            {
                receipt.request = Some(self.serial);
            } else {
                receipt.request = None;
                receipt.accepted =
                    ok && matches!(method, "turn/start" | "turn/steer" | "thread/queue/add");
            }
        }
    }

    pub(crate) fn attach_link_receipt(&self, device: &str, pin: &str, view: &mut Value) {
        if let Some(r) = self.link_receipts.get(device)
            && r.request.is_none()
            && r.pin == pin
        {
            view[r.key] = json!({"id":r.id, "accepted":r.accepted});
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
            s.link_hold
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
                // The client can name a parent thread, never a directory.
                let parent = pin.split_once('_').map_or("", |(_, tail)| tail);
                let cwd = if parent.is_empty() || parent == self.active.id {
                    self.active.cwd.clone()
                } else {
                    self.history
                        .iter()
                        .take(24)
                        .chain(self.background.iter().map(|s| &s.active))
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
        if self.background[index].temporary {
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
