//! Read only the visible end of a saved conversation. Core owns the entire
//! history, including call results. A page changes the transcript, never the
//! model's context, permissions, composer, or an in-flight turn.
use super::*;

const ITEMS: usize = 48;
const LEGACY_TURNS: usize = 12;
const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

#[derive(Clone, Default)]
pub(super) struct Cursor {
    modern: bool,
    turns: Option<String>,
    items: Option<String>,
    headers: VecDeque<Value>,
    // The oldest displayed turn may straddle an item page.
    overlap: String,
}

#[derive(Default)]
pub(crate) struct Window {
    cursor: Option<Cursor>,
    waiting: Option<u64>,
    pub(crate) failed: bool,
    pub(crate) inserted: usize,
}

impl Window {
    pub(crate) fn more(&self) -> bool {
        self.cursor.is_some()
    }
    pub(crate) fn loading(&self) -> bool {
        self.waiting.is_some()
    }
    pub(super) fn new(cursor: Option<Cursor>) -> Self {
        Self {
            cursor,
            ..Default::default()
        }
    }
    pub(super) fn interrupt(&mut self) {
        self.failed |= self.waiting.take().is_some();
    }
}

#[derive(PartialEq)]
enum Step {
    Metadata,
    Turns,
    Items,
    Full,
}

pub(super) struct Fetch {
    root: u64,
    thread: String,
    started: Instant,
    older: bool,
    step: Step,
    result: Value,
    cursor: Cursor,
    rows: VecDeque<Value>,
    turns: Vec<Value>,
    // Bound retries on a concurrently changed or invalid history.
    header_pages: usize,
}

fn cursor(result: &Value, old: &Option<String>) -> Result<Option<String>, ()> {
    match result.get("nextCursor") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(next)) if !next.is_empty() && Some(next) != old.as_ref() => {
            Ok(Some(next.clone()))
        }
        _ => Err(()),
    }
}

impl Fetch {
    fn new(root: u64, thread: String, cursor: Option<Cursor>) -> Self {
        let older = cursor.is_some();
        let cursor = cursor.unwrap_or_default();
        let step = if !older {
            Step::Metadata
        } else if cursor.modern {
            Step::Items
        } else {
            Step::Turns
        };
        Self {
            root,
            thread,
            started: Instant::now(),
            older,
            step,
            cursor,
            result: Value::Null,
            rows: VecDeque::new(),
            turns: Vec::new(),
            header_pages: 0,
        }
    }

    fn command(&self) -> (&'static str, Value) {
        let id = &self.thread;
        let c = &self.cursor;
        match self.step {
            Step::Metadata | Step::Full => (
                "thread/read",
                json!({"threadId":id,"includeTurns":self.step == Step::Full}),
            ),
            Step::Turns => (
                "thread/turns/list",
                json!({"threadId":id,
                "cursor":c.turns,"limit":if c.modern {ITEMS} else {LEGACY_TURNS},
                "sortDirection":"desc","itemsView":if c.modern {"notLoaded"} else {"full"}}),
            ),
            Step::Items => (
                "thread/items/list",
                json!({"threadId":id,"cursor":c.items,
                "limit":ITEMS,"sortDirection":"desc"}),
            ),
        }
    }

    // Fetching across turns avoids one round trip per message. The separate
    // turn headers retain timings, failures, interruptions and empty turns.
    fn join(&mut self) -> Result<bool, ()> {
        let c = &mut self.cursor;
        while let Some(mut turn) = c.headers.pop_front() {
            let id = turn["id"].as_str().filter(|s| !s.is_empty()).ok_or(())?;
            let mut items = Vec::new();
            while let Some(mut row) = self.rows.pop_front_if(|r| r["turnId"] == id) {
                if !row["item"].is_object() {
                    return Err(());
                }
                items.push(row["item"].take());
            }
            let split = self.rows.is_empty() && c.items.is_some();
            if split {
                c.headers.push_front(turn.clone());
            }
            let continuation = c.overlap == id;
            c.overlap = if split { id.to_owned() } else { String::new() };
            if !continuation || !items.is_empty() {
                items.reverse();
                turn["items"] = Value::Array(items);
                turn["olderFragment"] = json!(continuation);
                self.turns.push(turn);
            }
            if split {
                return Ok(true);
            }
        }
        if self.rows.is_empty() {
            // With no more items, further headers can only be empty turns.
            c.modern = false;
            return Ok(true);
        }
        if c.turns.is_none() || self.header_pages >= 3 {
            return Err(());
        }
        self.step = Step::Turns;
        Ok(false)
    }

