use super::*;
use std::borrow::Cow;

// Presentation only. Children are appended in first-observed order, with
// duplicate activity and list events merged by their engine thread ID.
// The roster must never replace an ID, role, tool argument or model input.
const NAMES: &[(&str, &str)] = &[
    ("奥特曼", "Sam Altman"),
    ("马斯克", "Elon Musk"),
    ("图灵", "Alan Turing"),
    ("李飞飞", "Fei-Fei Li"),
    ("辛顿", "Geoffrey Hinton"),
    ("黄仁勋", "Jensen Huang"),
    ("吴恩达", "Andrew Ng"),
    ("哈萨比斯", "Demis Hassabis"),
    ("苏茨克维", "Ilya Sutskever"),
    ("杨立昆", "Yann LeCun"),
    ("本吉奥", "Yoshua Bengio"),
    ("卡帕西", "Andrej Karpathy"),
    ("香农", "Claude Shannon"),
    ("麦卡锡", "John McCarthy"),
    ("明斯基", "Marvin Minsky"),
    ("西蒙", "Herbert Simon"),
    ("萨顿", "Richard Sutton"),
    ("西尔弗", "David Silver"),
    ("霍普菲尔德", "John Hopfield"),
    ("阿莫代伊", "Dario Amodei"),
    ("王小川", "Wang Xiaochuan"),
    ("梁文锋", "Liang Wenfeng"),
    ("周志华", "Zhou Zhihua"),
    ("姚期智", "Andrew Yao"),
];

