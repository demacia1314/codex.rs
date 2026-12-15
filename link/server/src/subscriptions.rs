//! An independent view belongs to a single live source device and consent.
//! Never store private snapshots in the main view or forward their envelope.
use super::*;

#[cfg(test)]
mod tests;

pub(super) const MAX_VIEW_BYTES: usize = 512 * 1024;
const MAX_VIEWERS: usize = 4;
const REFRESH_INTERVAL: Duration = Duration::from_secs(4);
// Two 14-second long polls must suffice to leave an unresponsive selection.
const LOAD_TIMEOUT: Duration = Duration::from_secs(25);
const CHANGED: Fail = (
    StatusCode::CONFLICT,
    "Session changed. Refresh and try again",
);

pub(super) struct Viewer {
    lifetime: String,
    pin: String,
    consent: String,
    announced: bool,
    waiting_since: Option<Instant>,
    last_reminder: Option<Instant>,
    refresh: Option<Refresh>,
    snapshot: Option<V>,
    delivery: Option<Delivery>,
    recent_steers: VecDeque<SteerKey>,
    pub(super) inbox: attachments::Inbox,
}

// A steer can be accepted while an older, large transcript is still
// uploading. Bind its tiny out-of-band result to the relay's random receipt,
// the original controller, the exact subscription and the current consent.
// The host cannot choose a different destination or send arbitrary payloads.
struct Delivery {
    receipt: String,
    key: &'static str,
    id: String,
    accepted: Option<bool>,
}

// Keep bounded identities, never copies of the text or file. This state
// belongs to the exact watcher, pin and grant and goes away on unsubscribe.
pub(super) struct SteerKey {
    file: bool,
    id: String,
    digest: [u8; 32],
}

pub(super) fn steer_key(action: &V) -> Option<SteerKey> {
    if action["kind"] != "message" || action["steer"] != true {
        return None;
    }
    let file = action["attachment"].is_object();
    let id = if file {
        &action["attachment"]["id"]
    } else {
        &action["messageId"]
    };
    let id = id.as_str().filter(|s| !s.is_empty() && s.len() <= 64)?;
    Some(SteerKey {
        file,
        id: id.into(),
        digest: Sha256::digest(action.to_string().as_bytes()).into(),
    })
}

impl Viewer {
    pub(super) fn replay(&self, key: &SteerKey) -> Result<bool> {
        match self
            .recent_steers
            .iter()
            .find(|s| s.file == key.file && s.id == key.id)
        {
            Some(s) if s.digest != key.digest => Err(CHANGED),
            Some(_) => Ok(true),
            None => Ok(false),
        }
    }

    pub(super) fn remember(&mut self, key: SteerKey) {
        if self.recent_steers.len() >= 32 {
            self.recent_steers.pop_front();
        }
        self.recent_steers.push_back(key);
    }
}

pub(super) fn expect_steer(watchers: &mut BTreeMap<String, Viewer>, p: &Pending) {
    if p.action["kind"] != "message" || p.action["steer"] != true || p.pin.starts_with("draft-") {
        return;
    }
    let Some(v) = watchers.get_mut(&p.source) else {
        return;
    };
    if v.delivery.as_ref().is_some_and(|d| d.receipt == p.receipt) {
        return;
    }
    let (key, id) = if p.action["attachment"].is_object() {
        ("uploadAck", &p.action["attachment"]["id"])
    } else {
        ("messageAck", &p.action["messageId"])
    };
    if let Some(id) = id.as_str().filter(|s| !s.is_empty() && s.len() <= 64) {
        v.delivery = Some(Delivery {
            receipt: p.receipt.clone(),
            key,
            id: id.into(),
            accepted: None,
        });
    }
}

pub(super) fn record_deliveries(host: &mut Live, b: &V) -> bool {
    let Some(items) = b["deliveries"].as_array() else {
        return false;
    };
    let mut changed = false;
    for item in items.iter().take(8) {
        if let Some(accepted) = item["accepted"].as_bool()
            && let Some(d) = host
                .watchers
                .values_mut()
                .filter_map(|v| v.delivery.as_mut())
                .find(|d| d.accepted.is_none() && item["receipt"] == d.receipt)
        {
            d.accepted = Some(accepted);
            changed = true;
        }
    }
    changed
}

pub(super) fn delivery(host: &Live, source: &str, pin: &str) -> Option<V> {
    let d = host
        .watchers
        .get(source)
        .filter(|v| !pin.is_empty() && v.pin == pin)?
        .delivery
        .as_ref()?;
    Some(json!({(d.key):{"id":d.id,"accepted":d.accepted?}}))
}

