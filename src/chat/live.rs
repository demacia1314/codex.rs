//! One transport, one account and one RPC counter. Only swap the document state.
use super::*;
mod linked;
pub(super) use linked::LinkReceipt;

macro_rules! session_fields {
    ($($name:ident : $ty:ty),+ $(,)?) => {
        pub struct Session {
            $(pub $name:$ty,)+
            pub cached:bool,
            cost:usize,
            pending:HashMap<u64,&'static str>,
            pub since:Instant,
        }
        impl Session {
            fn empty() -> Self {
                Self { $($name:Default::default(),)+ cached:false, cost:0,pending:Default::default(), since:Instant::now() }
            }
            fn exchange(&mut self, chat:&mut Chat) {
                // Library searches, the history list, authentication and model
                // discovery are global. Keep them on the shared connection.
                let agent_list=chat.agent_request;
                let managing=chat.library.change.as_ref().map(|c|c.0);
                let owned=chat.pending.extract_if(|id,method|{
                    if Some(*id)==managing{return false}
                    (method.starts_with("thread/") && !matches!(*method,"thread/list"|"thread/search"|"thread/unarchive"))
                        || Some(*id)==agent_list
                        || method.starts_with("turn/") || method.starts_with("review/")
                        || method.starts_with("mcpServer/") || catalog::is_scoped(method)
                        || *method=="process/refresh"
                }).collect();
                chat.pending.extend(std::mem::replace(&mut self.pending,owned));
                self.swap_document(chat);
            }
            fn swap_document(&mut self,chat:&mut Chat){
                use std::mem::swap;
                $(swap(&mut self.$name,&mut chat.$name);)+
                swap(&mut self.since,&mut chat.since);
            }
        }
    }
}
session_fields! {
    link_origin:String, link_hold:bool, link_loading:bool, link_read:Option<(u64,Instant)>,
    echo:Option<(String,usize)>, progress:progress::Progress,rewind_turn:Option<String>,tuning:session::Tuning,tracked:bool,sample:timing::Sample,actual_effort:String,actual_tier:String,restoring:bool, active: Thread, entries:Vec<Entry>, turn:String, busy:bool,
    approvals:VecDeque<Value>, question_answers:HashMap<String,String>, mcp_reply:McpForm,
    child_threads:std::collections::HashSet<String>, delegates:HashMap<String,String>, agents:Vec<Thread>, children:Vec<Thread>, agent_request:Option<u64>,
    listing_children:bool,agent_error:String,agent_read:Option<u64>, preview_agent:String, agent_messages:Vec<Entry>,
    route_change:Option<(bool,String)>, tier:Option<String>, report:Value, queued:Vec<Value>, temporary:bool, loaded:bool, instructions:Option<Vec<String>>,
    goal:Value, goal_pending:bool, submitted:String, submitted_command:bool,
    prepared:Vec<String>,submitted_images:Vec<String>, model:String, pool:bool, access:engine::Access,
    engine_access:Option<engine::Access>, retry_status:String, confirm_full_access:bool,
    plan_mode:bool, effort:String, draft:String, images:Vec<String>, usage:u64, window:u64,
    catalog:catalog::Catalog, skills:Vec<(String,String,String)>, diff:String, diff_stats:(usize,usize,usize),
    plan:Vec<(String,String)>, error:String, search_dirty_from:usize,
}
impl Chat {
    pub fn cancel_navigation(&mut self) {
        // A sent read cannot be cancelled on the wire. Let it drain so a
        // rapid sequence of open / back never queues unbounded full histories.
        self.loading = None;
    }
    // Keep the current document visible until the requested snapshot is complete.
    pub fn navigate(&mut self, thread: Thread) {
        if !self.ready || thread.id.is_empty() || self.managing(&thread.id) {
            return;
        }
        if self
            .loading
            .as_ref()
            .is_some_and(|(_, t)| t.id == thread.id)
        {
            return;
        }
        self.cancel_navigation();
        if thread.id == self.active.id {
            if self.link_loading && !self.busy {
                self.reload_current();
            }
            return;
        }
        if let Some(pos) = self
            .background
            .iter()
            .position(|s| s.active.id == thread.id)
        {
            self.activate(pos);
            return;
        }
        if let Some((id, _)) = &self.history_read {
            self.loading = Some((*id, thread));
            return;
        }
        self.rpc(
            "thread/read",
            json!({"threadId":thread.id,"includeTurns":true}),
        );
        if self.ready {
            self.pending.insert(self.serial, "history/read");
            self.history_read = Some((self.serial, thread.id.clone()));
            self.loading = Some((self.serial, thread));
        }
    }
    pub(super) fn finish_navigation(&mut self, id: u64, message: &Value) {
        let Some((_, requested)) = self.history_read.take_if(|r| r.0 == id) else {
            return;
        };
        let Some((_, thread)) = self.loading.take_if(|r| r.0 == id) else {
            return;
        };
        if requested != thread.id {
            // Superseded replies (including errors) never enter the document.
            self.navigate(thread);
            return;
        }
        if message["result"]["thread"]["id"] != thread.id {
            self.error = error_message(&message["error"]);
            return;
        }
        self.cache_idle();
        self.select_thread(thread);
        self.response("thread/read", &message["result"]);
    }
    fn cache_idle(&mut self) {
        if self.must_keep() || self.active.id.is_empty() || self.temporary {
            return;
        }
        self.stash_input();
        self.images.clear();
        self.draft.clear();
        let mut s = Session::empty();
        s.cached = true;
        s.cost = self
            .entries
            .iter()
            .map(|e| e.body.capacity() + e.label.capacity() + std::mem::size_of::<Entry>())
            .sum::<usize>();
        while self.background.iter().filter(|v| v.cached).count() >= 4
            || self
                .background
                .iter()
                .filter(|v| v.cached)
                .map(|v| v.cost)
                .sum::<usize>()
                + s.cost
                > 24 * 1024 * 1024
        {
            let Some(i) = self.background.iter().position(|v| v.cached) else {
                return;
            };
            self.background.remove(i);
        }
        s.exchange(self);
        self.background.push(s);
    }
    // Only a two-step submission needs the client to receive an RPC reply
    // and send the next call. Acknowledged turns stay entirely in the worker.
    pub async fn handoff(&mut self) {
        if !self.submitting() {
            return;
        }
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(2);
        let ctx = Context::default();
        while self.submitting() && tokio::time::Instant::now() < deadline {
            let Ok(Some(packet)) =
                tokio::time::timeout_at(deadline, self.engine.events.recv()).await
            else {
                break;
            };
            self.dispatch_packet(&ctx, packet);
        }
    }
    pub fn submitting(&self) -> bool {
        let in_flight = |requests: &HashMap<u64, &'static str>| {
            requests.values().any(|method| {
                matches!(
                    *method,
                    "thread/start"
                        | "thread/resume"
                        | "thread/settings/update"
                        | "thread/live-settings"
                        | "thread/fork"
                        | "turn/start"
                        | "review/start"
                        | "thread/queue/add"
                        | "thread/queue/start"
                        | "turn/steer"
                )
            })
        };
        self.engine.persistent
            && self.ready
            && (in_flight(&self.pending) || self.background.iter().any(|s| in_flight(&s.pending)))
    }
    pub fn any_busy(&self) -> bool {
        self.busy
            || self
                .background
                .iter()
                .any(|s| s.busy || !s.approvals.is_empty())
    }
    pub fn running(&self, id: &str) -> bool {
        !id.is_empty()
            && ((self.active.id == id && self.busy)
                || self.background.iter().any(|s| s.active.id == id && s.busy))
    }
    fn must_keep(&self) -> bool {
        self.link_hold
            || self.busy
            || !self.approvals.is_empty()
            || !self.queued.is_empty()
            || self
                .pending
                .values()
                .any(|m| matches!(*m, "thread/queue/add" | "thread/queue/start" | "turn/steer"))
    }
    pub(super) fn park(&mut self) {
        if self.must_keep() {
            let mut session = Session::empty();
            session.exchange(self);
            self.background.push(session);
        }
    }
    pub fn activate(&mut self, index: usize) {
        if index >= self.background.len() || self.managing(&self.background[index].active.id) {
            return;
        }
        self.cancel_navigation();
        let mut next = self.background.remove(index);
        // An unsuccessful remote history read is only a placeholder. Keep
        // the current document on screen while retrying a local selection.
        if next.link_loading && !next.busy {
            self.navigate(next.active);
            return;
        }
        next.cached = false;
        self.cache_idle();
        if self.must_keep() {
            next.exchange(self);
            self.background.push(next);
        } else {
            self.stash_input();
            next.exchange(self);
        }
        self.restore_input();
        self.search_dirty_from = 0;
    }
    pub(crate) fn dispatch_packet(&mut self, ctx: &Context, message: Value) {
        if message["method"] == "client/disconnected" {
            for s in &mut self.background {
                progress::reject(&mut s.echo, &mut s.entries, &mut s.draft, &mut s.images);
                s.pending.clear();
                s.loaded = false;
                s.busy = false;
                s.turn.clear();
                s.approvals.clear();
                s.error = text(&message["params"]["message"]);
            }
        }
        let target = if self.background.is_empty() {
            None
        } else if message.get("method").is_none() {
            message["id"].as_u64().and_then(|id| {
                self.background
                    .iter()
                    .position(|s| s.pending.contains_key(&id))
            })
        } else {
            let p = &message["params"];
            let thread = p["threadId"]
                .as_str()
                .or_else(|| p["thread"]["parentThreadId"].as_str());
            thread
                .filter(|id| !id.is_empty() && *id != self.active.id)
                .and_then(|id| {
                    self.background
                        .iter()
                        .position(|s| s.active.id == id)
                        .or_else(|| {
                            self.background
                                .iter()
                                .position(|s| s.child_threads.contains(id))
                        })
                })
        };
        if let Some(i) = target {
            let mut bg = self.background.swap_remove(i);
            // Deltas never touch request routing. No map allocation per chunk.
            if message.get("id").is_none()
                && matches!(
                    message["method"].as_str(),
                    Some(
                        "item/agentMessage/delta"
                            | "item/commandExecution/outputDelta"
                            | "item/reasoning/summaryTextDelta"
                            | "item/plan/delta"
                            | "thread/tokenUsage/updated"
                    )
                )
            {
                bg.swap_document(self);
                self.notify(message);
                bg.swap_document(self);
            } else {
                bg.exchange(self);
                self.receive_packet(ctx, message);
                bg.exchange(self);
            }
            if bg.busy || !bg.approvals.is_empty() {
                bg.cached = false;
            }
            let last = self.background.len();
            self.background.push(bg);
            if i < last {
                self.background.swap(i, last);
            }
        } else {
            self.receive_packet(ctx, message);
        }
    }
    pub(super) fn trim_finished(&mut self) {
        // Never evict a running turn, approval, unsent draft or pending queue.
        if self.background.len() <= 5 {
            return;
        }
        let mut count = self
            .background
            .iter()
            .filter(|s| !s.cached)
            .count()
            .saturating_sub(5);
        self.background.retain(|s| {
            let discard = count > 0
                && !s.cached
                && !s.link_hold
                && !s.busy
                && s.approvals.is_empty()
                && s.draft.is_empty()
                && s.images.is_empty()
                && s.queued.is_empty()
                && s.pending.is_empty()
                && s.error.is_empty();
            if discard {
                count -= 1;
            }
            !discard
        });
    }
}