impl Chat {
    pub(crate) fn agent_alias(index: usize) -> Cow<'static, str> {
        let (zh, en) = NAMES[index % NAMES.len()];
        let name = if crate::i18n::english() { en } else { zh };
        let round = index / NAMES.len();
        if round == 0 {
            Cow::Borrowed(name)
        } else {
            Cow::Owned(format!("{name} #{}", round + 1))
        }
    }

    pub(crate) fn agent_index(&self, id: &str) -> Option<usize> {
        self.children.iter().position(|child| child.id == id)
    }

    // Format once, when ingesting an activity. Live events and history
    // use the same label for search, the transcript and remote clients.
    pub(crate) fn parse_entry(&self, item: &Value, turn: &str) -> Option<Entry> {
        let mut entry = Entry::in_project(item, turn, self.media_project())?;
        let id = match item["type"].as_str() {
            Some("subAgentActivity") => item["agentThreadId"].as_str(),
            Some("collabAgentToolCall") => {
                match item["receiverThreadIds"].as_array().map(Vec::as_slice) {
                    Some([one]) => one.as_str(),
                    _ => None,
                }
            }
            _ => return Some(entry),
        };
        if let Some(i) = id.and_then(|id| self.agent_index(id)) {
            entry.agent_slot = Some(i);
            let name = Self::agent_alias(i);
            if item["type"] == "subAgentActivity" {
                let path = item["agentPath"]
                    .as_str()
                    .unwrap_or("")
                    .trim_start_matches("/root/");
                entry.label = name.into_owned();
                if !path.is_empty() && path != entry.label {
                    entry.label.push_str(" · ");
                    entry.label.push_str(path);
                }
            } else {
                entry.label = format!("{name} · {}", entry.label);
            }
        }
        Some(entry)
    }

    // Clients may receive both a collab call and an activity for one child.
    // Remember the identity across the two formats, never count a call twice.
    pub(crate) fn observe_agent(
        &mut self,
        id: &str,
        name: &str,
        task: &str,
        status: &str,
        spawn: bool,
    ) {
        if id.is_empty() || id == self.active.id {
            return;
        }
        let new = self.child_threads.insert(id.into());
        let index = self
            .children
            .iter()
            .position(|a| a.id == id)
            .unwrap_or_else(|| {
                self.children.push(Thread {
                    id: id.into(),
                    ..Default::default()
                });
                self.children.len() - 1
            });
        let child = &mut self.children[index];
        if !name.is_empty() {
            child.agent = name.trim_start_matches("/root/").chars().take(90).collect();
        }
        if !task.is_empty() {
            child.title = task.chars().take(256).collect();
        }
        let state = match status {
            "pendingInit" | "started" | "interacted" | "running" | "active" => "active",
            "systemError" | "failed" | "errored" | "notFound" => "failed",
            "completed" => "completed",
            "interrupted" => "interrupted",
            "shutdown" | "idle" | "notLoaded"
                if child.status == "active" || child.status.is_empty() =>
            {
                "idle"
            }
            _ => "",
        };
        if !state.is_empty() {
            child.status = state.into();
        }
        if matches!(state, "completed" | "failed" | "interrupted" | "idle") {
            self.delegates.remove(id);
        } else if new && spawn {
            self.delegates.entry(id.into()).or_default();
        }
    }
    pub(super) fn observe_agent_item(&mut self, item: &Value, live: bool) {
        match item["type"].as_str() {
            Some("subAgentActivity") => {
                let kind = item["kind"].as_str().unwrap_or_default();
                self.observe_agent(
                    item["agentThreadId"].as_str().unwrap_or_default(),
                    item["agentPath"].as_str().unwrap_or_default(),
                    "",
                    kind,
                    live && kind == "started",
                );
            }
            Some("collabAgentToolCall") => {
                let spawned = item["tool"] == "spawnAgent";
                for id in item["receiverThreadIds"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                {
                    let state = item["agentsStates"][id]["status"]
                        .as_str()
                        .unwrap_or(if spawned { "running" } else { "" });
                    let task = if spawned {
                        item["prompt"].as_str().unwrap_or_default()
                    } else {
                        ""
                    };
                    self.observe_agent(id, "", task, state, live && spawned);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn aliases_follow_threads_across_spawn_replay_and_late_updates() {
        let (engine, _wire) = Engine::test_channel();
        let mut chat = Chat::with_engine(engine, &Settings::default());
        chat.active.id = "parent".into();
        let spawn = json!({"id":"call","type":"collabAgentToolCall","tool":"spawnAgent","receiverThreadIds":["A"],"prompt":"inspect logs"});
        let first = json!({"id":"event","type":"subAgentActivity","kind":"started","agentThreadId":"A","agentPath":"/root/logs"});
        chat.observe_agent_item(&spawn, true);
        chat.observe_agent("B", "test", "", "active", true);
        chat.observe_agent_item(&first, false);
        chat.observe_agent("C", "audit", "", "completed", false);
        chat.observe_agent_item(&spawn, false);
        assert_eq!(chat.children.len(), 3);
        for (i, id) in ["A", "B", "C"].iter().enumerate() {
            assert_eq!(chat.agent_index(id), Some(i));
        }
        assert_eq!(
            &NAMES[..3],
            &[
                ("奥特曼", "Sam Altman"),
                ("马斯克", "Elon Musk"),
                ("图灵", "Alan Turing")
            ]
        );
        let alias = Chat::agent_alias(0);
        let entry = chat.parse_entry(&first, "t").unwrap();
        assert_eq!(entry.label, format!("{alias} · logs"));
        assert_eq!(entry.agent_slot, Some(0));
        assert!(
            chat.parse_entry(&spawn, "t")
                .unwrap()
                .label
                .starts_with(alias.as_ref())
        );
        assert_eq!(chat.children[0].title, "inspect logs");
        assert_eq!(chat.children[0].agent, "logs");
        assert!(entry.body.ends_with('A'));
        assert_eq!(chat.agent_index("missing"), None);
        let n = NAMES.len() * 3;
        assert_eq!(
            (0..n)
                .map(Chat::agent_alias)
                .collect::<std::collections::HashSet<_>>()
                .len(),
            n
        );
    }

    #[tokio::test]
    async fn switching_to_the_current_task_preserves_tracking_and_outcome() {
        let (engine, _wire) = Engine::test_channel();
        let mut chat = Chat::with_engine(engine, &Settings::default());
        chat.active.id = "one".into();
        chat.notify(
            json!({"method":"turn/started","params":{"threadId":"one","turn":{"id":"turn"}}}),
        );
        assert!(chat.tracked);
        chat.reset(String::new());
        assert!(!chat.tracked);
        assert_eq!(chat.outcome("one"), Some(Outcome::Running));
        let i = chat
            .background
            .iter()
            .position(|s| s.active.id == "one")
            .unwrap();
        chat.activate(i);
        assert!(chat.tracked);
        chat.notify(json!({"method":"turn/completed","params":{"threadId":"one","turn":{"id":"turn","status":"completed"}}}));
        assert!(chat.tracked);
        assert_eq!(chat.outcome("one"), Some(Outcome::Finished));
        chat.acknowledge_finished();
        assert_eq!(chat.outcome("one"), None);
        assert!(!chat.tracked);
        chat.notify(json!({"method":"turn/completed","params":{"threadId":"one","turn":{"id":"turn","status":"completed"}}}));
        assert_eq!(chat.outcome("one"), None);
    }

    #[tokio::test]
    async fn history_never_creates_badges_and_only_viewed_results_clear() {
        let (engine, _wire) = Engine::test_channel();
        let mut chat = Chat::with_engine(engine, &Settings::default());
        let ctx = Context::default();
        chat.active.id = "work".into();
        chat.notify(
            json!({"method":"turn/started","params":{"threadId":"work","turn":{"id":"t"}}}),
        );
        chat.acknowledge_finished();
        assert!(chat.tracked);
        chat.reset(String::new());
        chat.dispatch_packet(&ctx,json!({"method":"turn/completed","params":{"threadId":"work","turn":{"id":"t","status":"completed"}}}));
        for i in 0..8 {
            let id = format!("past{i}");
            chat.response(
                "thread/read",
                &json!({"thread":{"id":id,"turns":[{"id":"prev","status":"completed"}]}}),
            );
            chat.acknowledge_finished();
            assert_eq!(chat.outcome(&id), None);
            assert_eq!(chat.outcome("work"), Some(Outcome::Finished));
        }
        chat.activate(0);
        chat.acknowledge_finished();
        assert_eq!(chat.outcome("work"), None);
        assert!(!chat.tracked);
    }

    #[tokio::test]
    async fn children_keep_their_identity_and_only_live_work_is_interrupted() {
        let (engine, mut wire) = Engine::test_channel();
        let mut chat = Chat::with_engine(engine, &Settings::default());
        chat.active.id = "parent".into();
        chat.turn = "t1".into();
        chat.busy = true;
        chat.notify(json!({"method":"item/completed","params":{"threadId":"parent","turnId":"t1","item":{"id":"1","type":"subAgentActivity","kind":"started","agentPath":"/root/scan","agentThreadId":"A"}}}));
        chat.notify(
            json!({"method":"turn/started","params":{"threadId":"A","turn":{"id":"child-turn"}}}),
        );
        chat.observe_agent_item(&json!({"type":"collabAgentToolCall","tool":"spawnAgent","receiverThreadIds":["A"],"prompt":"inspect logs"}),true);
        chat.observe_agent("B", "done", "", "completed", false);
        assert_eq!(chat.children.len(), 2);
        assert_eq!(chat.children[0].agent, "scan");
        assert_eq!(chat.children[0].title, "inspect logs");
        assert_eq!(chat.outcome("parent"), Some(Outcome::Running));
        chat.notify(json!({"method":"item/commandExecution/requestApproval","id":42,"params":{"threadId":"A","turnId":"child-turn"}}));
        assert_eq!(chat.outcome("parent"), Some(Outcome::Review));
        chat.notify(
            json!({"method":"serverRequest/resolved","params":{"threadId":"A","requestId":42}}),
        );
        assert!(chat.approvals.is_empty());
        chat.stop();
        let interrupted = std::iter::from_fn(|| wire.try_recv().ok())
            .filter(|r| r["method"] == "turn/interrupt")
            .map(|r| r["params"].clone())
            .collect::<Vec<_>>();
        assert_eq!(
            interrupted,
            [
                json!({"threadId":"A","turnId":"child-turn"}),
                json!({"threadId":"parent","turnId":"t1"})
            ]
        );
        for (status, expected) in [
            ("interrupted", None),
            ("completed", Some(Outcome::Finished)),
            ("failed", Some(Outcome::Error)),
        ] {
            chat.turn = "t1".into();
            chat.busy = true;
            chat.notify(json!({"method":"turn/completed","params":{"threadId":"parent","turn":{"id":"t1","status":status}}}));
            assert_eq!(chat.outcome("parent"), expected);
        }
    }
}
