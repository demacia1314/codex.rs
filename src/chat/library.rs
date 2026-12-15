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
    // thread/list is persisted and paginated. A live chat can already have
    // an ID while its first turn is still absent from the history snapshot.
    // Merge at event boundaries so the sidebar and independent Link selector
    // use the same rows without scanning every session on every paint.
    pub(crate) fn index_current(&mut self) {
        if self.temporary || self.link_loading || self.active.id.is_empty() {
            return;
        }
        if let Some(old) = self.history.iter().position(|t| t.id == self.active.id) {
            if old == 0
                && self.history[0].title == self.active.title
                && self.history[0].cwd == self.active.cwd
            {
                return;
            }
            self.history.remove(old);
        }
        self.history.insert(0, self.active.clone());
    }

    pub(super) fn merge_live_history(&mut self) {
        let mut seen = std::collections::HashSet::with_capacity(self.history.len());
        // Pages may overlap after a new turn bumps a conversation in the sort order.
        self.history
            .retain(|t| !t.id.is_empty() && seen.insert(t.id.clone()));
        let mut fresh = Vec::new();
        let mut append = |t: &Thread, since: Instant| {
            if !t.id.is_empty() && seen.insert(t.id.clone()) {
                fresh.push((since, t.clone()));
            }
        };
        if !self.temporary
            && !self.link_loading
            && (self.tracked || !self.turn.is_empty() || !self.approvals.is_empty())
        {
            append(&self.active, self.since);
        }
        for s in &self.background {
            if !s.temporary
                && !s.link_loading
                && (s.tracked || !s.turn.is_empty() || !s.approvals.is_empty())
            {
                append(&s.active, s.since);
            }
        }
        fresh.sort_unstable_by_key(|(started, _)| std::cmp::Reverse(*started));
        self.history.splice(0..0, fresh.into_iter().map(|(_, t)| t));
    }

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
    fn refresh_after_edit(&mut self) {
        // A list requested while forking may arrive after the archive succeeds.
        // Ignore that snapshot and force a fresh first page. Keep the concurrent
        // subagent lookup, which happens to use the same RPC method.
        if self.library.request.is_some() {
            self.invalidate_search();
        }
        self.pending
            .retain(|id, method| *method != "thread/list" || Some(*id) == self.agent_request);
        self.list(false);
    }

    pub(super) fn library_response(&mut self, id: u64, message: &Value) -> bool {
        if self.library.change.as_ref().is_some_and(|c| c.0 == id) {
            let (_, target, method, name) = self.library.change.take().unwrap();
            if !message["error"].is_null() {
                self.error = error_message(&message["error"]);
                return true;
            }
            if method == "thread/name/set" {
                self.rename_title(&target, &name);
            } else {
                if self.loading.as_ref().is_some_and(|(_, t)| t.id == target)
                    || self
                        .navigation_error
                        .as_ref()
                        .is_some_and(|(t, _)| t.id == target)
                {
                    self.cancel_navigation();
                }
                self.history.retain(|t| t.id != target);
                self.library.hits.retain(|h| h.0.id != target);
                self.background.retain(|s| s.active.id != target || s.busy);
                if self.active.id == target && !self.busy {
                    self.queued.clear();
                    self.reset(self.active.cwd.clone());
                }
                if method == "thread/delete" {
                    self.titles.remove(&target);
                    self.recent_drafts.retain(|d| d.thread != target);
                }
                self.library.removed = Some(target);
            }
            self.refresh_after_edit();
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
                self.refresh_after_edit();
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
            let thread = self.titles.thread(item.get("thread").unwrap_or(item));
            if !thread.id.is_empty() && !view.hits.iter().any(|h| h.0.id == thread.id) {
                view.hits.push((thread, text(&item["snippet"])));
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn late_thread_list_cannot_restore_archived_conversation() {
        let (engine, _wire) = Engine::test_channel();
        let mut chat = Chat::with_engine(engine, &Settings::default());
        let ctx = Context::default();
        chat.ready = true;
        chat.history.push(Thread {
            id: "original".into(),
            ..Default::default()
        });
        chat.list(false);
        let stale = chat.serial;
        chat.list_agents(true);
        let agents = chat.serial;
        chat.search_history("", false, false);
        let search = chat.serial;
        chat.change_history("original", "thread/archive", "");
        let archive = chat.serial;
        chat.dispatch_packet(&ctx, json!({"id":archive,"result":{}}));
        let fresh = chat.serial;
        assert!(fresh > archive);
        assert!(chat.pending.contains_key(&agents));
        for id in [stale, search] {
            chat.dispatch_packet(&ctx, json!({"id":id,"result":{"data":[{"id":"original"}]}}));
        }
        assert!(chat.history.is_empty() && chat.library.hits.is_empty());
        chat.dispatch_packet(
            &ctx,
            json!({"id":fresh,"result":{"data":[{"id":"branch"}]}}),
        );
        assert_eq!(chat.history.len(), 1);
        assert_eq!(chat.history[0].id, "branch");
    }
}

#[cfg(test)]
#[tokio::test]
async fn delayed_pages_do_not_hide_live_sessions_or_publish_temporary_chats() {
    let (engine, _wire) = crate::engine::Engine::test_channel();
    let mut chat = Chat::with_engine(engine, &Settings::default());
    chat.ready = true;
    let thread = |id: &str| Thread {
        id: id.into(),
        title: format!("live {id}"),
        cwd: r"\\?\E:\Games\sandbox".into(),
        ..Default::default()
    };
    chat.active = thread("one");
    chat.notify(json!({"method":"turn/started","params":{"threadId":"one","turn":{"id":"t"}}}));
    assert_eq!(chat.history[0].id, "one");
    chat.reset("second".into());
    chat.active = thread("two");
    chat.tracked = true;
    chat.busy = true;
    chat.response(
        "thread/list",
        &json!({"data":[{"id":"older","name":"archive test"}],"nextCursor":"more"}),
    );
    for id in ["one", "two", "older"] {
        assert_eq!(chat.history.iter().filter(|v| v.id == id).count(), 1);
    }
    chat.response(
        "thread/list",
        &json!({"data":[{"id":"two"},{"id":"one"},{"id":"older"},{"id":"more"}]}),
    );
    assert_eq!(chat.history.len(), 4);
    assert_eq!(
        chat.history.iter().find(|t| t.id == "one").unwrap().title,
        "live one"
    );
    chat.temporary = true;
    chat.active = thread("ephemeral");
    chat.background[0].link_loading = true;
    chat.background[0].turn.clear();
    chat.index_current();
    chat.response("thread/list", &json!({"data":[]}));
    assert!(chat.history.is_empty());
}
