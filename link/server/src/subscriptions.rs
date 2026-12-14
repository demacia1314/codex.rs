//! An independent view belongs to a single live source device and consent.
//! Never store private snapshots in the main view or forward their envelope.
use super::*;

#[cfg(test)]
mod tests;

pub(super) const MAX_VIEW_BYTES: usize = 512 * 1024;
const MAX_VIEWERS: usize = 4;
const CHANGED: Fail = (
    StatusCode::CONFLICT,
    "Session changed. Refresh and try again",
);

pub(super) struct Viewer {
    pin: String,
    consent: String,
    announced: bool,
    awaiting: bool,
    snapshot: Option<V>,
    pub(super) inbox: attachments::Inbox,
}

impl Viewer {
    pub(super) fn awaiting_publish(&self) -> bool {
        self.awaiting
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

/// Return true only for actual selection changes. Repeated long polls on an
/// unchanged selection (including a full target) must not wake each other.
pub(super) fn bind(h: &mut Hub, me: &Identity, target: &str, pin: &str, control: bool) -> bool {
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
    if h.live[target]
        .watchers
        .get(&me.id)
        .is_some_and(|v| v.pin == pin && v.consent == consent)
    {
        return false;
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
    peer.watchers.insert(
        me.id.clone(),
        Viewer {
            pin: pin.to_owned(),
            consent,
            announced: false,
            awaiting: true,
            snapshot: None,
            inbox: Default::default(),
        },
    );
    h.live
        .get_mut(&me.id)
        .expect("sync created source")
        .watching = Some(target.to_owned());
    true
}

pub(super) fn watchers(live: &mut Live) -> Vec<V> {
    live.watchers
        .iter_mut()
        .map(|(id, v)| {
            v.announced = true;
            json!({"id":id, "pin":v.pin})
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
    if live.view["independent"] != true {
        live.watchers.clear();
        live.pending.retain(|p| p.pin.is_empty());
        return Ok(());
    }
    for (source, watcher) in &mut live.watchers {
        // Do not accept a pre-existing snapshot on a new consent before the
        // host has even received the current watchers list.
        if !watcher.announced {
            continue;
        }
        watcher.awaiting = false;
        let envelope = &private[source];
        watcher.snapshot = if envelope["pin"] == watcher.pin && envelope["view"].is_object() {
            let mut v = envelope["view"].clone();
            strip_private(&mut v);
            Some(v)
        } else {
            None
        };
    }
    Ok(())
}

pub(super) fn snapshot(peer: &Live, source: &str, pin: &str) -> V {
    if pin.is_empty() {
        return peer.view.clone();
    }
    let viewer = peer.watchers.get(source).filter(|v| v.pin == pin);
    if let Some(v) = viewer.and_then(|v| v.snapshot.as_ref()) {
        return v.clone();
    }
    let mut v = json!({"independent":true,"threads":peer.view["threads"]});
    v[if viewer.is_some() {
        "loading"
    } else {
        "unavailable"
    }] = V::Bool(true);
    v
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