    fn feed(&mut self, mut result: Value) -> Result<bool, ()> {
        match self.step {
            Step::Full => {
                if result["thread"]["id"] != self.thread {
                    return Err(());
                }
                self.result = result;
                return Ok(true);
            }
            Step::Metadata => {
                let t = &result["thread"];
                if t["id"] != self.thread {
                    return Err(());
                }
                let mode = t["historyMode"].as_str();
                if mode.is_none() || t["turns"].as_array().is_some_and(|a| !a.is_empty()) {
                    self.result = result;
                    return Ok(true);
                }
                self.cursor.modern = mode == Some("paginated");
                self.result = result;
                self.step = if self.cursor.modern {
                    Step::Items
                } else {
                    Step::Turns
                };
                return Ok(false);
            }
            Step::Items => {
                let Value::Array(data) = result["data"].take() else {
                    return Err(());
                };
                self.cursor.items = cursor(&result, &self.cursor.items)?;
                if data.is_empty() && self.cursor.items.is_some() {
                    return Err(());
                }
                self.rows = data.into();
                if self.cursor.headers.is_empty() {
                    self.step = Step::Turns;
                    return Ok(false);
                }
            }
            Step::Turns => {
                let Value::Array(data) = result["data"].take() else {
                    return Err(());
                };
                self.cursor.turns = cursor(&result, &self.cursor.turns)?;
                if data.is_empty() && self.cursor.turns.is_some() {
                    return Err(());
                }
                if !self.cursor.modern {
                    self.turns = data;
                    return Ok(true);
                }
                self.header_pages += 1;
                self.cursor.headers = data.into();
            }
        }
        self.join()
    }
}

impl Chat {
    pub(super) fn read_tail(&mut self, id: String) {
        self.begin_page(id, None);
    }

    pub(crate) fn load_older(&mut self) {
        if !self.ready
            || self.pages.loading()
            || self.loading.is_some()
            || self.link_loading
            || self.active.id.is_empty()
            || self.restoring
            || self.waiting("thread/read")
            || self.branch.is_some()
        {
            return;
        }
        if let Some(cursor) = self.pages.cursor.clone() {
            self.begin_page(self.active.id.clone(), Some(cursor));
        }
    }

    fn begin_page(&mut self, thread: String, cursor: Option<Cursor>) {
        let fetch = Fetch::new(self.serial + 1, thread, cursor);
        let (method, params) = fetch.command();
        self.rpc(method, params);
        if let Some(name) = self.pending.get_mut(&fetch.root) {
            if fetch.older {
                *name = "thread/older";
                self.pages.waiting = Some(fetch.root);
                self.pages.failed = false;
            }
            self.page_reads.insert(fetch.root, fetch);
        }
    }

