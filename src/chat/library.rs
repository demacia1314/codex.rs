use super::*;

pub(crate) fn thread_tree<'a>(rows: &[&'a Thread]) -> Vec<(&'a Thread, usize)> {
    codex_link::thread_order(rows.iter().map(|t| (t.id.as_str(), t.forked_from.as_str())))
        .into_iter()
        .map(|(i, depth)| (rows[i], depth))
        .collect()
}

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
    pub removed: Vec<(String, bool)>,
    delete_queue: VecDeque<String>,
    pub failures: Vec<String>,
    pub notice: String,
    deleted_count: usize,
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
                && self.history[0].forked_from == self.active.forked_from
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
            || self.library.delete_queue.iter().any(|v| v == id)
    }
    pub fn delete_chats(&mut self, targets: &[Thread]) {
        if !self.ready || self.history_pending() || targets.is_empty() {
            return;
        }
        let mut ids = std::collections::HashSet::new();
        let unique: Vec<_> = targets
            .iter()
            .filter(|t| !t.id.is_empty() && !t.ephemeral && ids.insert(&t.id))
            .collect();
        self.library.failures.clear();
        self.library.deleted_count = 0;
        self.library.delete_queue = thread_tree(&unique)
            .into_iter()
            .rev()
            .map(|(t, _)| t.id.clone())
            .collect();
        self.delete_next();
    }

    fn delete_next(&mut self) {
        while let Some(id) = self.library.delete_queue.pop_front() {
            if self.running(&id) {
                self.library.failures.push(format!("[CHAT_BUSY] {id}"));
                continue;
            }
            self.change_history(&id, "thread/delete", "");
            return;
        }
        let count = self.library.deleted_count;
        let failed = self.library.failures.len();
        self.library.notice = match (count, failed) {
            (0, 0) => String::new(),
            (n, 0) => {
                if crate::i18n::english() {
                    if n == 1 {
                        "Deleted 1 chat".into()
                    } else {
                        format!("Deleted {n} chats")
                    }
                } else {
                    format!("已删除 {n} 个会话")
                }
            }
            (0, f) => {
                if crate::i18n::english() {
                    format!("Deletion failed ({f})")
                } else {
                    format!("删除失败（{f} 个）")
                }
            }
            (n, f) => {
                if crate::i18n::english() {
                    format!("Deleted {n} · {f} failed")
                } else {
                    format!("已删除 {n} 个会话，{f} 个失败")
                }
            }
        };
        self.refresh_after_edit();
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
        self.invalidate_search();
        self.pending
            .retain(|id, method| *method != "thread/list" || Some(*id) == self.agent_request);
        self.list(false);
    }

    pub(super) fn library_response(&mut self, id: u64, message: &Value) -> bool {
        if self.library.change.as_ref().is_some_and(|c| c.0 == id) {
            let (_, target, method, name) = self.library.change.take().unwrap();
            if method == "thread/delete" {
                for (key, ack) in self.link_deletions.values_mut() {
                    if key == &target && ack.is_null() {
                        *ack = json!({"id":target,"ok":message["error"].is_null(),"code":message["error"]["code"]});
                        self.link_ready = true;
                    }
                }
            }
            if !message["error"].is_null() {
                let mut reason = error_message(&message["error"]);
                if method == "thread/delete" {
                    if reason.contains("forked history still references")
                        || reason.contains("cannot delete thread while attached")
                    {
                        let hint = if crate::i18n::english() {
                            "Delete dependent forks first. Check archived chats too."
                        } else {
                            "请先删除依赖它的分支，也请检查归档中的分支。"
                        };
                        reason = format!("[FORK_IN_USE] {hint} {reason}");
                    }
                    self.library.failures.push(format!("{target} · {reason}"));
                    self.delete_next();
                } else {
                    self.error = reason;
                }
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
                    self.link_hold = false;
                    self.queued.clear();
                    self.reset(self.active.cwd.clone());
                }
                self.outcomes.remove(&target);
                if method == "thread/delete" {
                    self.library.deleted_count += 1;
                    self.route_choices.remove(&target);
                    self.recent_usage.retain(|(id, _, _)| id != &target);
                    self.titles.remove(&target);
                    self.recent_drafts.retain(|d| d.thread != target);
                }
                self.library
                    .removed
                    .push((target, method == "thread/delete"));
            }
            if method == "thread/delete" {
                self.delete_next();
            } else {
                self.refresh_after_edit();
            }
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

#[cfg(test)]
#[tokio::test]
async fn independent_drafts_temporary_sessions_and_in_place_switch() {
    let (engine, mut wire) = crate::engine::Engine::test_channel();
    let mut chat = Chat::with_engine(engine, &Settings::default());
    chat.ready = true;
    chat.reset("C:/project".into());
    let first = chat.active.clone();
    chat.draft = "one".into();
    chat.images.push("one.png".into());
    chat.reset(first.cwd.clone());
    let second = chat.active.clone();
    chat.draft = "two".into();
    chat.reset(first.cwd.clone());
    chat.start_temporary();
    let temp = chat.active.draft_key.clone();
    chat.draft = "secret".into();
    chat.reopen_draft(first.clone());
    assert_eq!(chat.draft, "one");
    assert_eq!(chat.images, ["one.png"]);
    chat.reopen_draft(second);
    assert_eq!(chat.draft, "two");
    let i = chat.background.iter().position(|s| s.temporary).unwrap();
    chat.activate(i);
    assert_eq!(chat.draft, "secret");
    assert!(chat.recent_drafts.iter().all(|d| d.text != "secret"));
    chat.close_temporary(&temp);
    assert!(!chat.temporary && chat.draft.is_empty());
    while wire.try_recv().is_ok() {}
    chat.active.id = "same".into();
    chat.active.provider = "openai".into();
    chat.switch_model(true, "pool-model");
    chat.draft = "hello".into();
    chat.send();
    let off = wire.try_recv().unwrap();
    assert_eq!(off["method"], "thread/unsubscribe");
    let ctx = Context::default();
    chat.dispatch_packet(
        &ctx,
        json!({"id":off["id"],"result":{"status":"unsubscribed"}}),
    );
    let resume = wire.try_recv().unwrap();
    assert_eq!(resume["method"], "thread/resume");
    assert_eq!(resume["params"]["threadId"], "same");
    chat.dispatch_packet(&ctx,json!({"id":resume["id"],"result":{"modelProvider":POOL,"thread":{"id":"same","modelProvider":POOL}}}));
    let turn = wire.try_recv().unwrap();
    assert_eq!(turn["method"], "turn/start");
    assert_eq!(turn["params"]["threadId"], "same");
    assert_eq!(turn["params"]["input"][0]["text"], "hello");
}

#[cfg(test)]
#[tokio::test]
async fn batch_delete_visits_forks_before_parents() {
    let (engine, mut wire) = crate::engine::Engine::test_channel();
    let mut chat = Chat::with_engine(engine, &Settings::default());
    chat.ready = true;
    let parent = Thread::from(&json!({"id":"a","name":"Parent"}));
    let child = Thread::from(&json!({"id":"b","forkedFromId":"a","name":"Fork · Child"}));
    let nested = Thread::from(&json!({"id":"c","forkedFromId":"b","name":"分支 · Nested"}));
    assert_eq!(
        thread_tree(&[&nested, &child, &parent])
            .iter()
            .map(|(t, d)| (t.title.as_str(), *d))
            .collect::<Vec<_>>(),
        [("Parent", 0), ("Child", 1), ("Nested", 2)]
    );
    chat.delete_chats(&[child, nested, parent]);
    for id in ["c", "b", "a"] {
        let call = wire.try_recv().unwrap();
        assert_eq!(call["method"], "thread/delete");
        assert_eq!(call["params"]["threadId"], id);
        chat.dispatch_packet(&Context::default(), json!({"id":call["id"],"result":{}}));
    }
    assert_eq!(chat.library.removed.len(), 3);
}

#[cfg(test)]
#[tokio::test]
async fn nested_forks_survive_thread_list_without_forked_from_id() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path().display().to_string();
    let (engine, mut wire) = crate::engine::Engine::test_channel();
    let mut chat = Chat::with_engine(engine, &Settings::default());
    let ctx = Context::default();
    chat.ready = true;
    chat.active.id = "root".into();
    chat.active.cwd = cwd.clone();
    chat.entries.push(Entry {
        user: true,
        turn_id: "t1".into(),
        body: "ls".into(),
        ..Default::default()
    });
    // Fork root -> child (depth 1) even if engine omits forkedFromId in both reply and thread/list.
    chat.fork("root", false);
    let req1 = std::iter::from_fn(|| wire.try_recv().ok())
        .find(|p| p["method"] == "thread/fork")
        .unwrap();
    chat.dispatch_packet(
        &ctx,
        json!({"id":req1["id"],"result":{"thread":{"id":"child","cwd":cwd,"turns":[{"id":"t1","items":[{"type":"userMessage","content":[{"type":"text","text":"ls"}]}]}]}}}),
    );
    assert_eq!(chat.active.forked_from, "root");
    // Fork child -> grandchild (depth 2, nested / 套娃!).
    chat.fork("child", false);
    let req2 = std::iter::from_fn(|| wire.try_recv().ok())
        .find(|p| p["method"] == "thread/fork")
        .unwrap();
    chat.dispatch_packet(
        &ctx,
        json!({"id":req2["id"],"result":{"thread":{"id":"grand","cwd":cwd,"turns":[{"id":"t1","items":[{"type":"userMessage","content":[{"type":"text","text":"ls"}]}]}]}}}),
    );
    assert_eq!(chat.active.forked_from, "child");
    // Engine sends thread/list with NO forkedFromId field at all: lineage must be preserved!
    chat.response(
        "thread/list",
        &json!({"data":[
            {"id":"grand","name":"ls","cwd":cwd},
            {"id":"child","name":"ls","cwd":cwd},
            {"id":"root","name":"ls","cwd":cwd}
        ]}),
    );
    let refs: Vec<_> = chat.history.iter().collect();
    let ordered = thread_tree(&refs);
    assert_eq!(
        ordered
            .iter()
            .map(|(t, d)| (t.id.as_str(), *d))
            .collect::<Vec<_>>(),
        [("root", 0), ("child", 1), ("grand", 2)]
    );
}
