//! Interpret a terminal event once, identically for history and live sessions.
//! Keep the marker in the transcript so it follows the document across tab swaps.
use super::*;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Reply {
    #[default]
    None,
    Progress,
    Final,
    Text,
}
impl Reply {
    pub(super) fn parse(item: &Value) -> Self {
        // The protocol also stamps asynchronous questions and progress
        // notifications as final_answer. They do not end an active turn.
        if item["delivery"] == "async" {
            return Self::Progress;
        }
        match item["phase"].as_str() {
            Some("commentary") => Self::Progress,
            Some("final_answer" | "finalAnswer") => Self::Final,
            _ => Self::Text,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TurnEnd {
    Interrupted,
    Failed,
    MissingReply,
}

pub(super) fn seal(
    entries: &mut Vec<Entry>,
    turn: &Value,
    fallback: Option<u64>,
    previous_error: &str,
) -> Option<TurnEnd> {
    let id = turn["id"].as_str().unwrap_or_default();
    let status = turn["status"].as_str()?;
    if status == "inProgress" {
        return None;
    }
    let elapsed = turn["durationMs"].as_u64().map(|ms| ms / 1000).or(fallback);
    if entries
        .last()
        .is_some_and(|e| e.turn_id == id && e.end.is_some())
    {
        entries.pop();
    }
    let mut request = false;
    let mut artifact = false;
    let mut final_reply = None;
    let mut legacy = None;
    for e in entries.iter_mut().rev().take_while(|e| e.turn_id == id) {
        if e.running {
            e.running = false;
            e.size = None;
        }
        request |= e.user;
        // A viewed file or a screenshot from a tool is intermediate work.
        // Keep media-only generations valid as final responses.
        artifact |= !e.user
            && !e.failed
            && e.activity.is_none()
            && e.reply != Reply::Progress
            && !e.media.is_empty();
        if e.reply == Reply::None || e.body.trim().is_empty() {
            continue;
        }
        match e.reply {
            Reply::Progress => request = true,
            Reply::Final if final_reply.is_none() => final_reply = Some(e),
            Reply::Text if legacy.is_none() => legacy = Some(e),
            _ => {}
        }
    }
    let kind = match status {
        "failed" => TurnEnd::Failed,
        "interrupted" => TurnEnd::Interrupted,
        "completed" => {
            // Older providers omit phase entirely. Their normal text and
            // media-only responses are valid, as are standalone maintenance turns.
            if let Some(answer) = final_reply.or(legacy) {
                answer.elapsed = elapsed;
                answer.size = None;
                return None;
            }
            if !request || artifact {
                return None;
            }
            TurnEnd::MissingReply
        }
        _ => return None,
    };
    let failed = kind == TurnEnd::Failed;
    let label = if failed && turn["error"].is_null() && !previous_error.is_empty() {
        previous_error.to_owned()
    } else if failed || !turn["error"].is_null() {
        error_message(&turn["error"])
    } else {
        String::new()
    };
    entries.push(Entry {
        id: if failed { "turn-error" } else { "turn-end" }.into(),
        turn_id: id.into(),
        end: Some(kind),
        label,
        elapsed,
        failed,
        born: fallback.map(|_| Instant::now()),
        ..Default::default()
    });
    Some(kind)
}

impl Chat {
    pub(crate) fn can_continue(&self) -> bool {
        self.entries.last().is_some_and(|e| e.end.is_some())
            && !self.busy
            && self.ready
            && self.loading.is_none()
            && !self.active.id.is_empty()
            && self.active.accepts_input != Some(false)
            && self.approvals.is_empty()
            && self.queued.is_empty()
            && !self.managing(&self.active.id)
    }

    // Recovery is always an editable follow-up. Never replay a tool, grant
    // permission, replace a draft or submit a message on a terminal event.
    pub(crate) fn prepare_continuation(&mut self) {
        if self.can_continue() && self.draft.is_empty() && self.images.is_empty() {
            let prompt = if crate::i18n::english() {
                "Continue from the last turn. Check existing results before taking any further action. Avoid repeating completed steps and report the outcome."
            } else {
                "请接着上一轮继续。先核对已执行的操作和结果，避免重复执行，再完成剩余工作并说明结果。"
            };
            self.draft.push_str(prompt);
        }
    }
}

#[cfg(test)]
mod turn_recovery_tests {
    use super::*;

    fn interrupted_turn() -> Value {
        json!({"id":"t","status":"interrupted","durationMs":19860,"items":[
            {"type":"userMessage","id":"user","content":[{"type":"text","text":"Check the build"}]},
            {"type":"agentMessage","id":"progress","phase":"commentary","text":"I will check the build."},
            {"type":"commandExecution","id":"shell","command":"pwsh -c 'echo ok'","exitCode":0,"status":"completed"}
        ]})
    }

    #[tokio::test]
    async fn interrupted_after_successful_command_is_not_a_finished_answer() {
        let (engine, mut wire) = Engine::test_channel();
        let mut c = Chat::with_engine(engine, &Settings::default());
        c.ready = true;
        c.active.id = "chat".into();
        let turn = interrupted_turn();
        c.notify(json!({"method":"turn/started","params":{"threadId":"chat","turn":{"id":"t"}}}));
        for item in turn["items"].as_array().unwrap() {
            c.notify(json!({"method":"item/completed","params":{"threadId":"chat","turnId":"t","item":item}}));
        }
        c.notify(json!({"method":"turn/completed","params":{"threadId":"chat","turn":turn}}));
        assert!(!c.busy);
        assert_eq!(c.outcome("chat"), Some(Outcome::Stopped));
        assert_eq!(
            c.entries[1].elapsed, None,
            "commentary is not a final reply"
        );
        assert!(!c.entries[2].failed && !c.entries[2].running);
        assert_eq!(c.entries.len(), 4);
        assert_eq!(c.entries[3].elapsed, Some(19));
        c.response(
            "thread/read",
            &json!({"thread":{"id":"chat","turns":[turn]}}),
        );
        assert_eq!(c.entries[1].elapsed, None);
        assert_eq!(c.entries.len(), 4);
        assert_eq!(c.entries[3].elapsed, Some(19));
        assert_eq!(c.entries[3].end, Some(TurnEnd::Interrupted));
        assert!(c.can_continue());
        c.draft = "my unsent message".into();
        c.prepare_continuation();
        assert_eq!(c.draft, "my unsent message");
        c.draft.clear();
        c.images.push("unsent.png".into());
        c.prepare_continuation();
        assert!(c.draft.is_empty());
        c.images.clear();
        c.approvals.push_back(json!({"id":1}));
        c.prepare_continuation();
        assert!(c.draft.is_empty());
        c.approvals.clear();
        c.prepare_continuation();
        assert!(!c.busy && !c.draft.is_empty());
        assert!(
            std::iter::from_fn(|| wire.try_recv().ok())
                .all(|packet| packet["method"] != "turn/start")
        );
    }

    #[tokio::test]
    async fn an_early_stop_is_delivered_once_to_the_announced_turn_only() {
        for announced in ["first", "second"] {
            let (engine, mut wire) = Engine::test_channel();
            let mut c = Chat::with_engine(engine, &Settings::default());
            c.ready = true;
            c.busy = true;
            c.active.id = "chat".into();
            c.response("turn/start", &json!({"turn":{"id":"first"}}));
            c.stop();
            c.stop();
            assert!(c.stopping());
            assert!(
                std::iter::from_fn(|| wire.try_recv().ok())
                    .all(|p| p["method"] != "turn/interrupt")
            );
            c.notify(json!({"method":"turn/started","params":{"threadId":"chat","turn":{"id":announced}}}));
            let stops: Vec<_> = std::iter::from_fn(|| wire.try_recv().ok())
                .filter(|p| p["method"] == "turn/interrupt")
                .collect();
            assert_eq!(stops.len(), usize::from(announced == "first"));
            assert_eq!(c.turn, "first");
            assert!(c.stopping());
            assert_eq!(c.progress.awaiting_start, announced != "first");
            // A delayed start for a different turn must neither consume the
            // stop nor redirect it. If the actual start frame was missed, a
            // matching model event should flush the stop exactly once.
            for turn in ["second", "first", "first"] {
                c.notify(json!({"method":"item/agentMessage/delta","params":{"threadId":"chat","turnId":turn,"itemId":"answer","delta":"ok"}}));
                assert_eq!(
                    c.progress.awaiting_start,
                    announced != "first" && turn != "first"
                );
            }
            let late = std::iter::from_fn(|| wire.try_recv().ok())
                .filter(|p| p["method"] == "turn/interrupt")
                .collect::<Vec<_>>();
            assert_eq!(late.len() + stops.len(), 1);
            assert_eq!(
                stops.iter().chain(late.iter()).next().unwrap()["params"]["turnId"],
                "first"
            );
        }
    }

    #[tokio::test]
    async fn only_a_matching_live_stop_request_is_attributed() {
        let (engine, _wire) = Engine::test_channel();
        let mut c = Chat::with_engine(engine, &Settings::default());
        c.ready = true;
        c.active.id = "chat".into();
        for id in ["link", "unknown"] {
            c.notify(
                json!({"method":"turn/started","params":{"threadId":"chat","turn":{"id":id}}}),
            );
            if id == "link" {
                c.stop_via_link();
            }
            c.notify(json!({"method":"turn/completed","params":{"threadId":"chat","turn":{"id":id,"status":"interrupted"}}}));
            let last = c.entries.last().unwrap();
            assert_eq!(last.end, Some(TurnEnd::Interrupted));
            assert_eq!(last.label.contains("Link"), id == "link");
        }
    }

    #[test]
    fn tool_previews_and_async_updates_do_not_replace_the_final_answer() {
        let mut turn = interrupted_turn();
        turn["status"] = json!("completed");
        let path = std::env::temp_dir().join("turn-preview.png");
        let request = Entry::parse(&turn["items"][0], "t").unwrap();
        let mut rows = vec![request];
        for item in [
            json!({"type":"agentMessage","id":"ask","phase":"final_answer",
                   "delivery":"async","text":"Choose","questions":[{"title":"Choose","options":["A","B"]}]}),
            json!({"type":"agentMessage","id":"update","delivery":"async","text":"Checking"}),
            json!({"type":"imageView","id":"view","path":path}),
            json!({"type":"mcpToolCall","id":"tool","tool":"display","status":"completed"}),
        ] {
            let mut row = Entry::parse(&item, "t").unwrap();
            if item["type"] == "mcpToolCall" {
                row.media.push("tool-preview.jpg".into());
            } else if item["type"] == "imageView" {
                assert_eq!(row.media.len(), 1);
            }
            rows.push(row);
            assert_eq!(
                seal(&mut rows, &turn, None, ""),
                Some(TurnEnd::MissingReply),
                "{item}"
            );
            assert_eq!(rows.pop().unwrap().end, Some(TurnEnd::MissingReply));
            assert!(rows.iter().all(|e| e.elapsed.is_none()));
        }
        let picture = json!({"type":"imageGeneration","id":"picture","savedPath":path});
        rows.push(Entry::parse(&picture, "t").unwrap());
        assert_eq!(seal(&mut rows, &turn, None, ""), None);
        rows.pop();
        rows.push(
            Entry::parse(
                &json!({"type":"agentMessage","id":"finished",
            "phase":"finalAnswer","text":"Done"}),
                "t",
            )
            .unwrap(),
        );
        assert_eq!(seal(&mut rows, &turn, None, ""), None);
        assert_eq!(rows.pop().unwrap().elapsed, Some(19));
        assert!(rows.iter().all(|e| e.elapsed.is_none()));
    }

    #[test]
    fn only_finished_answers_receive_a_duration() {
        let mut turn = interrupted_turn();
        turn["status"] = json!("completed");
        let mut rows = turn["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|item| Entry::parse(item, "t"))
            .collect();
        assert_eq!(
            seal(&mut rows, &turn, None, ""),
            Some(TurnEnd::MissingReply)
        );
        assert_eq!(rows[1].elapsed, None);
        assert_eq!(
            seal(&mut rows, &turn, None, ""),
            Some(TurnEnd::MissingReply)
        );
        assert_eq!(rows.len(), 4);
        rows.pop();
        for phase in [json!("final_answer"), json!("finalAnswer"), Value::Null] {
            let reply = json!({"type":"agentMessage","id":"final","text":"The build passed.","phase":phase});
            rows.push(Entry::parse(&reply, "t").unwrap());
            assert_eq!(seal(&mut rows, &turn, None, ""), None);
            assert_eq!(rows.pop().unwrap().elapsed, Some(19));
            assert_eq!(rows[1].elapsed, None);
        }
        rows.push(Entry {
            turn_id: "t".into(),
            media: vec!["done.jpg".into()],
            ..Default::default()
        });
        assert_eq!(seal(&mut rows, &turn, None, ""), None);
        turn["status"] = json!("failed");
        assert_eq!(
            seal(&mut rows, &turn, None, "network error"),
            Some(TurnEnd::Failed)
        );
        assert_eq!(rows.last().unwrap().label, "network error");
        assert_eq!(rows[1].elapsed, None);
    }

    #[tokio::test]
    async fn background_stop_is_scoped_and_cannot_resume_a_different_chat() {
        let (engine, _wire) = Engine::test_channel();
        let mut c = Chat::with_engine(engine, &Settings::default());
        c.ready = true;
        c.active.id = "first".into();
        c.notify(json!({"method":"turn/started","params":{"threadId":"first","turn":{"id":"t"}}}));
        c.notify(json!({"method":"item/completed","params":{"threadId":"first","turnId":"t","item":{"type":"agentMessage","id":"msg","phase":"commentary","text":"Checking..."}}}));
        c.reset(String::new());
        c.active.id = "second".into();
        let completed = json!({"method":"turn/completed","params":{"threadId":"first","turn":{"id":"t","status":"completed"}}});
        c.dispatch_packet(&Context::default(), completed);
        assert_eq!(c.outcome("first"), Some(Outcome::Stopped));
        assert!(c.entries.is_empty() && !c.can_continue());
        c.activate(0);
        assert!(c.can_continue());
        assert_eq!(c.entries.last().unwrap().end, Some(TurnEnd::MissingReply));
    }
}