    // All sub-requests share one document-owned root, even if the document
    // moves into the background. Never recycle a wire id on timeout or retry.
    pub(super) fn page_packet(&mut self, mut packet: Value) -> Option<(Value, Option<Cursor>)> {
        if self.page_reads.is_empty() || packet.get("method").is_some() {
            return Some((packet, None));
        }
        let Some(mut fetch) = packet["id"]
            .as_u64()
            .and_then(|id| self.page_reads.remove(&id))
        else {
            return Some((packet, None));
        };
        let root = fetch.root;
        let method = self
            .pending
            .get(&root)
            .or_else(|| self.background.iter().find_map(|s| s.pending.get(&root)))?;
        packet["id"] = json!(root);
        if *method == "history/read"
            && !self
                .loading
                .as_ref()
                .is_some_and(|(id, t)| *id == root && t.id == fetch.thread)
        {
            return Some((packet, None));
        }
        let result = if !packet["error"].is_null() {
            if fetch.older
                || fetch.step == Step::Full
                || !matches!(packet["error"]["code"].as_i64(), Some(-32601 | -32602))
            {
                return Some((packet, None));
            }
            // Older attached workers may not implement pagination.
            fetch.step = Step::Full;
            fetch.cursor = Cursor::default();
            Ok(false)
        } else {
            fetch.feed(packet["result"].take())
        };
        match result {
            Ok(false) => {
                let (method, params) = fetch.command();
                self.serial += 1;
                if self
                    .engine
                    .send(json!({"id":self.serial,"method":method,"params":params}))
                {
                    self.page_reads.insert(self.serial, fetch);
                } else {
                    self.disconnected(crate::i18n::text("引擎已断开，请重新连接").into());
                }
                None
            }
            Ok(true) => {
                if matches!(fetch.step, Step::Turns | Step::Items) {
                    fetch.turns.reverse();
                    if fetch.older {
                        fetch.result = json!({"thread":{"id":fetch.thread}})
                    }
                    fetch.result["thread"]["turns"] = Value::Array(fetch.turns);
                }
                packet["result"] = fetch.result;
                let more = fetch.cursor.items.is_some() || fetch.cursor.turns.is_some();
                Some((packet, more.then_some(fetch.cursor)))
            }
            Err(()) => Some((
                json!({"id":root,"error":{"message":"Incomplete history page"}}),
                None,
            )),
        }
    }

    pub(super) fn poll_pages(&mut self, ctx: &Context) {
        if self.page_reads.is_empty() {
            return;
        }
        let mut expired = Vec::new();
        for (&id, f) in &self.page_reads {
            let remaining = TIMEOUT.saturating_sub(f.started.elapsed());
            if remaining.is_zero() {
                expired.push(id);
            } else {
                ctx.request_repaint_after(remaining);
            }
        }
        for id in expired {
            self.dispatch_packet(
                ctx,
                json!({"id":id,"error":{"message":"History read timed out"}}),
            )
        }
    }

    pub(super) fn history_rows(&self, thread: &Value) -> Vec<Entry> {
        let mut rows = Vec::new();
        for turn in thread["turns"].as_array().into_iter().flatten() {
            let id = turn["id"].as_str().unwrap_or_default();
            rows.extend(
                turn["items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|item| self.parse_entry(item, id)),
            );
            // The end marker and elapsed time already belong to the suffix.
            if turn["olderFragment"] != true {
                ending::seal(&mut rows, turn, None, "", None);
            }
        }
        rows
    }

    pub(super) fn prepend(&mut self, id: u64, message: &Value, cursor: Option<Cursor>) {
        if self.pages.waiting != Some(id) {
            return;
        }
        self.pages.waiting = None;
        let thread = &message["result"]["thread"];
        if !message["error"].is_null() || thread["id"] != self.active.id {
            self.pages.failed = true;
            return;
        }
        self.pages.cursor = cursor;
        let rows = self.history_rows(thread);
        let n = rows.len();
        if n > 0 {
            self.pages.inserted += n;
            if let Some((_, ref mut at)) = self.echo {
                *at += n
            }
            for at in [
                &mut self.progress.question,
                &mut self.progress.choice_in_flight,
            ]
            .into_iter()
            .flatten()
            {
                *at += n
            }
            self.entries.splice(..0, rows);
            self.search_dirty_from = self.search_dirty_from.saturating_add(n);
        }
        if !self.pages.more() {
            self.refine_title()
        }
    }
}

#[cfg(test)]
mod tests;