#[cfg(test)]
#[tokio::test]
async fn burst_navigation_reads_only_first_and_last_and_never_reopens_on_cancel() {
    let (engine, mut wire) = Engine::test_channel();
    let mut chat = Chat::with_engine(engine, &Settings::default());
    let ctx = Context::default();
    chat.ready = true;
    let thread = |n| Thread {
        id: format!("t{n}"),
        ..Default::default()
    };
    chat.active = thread(0);
    chat.draft = "untouched".into();
    chat.navigate(thread(1));
    let read = wire.try_recv().unwrap();
    for n in 2..=300 {
        chat.navigate(thread(n));
    }
    assert!(wire.try_recv().is_err());
    assert_eq!(chat.active.id, "t0");
    assert_eq!(chat.loading.as_ref().unwrap().1.id, "t300");
    chat.dispatch_packet(&ctx, json!({"id":read["id"],"error":{"message":"stale"}}));
    assert!(chat.error.is_empty());
    let latest = wire.try_recv().unwrap();
    assert_eq!(latest["params"]["threadId"], "t300");
    chat.navigate(thread(0));
    chat.dispatch_packet(
        &ctx,
        json!({"id":latest["id"],"result":{"thread":{"id":"t300","turns":[]}}}),
    );
    assert!(chat.loading.is_none() && chat.history_read.is_none());
    assert_eq!(chat.active.id, "t0");
    assert_eq!(chat.draft, "untouched");
    chat.navigate(thread(2));
    let read = wire.try_recv().unwrap();
    chat.navigate(thread(3));
    chat.navigate(thread(2));
    chat.dispatch_packet(
        &ctx,
        json!({"id":read["id"],"result":{"thread":{"id":"t2","turns":[]}}}),
    );
    assert_eq!(chat.active.id, "t2");
    assert!(chat.loading.is_none());
    chat.navigate(thread(0));
    assert_eq!(chat.active.id, "t0");
    assert_eq!(chat.draft, "untouched");
}

