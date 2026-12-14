//! Borrow an already-loaded document, or read a historical one through the
//! existing worker. No native navigation, focus change or draft migration.
use super::*;

fn matches_pin(id: &str, owner: &str, device: &str, pin: &str) -> bool {
    if pin.starts_with("draft-") {
        owner.strip_prefix(device).and_then(|v| v.strip_prefix('/')) == Some(pin)
    } else {
        !id.is_empty() && id == pin
    }
}

impl Chat {
    pub(crate) fn pin_link_documents(&mut self, watchers: &[Value]) {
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
                || self.history_read.as_ref().is_some_and(|(_, id)| id == pin)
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
            self.rpc("thread/read", json!({"threadId":pin,"includeTurns":true}));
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
