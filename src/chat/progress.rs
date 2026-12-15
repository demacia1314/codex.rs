//! Immediate local echo, protocol-driven status and bounded stream animation.
use super::*;

#[derive(Default, Clone, Copy, PartialEq, Debug)]
pub enum Phase {
    Preparing,
    Sending,
    #[default]
    Waiting,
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
    pub(super) idle_since: Option<Instant>,
    pub(super) probe: Option<(u64, String)>,
    last: Option<Instant>,
    // The start RPC can return a reserved ID before the core accepts interrupts.
    pub(super) awaiting_start: bool,
    pub(super) pending_stop: Option<(String, &'static str)>,
    // Only report a request sent by this client for this exact turn.
    pub(super) stop_request: Option<(String, &'static str)>,
}

impl Progress {
    pub(super) fn observe(&mut self, method: &str, p: &Value) {
        use Phase::*;
        let phase = match method {
            "turn/started" => Waiting,
            "item/started" => match p["item"]["type"].as_str() {
                Some("reasoning") => Thinking,
                Some("agentMessage" | "userMessage" | "plan") => Waiting,
                Some(
                    "commandExecution"
                    | "mcpToolCall"
                    | "dynamicToolCall"
                    | "collabAgentToolCall"
                    | "webSearch"
                    | "fileChange"
                    | "imageGeneration",
                ) => Tool,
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
            "item/completed" => Waiting,
            _ => return,
        };
        self.phase = phase;
        self.last = Some(Instant::now());
    }
}

impl Chat {
    pub(crate) fn stopping(&self) -> bool {
        self.progress.pending_stop.is_some() || self.waiting("turn/interrupt")
    }

    pub fn phase(&self) -> Option<(Phase, u64)> {
        use Phase::*;
        if !self.busy {
            return None;
        }
        let phase = if !self.approvals.is_empty() {
            Approval
        } else if self.stopping() {
            Stopping
        } else if !self.retry_status.is_empty() {
            Retry
        } else if self.waiting("turn/start") || self.waiting("turn/steer") {
            Sending
        } else if self.turn.is_empty() {
            Preparing
        } else {
            self.progress.phase
        };
        Some((
            phase,
            self.progress.last.unwrap_or(self.since).elapsed().as_secs(),
        ))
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