#[tokio::test]
async fn link_pin_preserves_cached_desktop_input_and_retries_failed_reads() {
    let (engine, mut wire) = Engine::test_channel();
    let mut c = Chat::with_engine(engine, &Settings::default());
    c.ready = true;
    let ctx = Context::default();
    let t = |id: &str| Thread {
        id: id.into(),
        cwd: "C:/test".into(),
        ..Default::default()
    };
    c.active = t("a");
    c.draft = "do not replace".into();
    c.images.push("test.pdf".into());
    c.navigate(t("b"));
    let read = wire.try_recv().unwrap();
    c.dispatch_packet(
        &ctx,
        json!({"id":read["id"],"result":{"thread":{"id":"b","cwd":"C:/test","turns":[]}}}),
    );
    c.draft = "other chat".into();
    c.pin_link_documents(&[json!({"id":"viewer","pin":"a"})]);
    c.with_link_document("viewer", "a", true, |doc| {
        assert_eq!(doc.draft, "do not replace");
        assert_eq!(doc.images, ["test.pdf"]);
    })
    .unwrap();
    assert_eq!(c.draft, "other chat");
    c.navigate(t("a"));
    assert_eq!(c.draft, "do not replace");
    c.history.push(t("failed"));
    c.with_link_document("viewer", "failed", true, |doc| assert!(doc.link_loading))
        .unwrap();
    let request = std::iter::from_fn(|| wire.try_recv().ok())
        .find(|msg| msg["params"]["threadId"] == "failed")
        .unwrap();
    c.dispatch_packet(
        &ctx,
        json!({"id":request["id"],"error":{"message":"unavailable"}}),
    );
    c.navigate(t("failed"));
    assert_eq!(c.active.id, "a");
    assert_eq!(c.loading.as_ref().unwrap().1.id, "failed");
}