struct Refresh {
    id: u64,
    at: Instant,
    require_echo: bool,
}

impl Viewer {
    fn timed_out(&self) -> bool {
        self.waiting_since
            .is_some_and(|start| start.elapsed() >= LOAD_TIMEOUT)
    }

    pub(super) fn awaiting_publish(&self) -> bool {
        self.snapshot.is_none()
            && !self.timed_out()
            && self
                .last_reminder
                .is_none_or(|at| at.elapsed() >= REFRESH_INTERVAL)
    }

    // Keep pending actions, receipt identities and attachment cursors intact.
    // Replacing the subscription would lose that work and its replay guards.
    fn refresh(&mut self, require_echo: bool) -> bool {
        if self
            .refresh
            .as_ref()
            .is_some_and(|r| r.at.elapsed() < REFRESH_INTERVAL)
        {
            return false;
        }
        let at = Instant::now();
        self.refresh = Some(Refresh {
            id: rand::random::<u64>().max(1),
            at,
            require_echo,
        });
        self.announced = false;
        // Automatic retries before the deadline belong to the same wait.
        // A manual retry after timeout starts a fresh, bounded attempt.
        if self.waiting_since.is_none() || self.timed_out() {
            self.waiting_since = Some(at);
        }
        self.last_reminder = None;
        self.snapshot = None;
        true
    }

    fn accept(&mut self, envelope: &V) {
        let view = &envelope["view"];
        if !self.announced || envelope["pin"] != self.pin || !view.is_object() {
            return;
        }
        // The client cannot display a mismatched thread. A new draft is the
        // one exception: its first accepted turn assigns a real thread ID.
        let expects_thread =
            view["independent"] == true && view["loading"] != true && view["unavailable"] != true;
        if !self.pin.starts_with("draft-")
            && (expects_thread || view.get("thread").is_some())
            && view["thread"] != self.pin
        {
            return;
        }
        // A publish already in flight can arrive after the host has polled
        // for a refresh. Older hosts never advertised or echoed refresh IDs.
        if let Some(id) = envelope.get("refreshId").filter(|id| !id.is_null()) {
            if self.refresh.as_ref().is_none_or(|r| *id != r.id) {
                return;
            }
        } else if self.refresh.as_ref().is_some_and(|r| r.require_echo) {
            return;
        }
        let mut view = view.clone();
        strip_private(&mut view);
        if view["loading"] == true {
            // Unrelated updates and repeated loading frames cannot reset the deadline.
            self.waiting_since.get_or_insert_with(Instant::now);
        } else {
            self.waiting_since = None;
        }
        self.snapshot = Some(view);
    }
}

pub(super) fn pin(body: &V) -> Result<&str> {
    match body.get("pin") {
        None => Ok(""),
        Some(V::String(s))
            if s.len() <= 96
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')) =>
        {
            Ok(s)
        }
        _ => Err(BAD),
    }
}

// A single source may watch one target. Only the target holds its private
// data, so revocation and unpinning also discard the snapshot and commands.
fn detach(h: &mut Hub, source: &str) -> bool {
    let Some(target) = h.live.get_mut(source).and_then(|s| s.watching.take()) else {
        return false;
    };
    if let Some(peer) = h.live.get_mut(&target) {
        peer.watchers.remove(source);
        peer.pending.retain(|p| p.source != source);
    }
    true
}

pub(super) fn reconnect(h: &mut Hub, id: &str) {
    detach(h, id);
    let live = h.live.entry(id.to_owned()).or_default();
    *live = Live {
        seen: now(),
        poll: live.poll,
        ..Live::default()
    };
}

// Use the same cached, fail-closed check for every pending action and watcher.
// Empty consent is reserved for two devices of the same account.
pub(super) fn controller(
    db: &Connection,
    source: &str,
    target: &str,
    consent: &str,
) -> Option<String> {
    db.prepare_cached(
        "SELECT s.owner FROM devices s JOIN users a ON a.name=s.owner
            JOIN devices d ON d.id=?2 JOIN users b ON b.name=d.owner
         WHERE s.id=?1 AND s.id!=d.id AND a.disabled=0 AND b.disabled=0
           AND s.expires>unixepoch() AND d.expires>unixepoch()
           AND ((s.owner=d.owner AND ?3='') OR (s.owner!=d.owner AND ?3!='' AND EXISTS (
                SELECT 1 FROM connections c JOIN grants g ON g.device=c.dst AND g.friend=s.owner
                WHERE c.src=s.id AND c.dst=d.id AND c.allowed=1 AND c.until>unixepoch()
                  AND c.request=?3 AND g.level=2)))",
    )
    .ok()?
    .query_row(params![source, target, consent], |r| r.get(0))
    .ok()
}

