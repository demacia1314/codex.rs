//! One transport, one account and one RPC counter. Only swap the document state.
use super::*;
mod linked;
pub(super) use linked::LinkReceipt;

const READ_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

pub(super) struct HistoryRead {
    id: u64,
    thread: String,
    started: Instant,
}

macro_rules! session_fields {
    ($($name:ident : $ty:ty),+ $(,)?) => {
        pub struct Session {
            $(pub $name:$ty,)+
            pub cached:bool,
            cost:usize,
            pub(super) pending:HashMap<u64,&'static str>,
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
    pages:pages::Window, link_origin:String, link_hold:bool, link_loading:bool, link_read:Option<(u64,Instant)>,
    echo:Option<(String,usize)>, progress:progress::Progress,branch:Option<branch::Branch>,focus_rewind:bool,tuning:session::Tuning,tracked:bool,sample:timing::Sample,actual_effort:String,actual_tier:String,restoring:bool, active: Thread, entries:Vec<Entry>, turn:String, busy:bool,
    approvals:VecDeque<Value>, question_answers:HashMap<String,String>, mcp_reply:McpForm,
    child_threads:std::collections::HashSet<String>, delegates:HashMap<String,String>, agents:Vec<Thread>, children:Vec<Thread>, agent_request:Option<u64>,
    listing_children:bool,agent_error:String,agent_read:Option<u64>, preview_agent:String, agent_messages:Vec<Entry>,
    tier:Option<String>, report:Value, queued:Vec<Value>, temporary:bool, media_root:Option<tempfile::TempDir>, loaded:bool, instructions:Option<Vec<String>>,
    goal:Value, goal_pending:bool, submitted:String, submitted_command:bool,
    prepared:Vec<String>,submitted_images:Vec<String>, model:String, pool:bool, access:engine::Access,
    engine_access:Option<engine::Access>, retry_status:String, confirm_full_access:bool,
    plan_mode:bool, effort:String, draft:String, images:Vec<String>, meter:context_meter::Meter, usage:u64, window:u64,
    catalog:catalog::Catalog, skills:Vec<(String,String,String)>, diff:String, diff_stats:(usize,usize,usize),
    plan:Vec<(String,String)>, error:String, last_failure:Option<ending::FailureReason>, search_dirty_from:usize,
}
impl Session {
    pub(crate) fn phase(&self) -> Option<Phase> {
        self.progress.resolve(
            self.busy,
            &self.turn,
            self.approvals.front(),
            !self.retry_status.is_empty(),
            &self.pending,
        )
    }
}

impl Chat {
    // Idle sometimes precedes turn/completed. Only read history if the
    // matching terminal notification never arrived, including parked chats.
    pub(super) fn poll_idle_turns(&mut self, ctx: &Context) {
        let due = |progress: &mut progress::Progress| {
            let Some(start) = progress.idle_since else {
                return false;
            };
            let wait = std::time::Duration::from_millis(850).saturating_sub(start.elapsed());
            if !wait.is_zero() {
                ctx.request_repaint_after(wait);
                return false;
            }
            progress.idle_since = None;
            progress.probe.is_none()
        };
        if due(&mut self.progress) {
            self.check_idle();
        }
        for i in 0..self.background.len() {
            if due(&mut self.background[i].progress) {
                let mut doc = self.background.swap_remove(i);
                doc.exchange(self);
                self.check_idle();
                doc.exchange(self);
                let end = self.background.len();
                self.background.push(doc);
                self.background.swap(i, end);
            }
        }
    }
    fn check_idle(&mut self) {
        if self.busy && !self.turn.is_empty() && !self.link_loading && self.approvals.is_empty() {
            self.rpc(
                "thread/read",
                json!({"threadId":self.active.id,"includeTurns":true}),
            );
            if let Some(method) = self.pending.get_mut(&self.serial) {
                *method = "thread/check-idle";
                self.progress.probe = Some((self.serial, self.turn.clone()));
            }
        }
    }
    pub(super) fn reconcile_idle(&mut self, id: u64, thread: &Value) {
        if let Some((_, turn)) = self.progress.probe.take_if(|(req, _)| *req == id)
            && self.busy
            && self.turn == turn
            && thread["id"] == self.active.id
            && let Some(t) = thread["turns"]
                .as_array()
                .and_then(|ts| ts.iter().rev().find(|t| t["id"] == turn))
            && matches!(
                t["status"].as_str(),
                Some("completed" | "failed" | "interrupted")
            )
        {
            self.notify(
                json!({"method":"turn/completed","params":{"threadId":self.active.id,"turn":t}}),
            );
        }
    }

    pub fn cancel_navigation(&mut self) {
        // A sent read cannot be cancelled on the wire. Let it drain so a
        // rapid sequence of open / back never queues unbounded full histories.
        self.loading = None;
        self.navigation_error = None;
    }

    pub(crate) fn reading_history(&self, pin: &str) -> bool {
        self.history_read.as_ref().is_some_and(|r| r.thread == pin)
    }

    pub(crate) fn opening_thread(&self, ctx: &Context) -> Option<&Thread> {
        let (request, target) = self.loading.as_ref()?;
        let started = self
            .history_read
            .as_ref()
            .filter(|r| r.id == *request)
            .map(|r| r.started)
            .or_else(|| {
                self.background
                    .iter()
                    .filter_map(|s| s.link_read)
                    .find_map(|(id, start)| (id == *request).then_some(start))
            })?;
        let delay = std::time::Duration::from_millis(350).saturating_sub(started.elapsed());
        if delay.is_zero() {
            Some(target)
        } else {
            ctx.request_repaint_after(delay);
            None
        }
    }

    // Both local and remote reads must wake an otherwise idle UI. Expiration
    // only drops a read id. A write, turn or queued follow-up is never replayed.
    pub(super) fn poll_reads(&mut self, ctx: &Context) {
        if let Some(read) = self.history_read.as_ref() {
            let left = READ_TIMEOUT.saturating_sub(read.started.elapsed());
            if left.is_zero() {
                let id = read.id;
                self.pending.remove(&id);
                self.finish_navigation(id, &Value::Null, None);
            } else {
                ctx.request_repaint_after(left);
            }
        }
        self.poll_link_reads(ctx);
        self.poll_pages(ctx);
    }

    fn read_failed(&mut self, thread: Thread, message: &Value) {
        let reason = if !message["error"].is_null() {
            error_message(&message["error"])
        } else if message.is_null() {
            if crate::i18n::english() {
                "Reading the conversation timed out."
            } else {
                "读取对话超时。"
            }
            .into()
        } else if crate::i18n::english() {
            "The reply did not match the requested conversation.".into()
        } else {
            "返回的内容与所选对话不匹配。".into()
        };
        self.navigation_error = Some((thread, reason));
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
        if let Some(read) = &self.history_read {
            self.loading = Some((read.id, thread));
            return;
        }
        self.read_tail(thread.id.clone());
        if self.ready {
            self.pending.insert(self.serial, "history/read");
            self.history_read = Some(HistoryRead {
                id: self.serial,
                thread: thread.id.clone(),
                started: Instant::now(),
            });
            self.loading = Some((self.serial, thread));
        }
    }
    pub(super) fn finish_navigation(
        &mut self,
        id: u64,
        message: &Value,
        cursor: Option<pages::Cursor>,
    ) {
        let Some(requested) = self.history_read.take_if(|r| r.id == id) else {
            return;
        };
        let Some((_, thread)) = self.loading.take_if(|r| r.0 == id) else {
            return;
        };
        if requested.thread != thread.id {
            // Superseded replies (including errors) never enter the document.
            self.navigate(thread);
            return;
        }
        // Link joins an already pending desktop read instead of starting
        // another one. Wake it only once the selected navigation resolves.
        self.link_ready = true;
        if !message["error"].is_null() || message["result"]["thread"]["id"] != thread.id {
            self.read_failed(thread, message);
            return;
        }
        self.cache_idle();
        self.select_thread(thread);
        self.pages = pages::Window::new(cursor);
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
        if s.cost > 24 * 1024 * 1024 {
            return;
        }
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
                        | "thread/unsubscribe"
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
    // Public presence counts real work and approvals. Read-only Link history
    // placeholders still count as busy for operations that must wait for I/O.
    pub(crate) fn link_working(&self) -> bool {
        let working = |busy, loading: bool, turn: &str, approvals: &VecDeque<Value>| {
            !approvals.is_empty() || (busy && (!loading || !turn.is_empty()))
        };
        working(self.busy, self.link_loading, &self.turn, &self.approvals)
            || self
                .background
                .iter()
                .any(|d| working(d.busy, d.link_loading, &d.turn, &d.approvals))
    }
    // A worker shared with an older window can have an old proxy environment
    // even after the relay itself has switched. Fail before echo or preparing
    // media. Stop, reject, and approval replies remain available.
    pub(crate) fn check_send_route(&mut self) -> bool {
        use codex_link::network::Route;
        let desired = codex_link::network::route();
        if self.core_route.as_ref() == Some(&desired)
            || (desired == Route::System && !matches!(self.core_route, Some(Route::Custom(_))))
            || (!self.engine.persistent && self.core_route.is_none())
        {
            return true;
        }
        self.error = if crate::i18n::english() {
            "Not sent. Core is switching network routes. Check General before retrying."
        } else {
            "未发送。Core 正在切换网络，请在「通用」查看切换状态后重试。"
        }
        .into();
        false
    }

    pub(crate) fn can_restart_network(&self) -> bool {
        self.engine.persistent
            && self.ready
            && (self.core_route.is_some() || self.needs_worker_update())
            && !self.temporary
            && !self.any_busy()
            && self.approvals.is_empty()
            && self.queued.is_empty()
            && self.pending.is_empty()
            && self.loading.is_none()
            && self.login.is_none()
            && self.import_id.is_none()
            && !self.external_auth.pending()
            && !self.external_auth.refreshing()
            && self
                .background
                .iter()
                .all(|s| !s.temporary && s.pending.is_empty() && s.queued.is_empty())
    }

    pub(crate) fn needs_worker_update(&self) -> bool {
        matches!(
            self.worker_update,
            WorkerUpdate::Pending | WorkerUpdate::Deferred
        )
    }

    pub(crate) fn restart_network(&mut self) {
        let route = codex_link::network::route();
        if self.needs_worker_update() {
            if self.can_restart_network() && self.engine.send(json!({"worker":"retireIdle"})) {
                self.worker_update = WorkerUpdate::Renewing;
                self.ready = false;
                self.pending.insert(0, "initialize");
            }
        } else if self.can_restart_network()
            && self.core_route.as_ref()!=Some(&route)
            && self
                .engine
                .send(json!({"worker":"restartNetwork", "systemProxy":route.is_system(), "proxyRoute":route.as_str()}))
        {
            self.ready = false;
            self.pending.insert(0, "initialize");
        }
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
            || self.temporary
            || self.busy
            || !self.approvals.is_empty()
            || !self.queued.is_empty()
            || self
                .pending
                .values()
                .any(|m| matches!(*m, "thread/queue/add" | "thread/queue/start" | "turn/steer"))
    }
    pub(crate) fn start_temporary(&mut self) {
        self.temporary = true;
        self.active.ephemeral = true;
        self.media_root = tempfile::Builder::new()
            .prefix("codex-chat-")
            .tempdir()
            .ok();
        self.active.title = if crate::i18n::english() {
            "Temporary chat"
        } else {
            "临时对话"
        }
        .into();
    }

    pub(crate) fn close_temporary(&mut self, key: &str) {
        if key.is_empty() {
            return;
        }
        let id = if self.temporary && self.active.draft_key == key && !self.busy {
            let id = self.active.id.clone();
            self.temporary = false;
            self.link_hold = false;
            self.queued.clear();
            self.draft.clear();
            self.images.clear();
            self.reset(self.active.cwd.clone());
            id
        } else if let Some(i) = self
            .background
            .iter()
            .position(|s| s.temporary && !s.busy && s.active.draft_key == key)
        {
            self.background.remove(i).active.id
        } else {
            return;
        };
        self.release_temporary(&id);
    }

    fn release_temporary(&mut self, id: &str) {
        if !id.is_empty() {
            self.outcomes.remove(id);
            self.recent_usage.retain(|(t, _, _)| t != id);
            self.serial += 1;
            self.engine.send(
                json!({"id":self.serial, "method":"thread/unsubscribe","params":{"threadId":id}}),
            );
        }
    }

    pub(crate) fn release_temporary_chats(&mut self) {
        let docs: Vec<_> = std::iter::once((&self.active, &self.turn, self.temporary))
            .chain(
                self.background
                    .iter()
                    .map(|s| (&s.active, &s.turn, s.temporary)),
            )
            .filter(|(t, _, temp)| *temp && !t.id.is_empty())
            .map(|(t, turn, _)| (t.id.clone(), turn.clone()))
            .collect();
        for (id, turn) in docs {
            if !turn.is_empty() {
                self.serial += 1;
                self.engine.send(json!({"id":self.serial, "method":"turn/interrupt","params":{"threadId":id,"turnId":turn}}));
            }
            self.release_temporary(&id);
        }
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
        let doc = &self.background[index];
        if doc.link_loading
            && let Some((id, _)) = doc.link_read
        {
            // The phone already requested this history. Join that read and
            // keep the current conversation visible until the document exists.
            self.loading = Some((id, doc.active.clone()));
            return;
        }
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
        let Some((message, cursor)) = self.page_packet(message) else {
            return;
        };
        if message["method"] == "client/disconnected" {
            for s in &mut self.background {
                if s.progress.external_echo {
                    progress::reject(
                        &mut s.echo,
                        &mut s.entries,
                        &mut String::new(),
                        &mut Vec::new(),
                    );
                } else {
                    progress::reject(&mut s.echo, &mut s.entries, &mut s.draft, &mut s.images);
                }
                s.progress = Default::default();
                s.pending.clear();
                s.branch = None;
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
            let joined = bg.link_read.is_some_and(|(id, _)| {
                message.get("method").is_none()
                    && message["id"] == id
                    && self
                        .loading
                        .as_ref()
                        .is_some_and(|(request, _)| *request == id)
            });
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
                self.receive_snapshot(ctx, message, cursor);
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
            if joined && let Some((_, thread)) = self.loading.take() {
                let doc = &self.background[i];
                if doc.link_loading || doc.active.id != thread.id {
                    let failure = if doc.error.is_empty() {
                        json!({})
                    } else {
                        json!({"error":doc.error})
                    };
                    self.read_failed(thread, &failure);
                } else {
                    self.activate(i);
                }
            }
        } else {
            self.receive_snapshot(ctx, message, cursor);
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
                && !s.temporary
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
async fn expired_history_advances_only_to_the_last_choice_and_drops_stale_replies() {
    let (engine, mut wire) = Engine::test_channel();
    let mut c = Chat::with_engine(engine, &Settings::default());
    let ctx = Context::default();
    let thread = |id: &str| Thread {
        id: id.into(),
        cwd: "C:/work".into(),
        ..Default::default()
    };
    c.active = thread("home");
    c.draft = "keep me".into();
    c.ready = true;
    c.navigate(thread("one"));
    let first = wire.try_recv().unwrap();
    assert!(c.opening_thread(&ctx).is_none());
    for id in ["two", "three", "four"] {
        c.navigate(thread(id));
    }
    assert!(wire.try_recv().is_err());
    c.history_read.as_mut().unwrap().started -= READ_TIMEOUT;
    assert_eq!(c.opening_thread(&ctx).unwrap().id, "four");
    c.poll(&ctx);
    let last = wire.try_recv().unwrap();
    assert_eq!(last["params"]["threadId"], "four");
    assert!(wire.try_recv().is_err());
    assert!(c.navigation_error.is_none());
    c.history_read.as_mut().unwrap().started -= READ_TIMEOUT;
    c.poll(&ctx);
    assert!(c.loading.is_none() && c.history_read.is_none());
    assert_eq!(c.navigation_error.as_ref().unwrap().0.id, "four");
    assert!(c.error.is_empty() && c.outcome("home").is_none());
    assert_eq!(c.draft, "keep me");
    let retry = c.navigation_error.as_ref().unwrap().0.clone();
    c.navigate(retry);
    let fresh = wire.try_recv().unwrap();
    let reply = |q: &Value| json!({"id":q["id"],"result":{"thread":{"id":q["params"]["threadId"],"cwd":"C:/work","turns":[]}}});
    c.dispatch_packet(&ctx, reply(&last));
    c.dispatch_packet(&ctx, reply(&first));
    assert_eq!(c.active.id, "home");
    assert_eq!(c.loading.as_ref().unwrap().0, fresh["id"].as_u64().unwrap());
    c.dispatch_packet(&ctx, reply(&fresh));
    assert_eq!(c.active.id, "four");
    assert!(c.loading.is_none() && c.navigation_error.is_none());
    c.navigate(thread("home"));
    assert_eq!(c.draft, "keep me");
    c.navigate(thread("cancel"));
    c.cancel_navigation();
    c.history_read.as_mut().unwrap().started -= READ_TIMEOUT;
    c.poll(&ctx);
    assert!(c.history_read.is_none() && c.navigation_error.is_none());
    assert_eq!(c.active.id, "home");
}

#[tokio::test]
async fn joining_a_phone_read_never_displays_a_placeholder_or_steals_navigation() {
    for outcome in ["ok", "cancel", "timeout", "wrong", "error"] {
        let (engine, mut wire) = Engine::test_channel();
        let mut c = Chat::with_engine(engine, &Settings::default());
        let ctx = Context::default();
        let thread = |id: &str| Thread {
            id: id.into(),
            cwd: "C:/work".into(),
            ..Default::default()
        };
        c.active = thread("home");
        c.draft = "keep me".into();
        c.ready = true;
        c.history.push(thread("other"));
        c.with_link_document("phone", "other", true, |_| ())
            .unwrap();
        let first = wire.try_recv().unwrap();
        assert!(c.outcome("other").is_none());
        c.navigate(thread("other"));
        assert!(wire.try_recv().is_err());
        assert_eq!(c.active.id, "home");
        assert!(c.loading.is_some());
        assert_eq!(c.draft, "keep me");
        if outcome == "cancel" {
            c.cancel_navigation();
        }
        if outcome == "timeout" {
            c.background[0].link_read.as_mut().unwrap().1 -= READ_TIMEOUT;
            c.poll(&ctx);
            assert!(!c.background[0].busy);
        }
        let mut reply =
            json!({"id":first["id"],"result":{"thread":{"id":"other","cwd":"C:/work","turns":[]}}});
        if outcome == "wrong" {
            reply["result"]["thread"]["id"] = json!("unrelated");
        }
        if outcome == "error" {
            reply["error"] = json!({"message":"unavailable"});
        }
        c.dispatch_packet(&ctx, reply);
        assert!(c.loading.is_none());
        if outcome == "ok" {
            assert_eq!(c.active.id, "other");
            assert!(!c.link_loading);
            c.navigate(thread("home"));
        }
        assert_eq!(
            c.navigation_error.is_some(),
            !matches!(outcome, "ok" | "cancel")
        );
        assert_eq!(c.active.id, "home");
        assert_eq!(c.draft, "keep me");
    }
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

#[tokio::test]
async fn delayed_idle_checks_the_exact_parked_turn_and_ignores_late_reads() {
    let (engine, mut wire) = Engine::test_channel();
    let mut c = Chat::with_engine(engine, &Settings::default());
    c.ready = true;
    c.active.id = "a".into();
    let ctx = Context::default();
    c.notify(json!({"method":"turn/started","params":{"threadId":"a","turn":{"id":"first"}}}));
    c.notify(json!({"method":"thread/status/changed","params":{"threadId":"a","status":{"type":"idle"}}}));
    c.poll_idle_turns(&ctx);
    assert!(wire.try_recv().is_err());
    *c.progress.idle_since.as_mut().unwrap() -= std::time::Duration::from_secs(1);
    c.reset("other".into());
    c.active.id = "b".into();
    c.poll_idle_turns(&ctx);
    let req = std::iter::from_fn(|| wire.try_recv().ok())
        .find(|r| r["method"] == "thread/read")
        .unwrap();
    assert_eq!(req["params"]["threadId"], "a");
    let reply = json!({"id":req["id"],"result":{"thread":{"id":"a","turns":[{"id":"first","status":"interrupted"}]}}});
    c.dispatch_packet(&ctx, reply.clone());
    assert_eq!(c.outcome("a"), None);
    c.dispatch_packet(
        &ctx,
        json!({"method":"turn/started","params":{"threadId":"a","turn":{"id":"second"}}}),
    );
    c.dispatch_packet(&ctx, reply);
    assert_eq!(c.outcome("a"), Some(Outcome::Running));
    assert_eq!(c.active.id, "b");
}
