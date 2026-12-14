use super::*;

impl Chat {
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
            ("interrupted", Outcome::Stopped),
            ("completed", Outcome::Finished),
            ("failed", Outcome::Error),
        ] {
            chat.notify(json!({"method":"turn/completed","params":{"threadId":"parent","turn":{"id":"t1","status":status}}}));
            assert_eq!(chat.outcome("parent"), Some(expected));
        }
    }
}