pub(super) fn inbox<'a>(
    db: &Connection,
    live: &'a mut HashMap<String, Live>,
    source: &str,
    target: &str,
    pin: &str,
) -> Result<&'a mut attachments::Inbox> {
    let cutoff = now() - 40;
    if pin.is_empty()
        || !live
            .get(source)
            .is_some_and(|s| s.seen > cutoff && s.watching.as_deref() == Some(target))
    {
        return Err(DENY);
    }
    let viewer = live
        .get_mut(target)
        .filter(|t| t.seen > cutoff && t.view["independent"] == true)
        .and_then(|t| t.watchers.get_mut(source))
        .filter(|w| w.pin == pin && controller(db, source, target, &w.consent).is_some())
        .ok_or(DENY)?;
    Ok(&mut viewer.inbox)
}

/// Bound work by the target's four subscriptions, independent of the total
/// number of devices in the relay. Re-check both devices, grant and the
/// original connection request on reads, publication and command delivery.
pub(super) fn prune(h: &mut Hub, target: &str) {
    let Some(peer) = h.live.get(target) else {
        return;
    };
    if peer.watchers.is_empty() {
        return;
    }
    let cutoff = now() - 40;
    let valid = |source: &str, entry: &Viewer| -> bool {
        if peer.seen <= cutoff
            || !h
                .live
                .get(source)
                .is_some_and(|s| s.seen > cutoff && s.watching.as_deref() == Some(target))
        {
            return false;
        }
        controller(&h.db, source, target, &entry.consent).is_some()
    };
    let expired: Vec<_> = peer
        .watchers
        .iter()
        .filter(|(id, entry)| !valid(id, entry))
        .map(|(id, _)| id.clone())
        .collect();
    for source in expired {
        if let Some(s) = h.live.get_mut(&source)
            && s.watching.as_deref() == Some(target)
        {
            s.watching = None;
        }
        if let Some(peer) = h.live.get_mut(target) {
            peer.watchers.remove(&source);
            peer.pending.retain(|p| p.source != source);
        }
    }
}

/// Wake hosts only for selection changes and admitted refreshes. Repeated
/// polls on an unchanged selection (including a full target) stay quiet.
pub(super) fn bind(
    h: &mut Hub,
    me: &Identity,
    target: &str,
    pin: &str,
    control: bool,
    refresh: bool,
    lifetime: &str,
) -> bool {
    if pin.is_empty()
        || !control
        || target == me.id
        || !h
            .live
            .get(target)
            .is_some_and(|p| p.view["independent"] == true)
    {
        return detach(h, &me.id);
    }
    let Some(consent) = connection(&h.db, &me.user, &me.id, target) else {
        return detach(h, &me.id);
    };
    if let Some(peer) = h.live.get_mut(target)
        && let Some(viewer) = peer.watchers.get_mut(&me.id)
        && viewer.lifetime == lifetime
        && viewer.pin == pin
        && viewer.consent == consent
    {
        return refresh && viewer.refresh(peer.view["supportsRefresh"] == true);
    }
    prune(h, target);
    let removed = detach(h, &me.id);
    let Some(peer) = h.live.get_mut(target) else {
        return removed;
    };
    if peer.watchers.len() >= MAX_VIEWERS {
        return removed;
    }
    // A queued, unacknowledged action on the old selection must not arrive
    // on a later one, even after switching A -> B -> A between host polls.
    peer.pending.retain(|p| p.source != me.id);
    let mut viewer = Viewer {
        lifetime: lifetime.into(),
        pin: pin.to_owned(),
        consent,
        announced: false,
        waiting_since: Some(Instant::now()),
        last_reminder: None,
        refresh: None,
        snapshot: None,
        delivery: None,
        recent_steers: VecDeque::new(),
        inbox: Default::default(),
    };
    if refresh {
        viewer.refresh(peer.view["supportsRefresh"] == true);
    }
    peer.watchers.insert(me.id.clone(), viewer);
    h.live
        .get_mut(&me.id)
        .expect("sync created source")
        .watching = Some(target.to_owned());
    true
}

pub(super) fn watchers(live: &mut Live) -> Vec<V> {
    let projects = live.projects["items"].is_array();
    live.watchers
        .iter_mut()
        .map(|(id, v)| {
            // Allow an immediate reminder after a cancelled first response.
            // Repeated malformed snapshots must not start a publish loop.
            if v.announced && v.awaiting_publish() {
                v.last_reminder = Some(Instant::now());
            }
            v.announced = true;
            let mut entry = json!({"id":id, "pin":v.pin});
            if v.consent.is_empty() && !v.lifetime.is_empty() {
                entry["lifetime"] = json!(v.lifetime);
                entry["owner"] = V::Bool(true);
            }
            if projects && v.consent.is_empty() {
                entry["owner"] = V::Bool(true);
            }
            if let Some(refresh) = &v.refresh {
                entry["refreshId"] = json!(refresh.id);
            }
            entry
        })
        .collect()
}