#[tokio::test]
async fn switching_agent_preview_ignores_late_replies_without_touching_parent() {
    let (engine, mut wire) = Engine::test_channel();
    let mut c = Chat::with_engine(engine, &Settings::default());
    let ctx = Context::default();
    c.ready = true;
    c.active.id = "parent".into();
    c.draft = "unfinished".into();
    c.child_threads.extend(["one".to_owned(), "two".to_owned()]);
    let reply = |id: Value, thread: &str| json!({"id":id,"result":{"thread":{"id":thread,"turns":[{"id":"t","items":[{"id":"m","type":"agentMessage","text":thread}]}]}}});
    c.read_agent("one");
    let first = wire.try_recv().unwrap();
    c.read_agent("two");
    let second = wire.try_recv().unwrap();
    c.dispatch_packet(&ctx, reply(second["id"].clone(), "two"));
    c.dispatch_packet(&ctx, reply(first["id"].clone(), "one"));
    assert_eq!(c.preview_agent, "two");
    assert_eq!(c.agent_messages[0].body, "two");
    assert_eq!(c.draft, "unfinished");
    assert_eq!(c.active.id, "parent");
    assert!(c.entries.is_empty());
}

#[test]
fn relay_diagnostics_keep_status_and_real_upstream_urls() {
    let error = |url: &str| {
        error_message(&json!({"message":format!("Chat Completions · HTTP 429, url: {url}")}))
    };
    assert_eq!(
        error("http://127.0.0.1:8785/v1/responses"),
        "Chat Completions · HTTP 429"
    );
    assert!(error("https://example.org/v1/responses").ends_with("example.org/v1/responses"));
}
