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

    pub(super) fn library_response(&mut self, id: u64, message: &Value) -> bool {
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