// The private key is reserved even inside a thread entry or private view.
// Remove it on ingestion, never by cloning the whole envelope for each read.
fn strip_private(value: &mut V) {
    match value {
        V::Object(o) => {
            o.remove("private");
            o.remove("watchers");
            o.remove("refreshId");
            o.values_mut().for_each(strip_private);
        }
        V::Array(a) => a.iter_mut().for_each(strip_private),
        _ => {}
    }
}

pub(super) fn publish(h: &mut Hub, me: &Identity, view: &V) -> Result<()> {
    let fields = view.as_object().ok_or(BAD)?;
    if view.to_string().len() > MAX_VIEW_BYTES {
        return Err(BAD);
    }
    prune(h, &me.id);
    let mut public = V::Object(
        fields
            .iter()
            .filter(|(key, _)| *key != "private")
            .map(|(key, v)| (key.clone(), v.clone()))
            .collect(),
    );
    let private = &view["private"];
    strip_private(&mut public);
    h.seq = h.seq.wrapping_add(1);
    let live = h.live.entry(me.id.clone()).or_default();
    live.rev = h.seq;
    live.seen = now();
    live.view = public;
    live.projects = if live.view["independent"] == true
        && private["_projects"]["items"]
            .as_array()
            .is_some_and(|items| items.len() <= 64)
    {
        private["_projects"].clone()
    } else {
        V::Null
    };
    if live.view["independent"] != true {
        live.watchers.clear();
        live.pending.retain(|p| p.pin.is_empty());
        return Ok(());
    }
    for (source, watcher) in &mut live.watchers {
        watcher.accept(&private[source]);
    }
    Ok(())
}

// The timeout is local to a viewer, so it must also be delivered when the
// host's revision is unchanged. Never fall back to another conversation.
pub(super) fn snapshot(peer: &Live, source: &str, pin: &str, changed: bool) -> Option<V> {
    if pin.is_empty() {
        return changed.then(|| peer.view.clone());
    }
    let viewer = peer.watchers.get(source).filter(|v| v.pin == pin);
    if viewer.is_some_and(Viewer::timed_out) {
        return Some(
            json!({"independent":true,"unavailable":true,"timedOut":true,"threads":peer.view["threads"]}),
        );
    }
    if !changed {
        return None;
    }
    if let Some(v) = viewer.and_then(|v| v.snapshot.as_ref()) {
        return Some(v.clone());
    }
    let mut v = json!({"independent":true,"threads":peer.view["threads"]});
    v[if viewer.is_some() {
        "loading"
    } else {
        "unavailable"
    }] = V::Bool(true);
    Some(v)
}

pub(super) fn action_pin(
    h: &Hub,
    me: &Identity,
    target: &str,
    body: &V,
    consent: &str,
) -> Result<String> {
    let bound = h.live.get(target).and_then(|p| p.watchers.get(&me.id));
    if bound.is_some_and(|v| v.consent != consent)
        || (h.live.get(&me.id).and_then(|s| s.watching.as_deref()) == Some(target))
            != bound.is_some()
    {
        return Err(CHANGED);
    }
    let selected = bound.map_or("", |v| &v.pin);
    // New clients echo the expected pin to catch a send racing a new sync.
    // Legacy commands without that field still use the server-side binding.
    if body.get("pin").is_some() && pin(body)? != selected {
        return Err(CHANGED);
    }
    Ok(selected.to_owned())
}

pub(super) fn still_bound(watchers: &BTreeMap<String, Viewer>, p: &Pending) -> bool {
    match watchers.get(&p.source) {
        Some(v) => v.consent == p.consent && v.pin == p.pin,
        None => p.pin.is_empty(),
    }
}

impl Viewer {
    pub(super) fn can_delete(&self, action: &V, id: &str) -> bool {
        !self.lifetime.is_empty()
            && self.consent.is_empty()
            && self.snapshot.as_ref().is_some_and(|view| {
                view["deleteSupported"] == true
                    && view["thread"] == action["thread"]
                    && view["scope"] == action["scope"]
                    && view["threads"]
                        .as_array()
                        .is_some_and(|rows| rows.iter().any(|r| r["id"] == id))
            })
    }
}
