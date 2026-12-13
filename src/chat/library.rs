use super::*;

#[derive(Default)]
pub struct Library {
    pub hits: Vec<(Thread, String)>,
    pub cursor: Option<String>,
    pub request: Option<u64>,
    pub restoring: Option<u64>,
    pub query: Option<(String, bool)>,
    pub error: String,
    pub restored: bool,
    pub(super) change: Option<(u64, String, &'static str, String)>,
    pub removed: Option<String>,
}

impl Chat {
    pub fn invalidate_search(&mut self) {
        if let Some(id) = self.library.request.take() {
            // Late responses must not replace the current project list.
            self.pending.remove(&id);
        }
        self.library.query = None;
        self.library.error.clear();
        self.library.hits.clear();
        self.library.cursor = None;
    }

    pub fn search_history(&mut self, term: &str, archived: bool, more: bool) {
        if !self.ready {
            return;
        }
        let term = term.trim();
        let query = (term.to_owned(), archived);
        if more {
            if self.library.query.as_ref() != Some(&query)
                || self.library.cursor.is_none()
                || self.library.request.is_some()
            {
                return;
            }
        } else {
            self.invalidate_search();
            self.library.query = Some(query);
        }
        let mut params = json!({"limit":40, "archived":archived, "cursor":self.library.cursor});
        if term.is_empty() {
            params["modelProviders"] = json!([]);
            params["sortKey"] = json!("updated_at");
            self.rpc("thread/list", params);
        } else {
            params["searchTerm"] = json!(term);
            self.rpc("thread/search", params);
        }
        if self.ready {
            self.library.request = Some(self.serial);
        }
    }

    pub fn restore_archived(&mut self, thread_id: &str) {
        if !self.ready
            || self.library.restoring.is_some()
            || thread_id.is_empty()
            || !self.library.query.as_ref().is_some_and(|q| q.1)
            || !self.library.hits.iter().any(|h| h.0.id == thread_id)
        {
            return;
        }
        self.library.restored = false;
        self.rpc("thread/unarchive", json!({"threadId":thread_id}));
        if self.ready {
            self.library.restoring = Some(self.serial);
        }
    }

    pub fn history_pending(&self) -> bool {
        self.library.change.is_some()
    }
    pub fn managing(&self, id: &str) -> bool {
        self.library.change.as_ref().is_some_and(|c| c.1 == id)
    }
    pub fn change_history(&mut self, id: &str, method: &'static str, name: &str) {
        if !self.ready
            || self.library.change.is_some()
            || id.is_empty()
            || (method != "thread/name/set" && self.running(id))
        {
            return;
        }
        let mut params = json!({"threadId":id});
        if method == "thread/name/set" {
            params["name"] = json!(name);
        }
        self.rpc(method, params);
        if self.ready {
            self.library.change = Some((self.serial, id.to_owned(), method, name.to_owned()));
        }
    }
    pub(super) fn library_response(&mut self, id: u64, message: &Value) -> bool {
        if self.library.change.as_ref().is_some_and(|c| c.0 == id) {
            let (_, target, method, name) = self.library.change.take().unwrap();
            if !message["error"].is_null() {
                self.error = error_message(&message["error"]);
                return true;
            }
            if method == "thread/name/set" {
                for thread in self
                    .history
                    .iter_mut()
                    .chain(self.background.iter_mut().map(|s| &mut s.active))
                    .chain(self.library.hits.iter_mut().map(|h| &mut h.0))
                    .chain(std::iter::once(&mut self.active))
                {
                    if thread.id == target {
                        thread.title.clone_from(&name)
                    }
                }
            } else {
                self.history.retain(|t| t.id != target);
                self.library.hits.retain(|h| h.0.id != target);
                self.background.retain(|s| s.active.id != target || s.busy);
                if self.active.id == target && !self.busy {
                    self.queued.clear();
                    self.reset(self.active.cwd.clone());
                }
                if method == "thread/delete" {
                    self.recent_drafts.retain(|d| d.thread != target);
                }
                self.library.removed = Some(target);
            }
            self.list(false);
            return true;
        }
        let result = &message["result"];
        if self.library.restoring == Some(id) {
            self.library.restoring = None;
            if !message["error"].is_null() {
                self.error = error_message(&message["error"]);
            } else {
                self.library.restored = true;
                self.invalidate_search();
                self.list(false);
            }
            return true;
        }
        let view = &mut self.library;
        if view.request != Some(id) {
            return false;
        }
        view.request = None;
        if !message["error"].is_null() {
            view.error = error_message(&message["error"]);
            return true;
        }
        view.error.clear();
        view.cursor = result["nextCursor"]
            .as_str()
            .filter(|v| !v.is_empty())
            .map(str::to_owned);
        for item in result["data"].as_array().into_iter().flatten() {
            let thread = Thread::from(item.get("thread").unwrap_or(item));
            if !thread.id.is_empty() && !view.hits.iter().any(|h| h.0.id == thread.id) {
                view.hits.push((thread, text(&item["snippet"])));
            }
        }
        true
    }
}
