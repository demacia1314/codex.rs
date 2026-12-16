//! Immediate local echo, protocol-driven status and bounded stream animation.
use super::*;

#[derive(Default, Clone, Copy, PartialEq, Debug)]
pub enum Phase {
    Preparing,
    Sending,
    #[default]
    Waiting,
    Answer,
    Thinking,
    Tool,
    Writing,
    Approval,
    Retry,
    Stopping,
}

#[derive(Default)]
pub struct Progress {
    phase: Phase,
    active: Vec<(String, Phase)>,
    // Only an event from this live turn can arm the reply panel. History
    // replays, including older pages, never arm an interactive action.
    pub(super) question: Option<usize>,
    pub(super) choice_in_flight: Option<usize>,
    pub(super) external_echo: bool,
    pub(super) idle_since: Option<Instant>,
    pub(super) probe: Option<(u64, String)>,
    last: Option<Instant>,
    // The start RPC can return a reserved ID before the core accepts interrupts.
    pub(super) awaiting_start: bool,
    // Manual review and manual compaction are distinct Core task kinds.
    // They cannot accept a steer even after a turn id has been assigned.
    pub(super) exclusive_task: bool,
    pub(super) pending_stop: Option<(String, &'static str)>,
    // Only report a request sent by this client for this exact turn.
    pub(super) stop_request: Option<(String, &'static str)>,
}

impl Progress {
    pub(super) fn resolve(
        &self,
        busy: bool,
        turn: &str,
        review: Option<&Value>,
        retry: bool,
        pending: &HashMap<u64, &'static str>,
    ) -> Option<Phase> {
        use Phase::*;
        let waiting = |name: &str| pending.values().any(|m| *m == name);
        if !busy && review.is_none() {
            return None;
        }
        Some(
            if self.pending_stop.is_some() || waiting("turn/interrupt") {
                Stopping
            } else if let Some(request) = review {
                if request["method"] == "item/tool/requestUserInput" {
                    Answer
                } else {
                    Approval
                }
            } else if waiting("turn/start") || waiting("turn/steer") {
                Sending
            } else if self.question.is_some() && !turn.is_empty() {
                Answer
            } else if retry {
                Retry
            } else if turn.is_empty() {
                Preparing
            } else {
                self.phase
            },
        )
    }

    pub(super) fn observe(&mut self, method: &str, p: &Value) {
        use Phase::*;
        let item_id = p["item"]["id"].as_str().unwrap_or_default();
        let item_type = p["item"]["type"].as_str();
        let phase = match method {
            "turn/started" => {
                self.active.clear();
                Waiting
            }
            "item/started" if item_type == Some("enteredReviewMode") => {
                self.exclusive_task = true;
                if matches!(self.phase, Thinking | Tool | Writing) {
                    self.phase
                } else {
                    Thinking
                }
            }
            "item/completed" if item_type == Some("enteredReviewMode") => {
                self.exclusive_task = true;
                Thinking
            }
            "item/started" => match item_type {
                Some("userMessage") => {
                    self.last = Some(Instant::now());
                    return;
                }
                Some("reasoning") => {
                    self.track_active(item_id, Thinking);
                    Thinking
                }
                Some("agentMessage" | "plan") => {
                    self.track_active(item_id, Writing);
                    Writing
                }
                Some(
                    "commandExecution"
                    | "mcpToolCall"
                    | "dynamicToolCall"
                    | "collabAgentToolCall"
                    | "webSearch"
                    | "fileChange"
                    | "imageGeneration",
                ) => {
                    self.track_active(item_id, Tool);
                    Tool
                }
                _ => return,
            },
            "item/reasoning/summaryTextDelta"
            | "item/reasoning/textDelta"
            | "item/reasoning/summaryPartAdded" => Thinking,
            "item/agentMessage/delta" | "item/plan/delta"
                if p["delta"].as_str().is_some_and(|s| !s.is_empty()) =>
            {
                Writing
            }
            "item/commandExecution/outputDelta"
            | "item/mcpToolCall/progress"
            | "item/fileChange/outputDelta" => Tool,
            "item/completed" => {
                if !item_id.is_empty() {
                    self.active.retain(|(id, _)| id != item_id);
                }
                if item_type == Some("userMessage") {
                    self.last = Some(Instant::now());
                    return;
                }
                self.active
                    .last()
                    .map_or(Thinking, |&(_, remaining)| remaining)
            }
            _ => return,
        };
        self.phase = phase;
        self.last = Some(Instant::now());
    }

    fn track_active(&mut self, id: &str, phase: Phase) {
        if id.is_empty() {
            return;
        }
        if let Some(entry) = self.active.iter_mut().find(|(existing, _)| existing == id) {
            entry.1 = phase;
            return;
        }
        if self.active.len() >= 64 {
            self.active.remove(0);
        }
        self.active.push((id.to_owned(), phase));
    }
}

impl Chat {
    pub(crate) fn stopping(&self) -> bool {
        self.progress.pending_stop.is_some() || self.waiting("turn/interrupt")
    }

    pub fn phase(&self) -> Option<(Phase, u64)> {
        self.progress
            .resolve(
                self.busy,
                &self.turn,
                self.approvals.front(),
                !self.retry_status.is_empty(),
                &self.pending,
            )
            .map(|p| {
                (
                    p,
                    self.progress.last.unwrap_or(self.since).elapsed().as_secs(),
                )
            })
    }

    pub(crate) fn thread_phase(&self, id: &str) -> Option<Phase> {
        if id == self.active.id {
            return self.phase().map(|p| p.0);
        }
        self.background.iter().find(|s| s.active.id == id)?.phase()
    }

    pub(crate) fn quick_question(&self) -> Option<(usize, &Entry)> {
        let index = self.progress.question?;
        let e = self.entries.get(index)?;
        (self.busy
            && !self.turn.is_empty()
            && e.turn_id == self.turn
            && e.questions.is_some()
            && self.approvals.is_empty()
            && !self.stopping())
        .then_some((index, e))
    }

    pub(crate) fn choose_answer(&mut self, index: usize, picks: &[usize]) -> bool {
        let Some((current, e)) = self.quick_question() else {
            return false;
        };
        if index != current || self.echo.is_some() || !self.link_can_follow_up() {
            return false;
        }
        let Some(answer) = e
            .questions
            .as_deref()
            .and_then(|q| codex_link::questions::assemble(q, picks))
        else {
            return false;
        };
        if !self.check_send_route() {
            return false;
        }
        // Fixed choices are literal text. They must not dispatch a slash
        // command, resolve mentions, or carry an unfinished file attachment.
        let mut params = engine::turn_params(&self.active.id, "", "", &answer, &[]);
        params["clientUserMessageId"] = json!(self.echo_external(answer, Vec::new()));
        params["expectedTurnId"] = json!(self.turn);
        self.error.clear();
        self.rpc("turn/steer", params);
        self.link_ready = true;
        self.pending.contains_key(&self.serial)
    }

    // A choice or a peer owns its input independently of the PC composer.
    // Keep the row from dispatch through acceptance until Core materializes
    // the userMessage. The client id reconciles identical messages in order.
    pub(super) fn echo_external(&mut self, text: String, media: Vec<String>) -> String {
        let id = uuid::Uuid::new_v4().to_string();
        self.echo = Some((id.clone(), self.entries.len()));
        self.progress.external_echo = true;
        self.progress.choice_in_flight = self.progress.question.take();
        self.progress.last = Some(Instant::now());
        self.entries.push(Entry {
            id: id.clone(),
            body: text,
            media,
            user: true,
            born: Some(Instant::now()),
            ..Default::default()
        });
        id
    }

    pub fn sending_input(&self) -> bool {
        self.echo.is_some()
    }

    pub(super) fn echo_input(&mut self) {
        let id = uuid::Uuid::new_v4().to_string();
        self.echo = Some((id.clone(), self.entries.len()));
        self.progress = Progress::default();
        self.progress.last = Some(Instant::now());
        self.submitted = std::mem::take(&mut self.draft);
        self.submitted_images = std::mem::take(&mut self.images);
        self.entries.push(Entry {
            user: true,
            id,
            body: self.submitted.clone(),
            media: self.submitted_images.clone(),
            born: Some(Instant::now()),
            ..Default::default()
        });
    }

    pub(super) fn reject_echo(&mut self) {
        if let Some((_, i)) = &self.echo {
            self.search_dirty_from = self.search_dirty_from.min(*i);
        }
        if std::mem::take(&mut self.progress.external_echo) {
            if let Some(index) = self.progress.choice_in_flight.take()
                && self.progress.question.is_none()
                && self.echo.as_ref().is_some_and(|(id, i)| {
                    self.entries
                        .get(*i)
                        .is_some_and(|e| e.turn_id.is_empty() && e.id == *id)
                })
            {
                self.progress.question = Some(index);
            }
            reject(
                &mut self.echo,
                &mut self.entries,
                &mut String::new(),
                &mut Vec::new(),
            );
            return;
        }
        reject(
            &mut self.echo,
            &mut self.entries,
            &mut self.draft,
            &mut self.images,
        );
    }
}

// Remove only the unconfirmed local item. New typing and attachments survive.
pub(super) fn reject(
    echo: &mut Option<(String, usize)>,
    entries: &mut Vec<Entry>,
    draft: &mut String,
    images: &mut Vec<String>,
) {
    if let Some((id, i)) = echo.take()
        && entries
            .get(i)
            .is_some_and(|e| e.id == id && e.turn_id.is_empty())
    {
        let mut e = entries.remove(i);
        if !draft.is_empty() && !e.body.is_empty() {
            e.body.push('\n');
        }
        e.body.push_str(draft);
        *draft = e.body;
        e.media.append(images);
        *images = e.media;
    }
}

// Retain the complete protocol text for copy/search. Only the drawn prefix
// animates. Catch up after long frames, navigation and large bursts.
pub struct Reveal {
    shown: usize,
    frame: Instant,
    last: Instant,
}
impl Reveal {
    pub fn new(shown: usize) -> Self {
        let now = Instant::now();
        Self {
            shown,
            frame: now,
            last: now,
        }
    }
    pub fn arrive(&mut self) {
        self.last = Instant::now();
    }
    pub fn step(&mut self, body: &str) -> usize {
        let now = Instant::now();
        let dt = now.duration_since(self.frame).as_secs_f32();
        self.frame = now;
        if now.duration_since(self.last).as_millis() >= 125
            || dt >= 0.13
            || self.shown >= body.len()
        {
            self.shown = body.len();
        } else {
            let remaining = body.len() - self.shown;
            let n = ((remaining as f32 * (dt * 24.).min(1.)).ceil() as usize).max(1);
            self.shown =
                body.ceil_char_boundary((self.shown + n).max(body.len().saturating_sub(256)));
        }
        self.shown
    }
}

#[test]
fn reveal_is_unicode_safe_and_bounds_backlog() {
    let mut animation = Reveal::new(0);
    let body = "A😄代码".repeat(300);
    let mut prev = 0;
    for _ in 0..260 {
        let n = animation.step(&body);
        assert!(n >= prev && body.is_char_boundary(n) && body.len() - n <= 256);
        prev = n;
    }
    assert_eq!(prev, body.len());
}

#[tokio::test]
async fn document_only_send_can_retry_without_losing_new_typing_or_attachments() {
    let (engine, mut wire) = Engine::test_channel();
    let mut c = Chat::with_engine(engine, &Settings::default());
    c.ready = true;
    c.loaded = true;
    c.active.cwd = r"C:\workspace".into();
    c.active.id = "thread".into();
    c.images = vec![r"C:\docs\one.pdf".into(), r"C:\docs\two.csv".into()];
    let original = c.images.clone();
    c.send();
    let packet = wire.try_recv().unwrap();
    assert!(c.entries.last().unwrap().body.is_empty());
    assert_eq!(c.entries.last().unwrap().media, original);
    assert_eq!(packet["params"]["input"].as_array().unwrap().len(), 1);
    assert_eq!(packet["params"]["input"][0]["type"], "text");
    c.draft = "New text".into();
    c.images.push(r"C:\new.txt".into());
    c.receive_packet(
        &Context::default(),
        json!({"id":packet["id"],"error":{"message":"rejected"}}),
    );
    assert_eq!(c.draft, "New text");
    assert_eq!(
        c.images,
        [r"C:\docs\one.pdf", r"C:\docs\two.csv", r"C:\new.txt"]
    );
    c.images
        .extend((0..14).map(|i| format!(r"C:\extra-{i}.txt")));
    c.send();
    assert_eq!(c.images.len(), 17);
    assert!(!c.error.is_empty());
    assert!(wire.try_recv().is_err());
    c.images.truncate(3);
    c.send();
    let retry = wire.try_recv().unwrap();
    assert_eq!(
        retry["params"]["input"][0]["text"],
        "New text\n@\"C:\\docs\\one.pdf\"\n@\"C:\\docs\\two.csv\"\n@\"C:\\new.txt\""
    );
}

#[tokio::test]
async fn optimistic_send_reconciles_and_preserves_the_next_draft() {
    let (engine, mut wire) = Engine::test_channel();
    let mut c = Chat::with_engine(engine, &Settings::default());
    c.ready = true;
    c.loaded = true;
    c.active.cwd = r"C:\sample".into();
    c.active.id = "thread".into();
    c.draft = "hello".into();
    c.submit(false);
    assert!(c.draft.is_empty());
    assert_eq!(c.entries[0].body, "hello");
    assert_eq!(c.phase().unwrap().0, Phase::Sending);
    let ctx = Context::default();
    let packet = wire.try_recv().unwrap();
    c.draft = "hello".into();
    c.receive_packet(
        &ctx,
        json!({"id":packet["id"],"result":{"turn":{"id":"turn"}}}),
    );
    assert_eq!(c.draft, "hello");
    assert_eq!(c.phase().unwrap().0, Phase::Waiting);
    for method in ["item/started", "item/completed"] {
        c.dispatch_packet(&ctx,json!({"method":method,"params":{"threadId":"thread","turnId":"turn","item":{"type":"userMessage","id":"m","clientId":packet["params"]["clientUserMessageId"],"content":[{"type":"text","text":"hello"}]}}}));
    }
    assert_eq!(c.entries.len(), 1);
    assert_eq!(c.entries[0].id, "m");
    c.dispatch_packet(&ctx,json!({"method":"item/started","params":{"threadId":"thread","turnId":"turn","item":{"type":"reasoning","id":"r"}}}));
    assert_eq!(c.phase().unwrap().0, Phase::Thinking);
    c.steer();
    let packet = wire.try_recv().unwrap();
    c.draft = "world".into();
    c.receive_packet(
        &ctx,
        json!({"id":packet["id"],"error":{"message":"rejected"}}),
    );
    assert_eq!(c.draft, "hello\nworld");
    assert_eq!(c.entries.len(), 1);
    assert!(c.busy);
}

#[tokio::test]
async fn live_answers_are_literal_turn_bound_and_never_take_the_draft() {
    let (engine, mut wire) = Engine::test_channel();
    let mut c = Chat::with_engine(engine, &Settings::default());
    c.ready = true;
    c.loaded = true;
    c.busy = true;
    c.turn = "t".into();
    c.active.id = "a".into();
    c.draft = "unsent note".into();
    c.images = vec!["C:/my-file.pdf".into()];
    let ctx = Context::default();
    let item = json!({"id":"ask","type":"agentMessage","delivery":"async","phase":"final_answer",
        "text":"Drink?\n- Tea\n- /stop","questions":[{"title":"Drink?","options":["Tea","/stop"]}]});
    let msg = |thread: &str, turn: &str| json!({"method":"item/completed","params":{"threadId":thread,"turnId":turn,"item":item}});
    c.dispatch_packet(&ctx, msg("wrong", "t"));
    c.dispatch_packet(&ctx, msg("a", "old"));
    assert!(c.quick_question().is_none());
    c.dispatch_packet(&ctx, msg("a", "t"));
    let (at, _) = c.quick_question().unwrap();
    assert_eq!(c.thread_phase("a"), Some(Phase::Answer));
    assert!(!c.choose_answer(at, &[3]));
    c.approvals.push_back(json!({"id":1}));
    assert_eq!(c.phase().unwrap().0, Phase::Approval);
    assert!(!c.choose_answer(at, &[0]));
    c.approvals[0]["method"] = json!("item/tool/requestUserInput");
    assert_eq!(c.phase().unwrap().0, Phase::Answer);
    assert!(c.quick_question().is_none());
    c.approvals.clear();
    assert!(c.choose_answer(at, &[1]));
    assert!(!c.choose_answer(at, &[1]));
    let call = wire.try_recv().unwrap();
    assert!(wire.try_recv().is_err());
    assert_eq!(call["method"], "turn/steer");
    assert_eq!(call["params"]["expectedTurnId"], "t");
    assert_eq!(
        call["params"]["input"],
        json!([{"type":"text","text":"/stop","text_elements":[]}])
    );
    assert_eq!(c.draft, "unsent note");
    assert_eq!(c.images, ["C:/my-file.pdf"]);
    assert_eq!(c.phase().unwrap().0, Phase::Sending);
    c.dispatch_packet(&ctx, json!({"id":call["id"],"error":{"message":"expired"}}));
    assert_eq!(c.draft, "unsent note");
    assert_eq!(c.images, ["C:/my-file.pdf"]);
    assert_eq!(c.quick_question().unwrap().0, at);
    c.reset("C:/other".into());
    assert_eq!(c.thread_phase("a"), Some(Phase::Answer));
    assert!(c.quick_question().is_none());
    c.activate(0);
    assert!(c.choose_answer(at, &[0]));
    let retry = wire.try_recv().unwrap();
    c.dispatch_packet(&ctx, json!({"id":retry["id"],"result":{"turnId":"t"}}));
    c.dispatch_packet(&ctx, msg("a", "t"));
    assert!(c.quick_question().is_none());
    assert_eq!(c.draft, "unsent note");
    assert_eq!(c.images, ["C:/my-file.pdf"]);
    assert_eq!(c.entries.iter().filter(|e| e.user).count(), 1);
    c.dispatch_packet(&ctx,json!({"method":"turn/completed","params":{"threadId":"a","turn":{"id":"t","status":"interrupted"}}}));
    assert!(c.quick_question().is_none());
    assert_eq!(c.thread_phase("a"), None);
    assert!(!c.choose_answer(at, &[0]));
}

#[test]
fn active_turn_phase_does_not_flicker_back_to_waiting_between_items() {
    let mut p = Progress::default();
    p.observe("turn/started", &json!({"turn":{"id":"t1"}}));
    assert_eq!(p.phase, Phase::Waiting);
    p.observe(
        "item/started",
        &json!({"item":{"id":"u1","type":"userMessage"}}),
    );
    p.observe(
        "item/completed",
        &json!({"item":{"id":"u1","type":"userMessage"}}),
    );
    assert_eq!(p.phase, Phase::Waiting);

    p.observe(
        "item/started",
        &json!({"item":{"id":"r1","type":"reasoning"}}),
    );
    assert_eq!(p.phase, Phase::Thinking);
    p.observe(
        "item/completed",
        &json!({"item":{"id":"r1","type":"reasoning"}}),
    );
    assert_eq!(p.phase, Phase::Thinking);

    p.observe(
        "item/started",
        &json!({"item":{"id":"cmd1","type":"commandExecution"}}),
    );
    p.observe(
        "item/started",
        &json!({"item":{"id":"cmd2","type":"commandExecution"}}),
    );
    assert_eq!(p.phase, Phase::Tool);
    // Completing one concurrent tool keeps Tool while the second tool is still active.
    p.observe(
        "item/completed",
        &json!({"item":{"id":"cmd1","type":"commandExecution"}}),
    );
    assert_eq!(p.phase, Phase::Tool);
    // Mid-turn steer userMessage does not overwrite active Tool phase.
    p.observe(
        "item/started",
        &json!({"item":{"id":"u2","type":"userMessage"}}),
    );
    p.observe(
        "item/completed",
        &json!({"item":{"id":"u2","type":"userMessage"}}),
    );
    assert_eq!(p.phase, Phase::Tool);
    // Completing the last tool returns to Thinking, never Waiting.
    p.observe(
        "item/completed",
        &json!({"item":{"id":"cmd2","type":"commandExecution"}}),
    );
    assert_eq!(p.phase, Phase::Thinking);

    p.observe(
        "item/started",
        &json!({"item":{"id":"msg1","type":"agentMessage"}}),
    );
    assert_eq!(p.phase, Phase::Writing);
}
