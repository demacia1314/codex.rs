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

/// Structured, allowlisted turn failure categories matching Android's
/// `TurnFailure` and Link's `transcript.rs` / `pocket/app.js`.
/// Never forward raw provider bodies, URLs, credentials or local paths.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FailureReason {
    Auth,
    Access,
    Limit,
    Rate,
    Busy,
    Model,
    Endpoint,
    Audio,
    Input,
    Length,
    Partial,
    Link,
    Unknown,
}

impl FailureReason {
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::Auth => "AUTH",
            Self::Access => "ACCESS",
            Self::Limit => "LIMIT",
            Self::Rate => "RATE",
            Self::Busy => "BUSY",
            Self::Model => "MODEL",
            Self::Endpoint => "ENDPOINT",
            Self::Audio => "AUDIO",
            Self::Input => "INPUT",
            Self::Length => "LENGTH",
            Self::Partial => "PARTIAL",
            Self::Link => "LINK",
            Self::Unknown => "UNKNOWN",
        }
    }

    fn from_gateway_tag(error: &Value) -> Option<Self> {
        let message = error["message"].as_str()?;
        let tag = if let Some((_, tail)) = message.split_once(r#""type":"gateway_error""#) {
            let _ = tail;
            message
                .split_once(r#""message":"["#)
                .and_then(|(_, rest)| rest.split_once(']'))
                .map(|(code, _)| code)
        } else {
            message
                .strip_prefix('[')
                .and_then(|rest| rest.split_once("] "))
                .map(|(code, _)| code)
        }?;
        match tag {
            "AUTH" => Some(Self::Auth),
            "FORBIDDEN" => Some(Self::Access),
            "BALANCE" | "QUOTA" => Some(Self::Limit),
            "RATE_LIMIT" => Some(Self::Rate),
            "CONTEXT_LENGTH" | "PAYLOAD_TOO_LARGE" => Some(Self::Length),
            "MODEL_NOT_FOUND" => Some(Self::Model),
            "ENDPOINT" => Some(Self::Endpoint),
            "AUDIO_INPUT" => Some(Self::Audio),
            "INVALID_REQUEST" | "VIDEO_INPUT" => Some(Self::Input),
            "TIMEOUT" | "DNS" | "TLS" | "REFUSED" | "RESET" | "CONNECT" | "TRANSPORT" => {
                Some(Self::Link)
            }
            "BAD_GATEWAY" | "UNAVAILABLE" | "SERVER" => Some(Self::Busy),
            _ => None,
        }
    }

    pub(crate) fn classify(error: &Value, partial: bool) -> Self {
        let info = if !error["codexErrorInfo"].is_null() {
            &error["codexErrorInfo"]
        } else {
            &error["codex_error_info"]
        };
        let gateway_tag = Self::from_gateway_tag(error);
        let mut kind = info.as_str().unwrap_or_default();
        if let Some(variants) = info.as_object() {
            for (key, details) in variants {
                if kind.is_empty() {
                    kind = key.as_str();
                }
                let Some(details) = details.as_object() else {
                    continue;
                };
                let status = details
                    .get("httpStatusCode")
                    .or_else(|| details.get("http_status_code"))
                    .and_then(Value::as_u64)
                    .unwrap_or_default();
                match status {
                    401 => return Self::Auth,
                    402 => return Self::Limit,
                    403 => return Self::Access,
                    404 | 405 => return Self::Endpoint,
                    413 => return Self::Length,
                    429 => return Self::Rate,
                    400 | 415 | 422 => return gateway_tag.unwrap_or(Self::Input),
                    500..=599 => {
                        return match gateway_tag {
                            Some(Self::Link) => Self::Link,
                            _ => Self::Busy,
                        };
                    }
                    _ => {}
                }
            }
        }
        match kind {
            "unauthorized" => Self::Auth,
            "contextWindowExceeded" | "context_window_exceeded" => Self::Length,
            "sessionBudgetExceeded"
            | "session_budget_exceeded"
            | "usageLimitExceeded"
            | "usage_limit_exceeded"
            | "apiKeySpendLimitExceeded"
            | "api_key_spend_limit_exceeded"
            | "projectSpendLimitExceeded"
            | "project_spend_limit_exceeded"
            | "organizationSpendLimitExceeded"
            | "organization_spend_limit_exceeded" => Self::Limit,
            "modelNotFound" | "model_not_found" => Self::Model,
            "rateLimitExceeded" | "rate_limit_exceeded" => Self::Rate,
            "flexUnavailable"
            | "flex_unavailable"
            | "serverOverloaded"
            | "server_overloaded"
            | "internalServerError"
            | "internal_server_error" => Self::Busy,
            "badRequest" | "bad_request" => gateway_tag.unwrap_or(Self::Input),
            "responseStreamDisconnected"
            | "response_stream_disconnected"
            | "responseStreamConnectionFailed"
            | "response_stream_connection_failed"
            | "responseTooManyFailedAttempts"
            | "response_too_many_failed_attempts"
            | "httpConnectionFailed"
            | "http_connection_failed" => {
                if partial {
                    Self::Partial
                } else {
                    gateway_tag.unwrap_or(Self::Link)
                }
            }
            _ => gateway_tag.unwrap_or(if partial {
                Self::Partial
            } else {
                Self::Unknown
            }),
        }
    }
}

pub(super) fn seal(
    entries: &mut Vec<Entry>,
    turn: &Value,
    fallback: Option<u64>,
    previous_error: &str,
    previous_reason: Option<FailureReason>,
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
    let partial = final_reply.is_some() || legacy.is_some();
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
    let failure = failed.then(|| {
        let classified =
            (!turn["error"].is_null()).then(|| FailureReason::classify(&turn["error"], partial));
        match classified {
            Some(FailureReason::Unknown) | None => previous_reason.unwrap_or(if partial {
                FailureReason::Partial
            } else {
                FailureReason::Unknown
            }),
            Some(reason) => reason,
        }
    });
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
        failure,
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

    pub(crate) fn send_continuation(&mut self) {
        if self.can_continue() {
            self.submit_input(false, Some(("continue", Vec::new())));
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
        assert_eq!(c.outcome("chat"), None);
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
        c.active.cwd = "C:/test".into();
        c.loaded = true;
        c.draft = "my unsent message".into();
        c.images.push("unsent.png".into());
        c.approvals.push_back(json!({"id":1}));
        c.send_continuation();
        assert!(!c.busy);
        c.approvals.clear();
        c.send_continuation();
        c.send_continuation();
        assert!(c.busy);
        let mut turns = std::iter::from_fn(|| wire.try_recv().ok())
            .filter(|packet| packet["method"] == "turn/start");
        let request = turns.next().unwrap();
        assert!(turns.next().is_none());
        assert_eq!(request["params"]["input"][0]["text"], "continue");
        assert_eq!(request["params"]["input"].as_array().unwrap().len(), 1);
        c.dispatch_packet(
            &Context::default(),
            json!({"id":request["id"],"error":{"code":-32001,"message":"offline"}}),
        );
        assert_eq!(c.draft, "my unsent message");
        assert_eq!(c.images, ["unsent.png"]);
        assert!(c.can_continue());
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
                seal(&mut rows, &turn, None, "", None),
                Some(TurnEnd::MissingReply),
                "{item}"
            );
            assert_eq!(rows.pop().unwrap().end, Some(TurnEnd::MissingReply));
            assert!(rows.iter().all(|e| e.elapsed.is_none()));
        }
        let picture = json!({"type":"imageGeneration","id":"picture","savedPath":path});
        rows.push(Entry::parse(&picture, "t").unwrap());
        assert_eq!(seal(&mut rows, &turn, None, "", None), None);
        rows.pop();
        rows.push(
            Entry::parse(
                &json!({"type":"agentMessage","id":"finished",
            "phase":"finalAnswer","text":"Done"}),
                "t",
            )
            .unwrap(),
        );
        assert_eq!(seal(&mut rows, &turn, None, "", None), None);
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
            seal(&mut rows, &turn, None, "", None),
            Some(TurnEnd::MissingReply)
        );
        assert_eq!(rows[1].elapsed, None);
        assert_eq!(
            seal(&mut rows, &turn, None, "", None),
            Some(TurnEnd::MissingReply)
        );
        assert_eq!(rows.len(), 4);
        rows.pop();
        for phase in [json!("final_answer"), json!("finalAnswer"), Value::Null] {
            let reply = json!({"type":"agentMessage","id":"final","text":"The build passed.","phase":phase});
            rows.push(Entry::parse(&reply, "t").unwrap());
            assert_eq!(seal(&mut rows, &turn, None, "", None), None);
            assert_eq!(rows.pop().unwrap().elapsed, Some(19));
            assert_eq!(rows[1].elapsed, None);
        }
        rows.push(Entry {
            turn_id: "t".into(),
            media: vec!["done.jpg".into()],
            ..Default::default()
        });
        assert_eq!(seal(&mut rows, &turn, None, "", None), None);
        turn["status"] = json!("failed");
        assert_eq!(
            seal(&mut rows, &turn, None, "network error", None),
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
        assert_eq!(c.outcome("first"), None);
        assert!(c.entries.is_empty() && !c.can_continue());
        c.activate(0);
        assert!(c.can_continue());
        assert_eq!(c.entries.last().unwrap().end, Some(TurnEnd::MissingReply));
    }

    #[test]
    fn failure_reason_classifies_structured_engine_and_gateway_errors_without_prompt_spoofing() {
        assert_eq!(
            FailureReason::classify(
                &json!({"message":"unexpected status 401 Unauthorized","codexErrorInfo":{"httpConnectionFailed":{"httpStatusCode":401}}}),
                false
            ),
            FailureReason::Auth
        );
        assert_eq!(
            FailureReason::classify(
                &json!({"codex_error_info":{"http_connection_failed":{"http_status_code":401}}}),
                false
            ),
            FailureReason::Auth
        );
        assert_eq!(
            FailureReason::classify(&json!({"codexErrorInfo":"unauthorized"}), false),
            FailureReason::Auth
        );
        assert_eq!(
            FailureReason::classify(
                &json!({"codexErrorInfo":{"httpConnectionFailed":{"httpStatusCode":402}}}),
                false
            ),
            FailureReason::Limit
        );
        assert_eq!(
            FailureReason::classify(
                &json!({"codexErrorInfo":{"httpConnectionFailed":{"httpStatusCode":403}}}),
                false
            ),
            FailureReason::Access
        );
        assert_eq!(
            FailureReason::classify(
                &json!({"codexErrorInfo":{"httpConnectionFailed":{"httpStatusCode":404}}}),
                false
            ),
            FailureReason::Endpoint
        );
        assert_eq!(
            FailureReason::classify(
                &json!({"codexErrorInfo":{"httpConnectionFailed":{"httpStatusCode":429}}}),
                false
            ),
            FailureReason::Rate
        );
        assert_eq!(
            FailureReason::classify(
                &json!({"codexErrorInfo":{"httpConnectionFailed":{"httpStatusCode":503}}}),
                false
            ),
            FailureReason::Busy
        );
        assert_eq!(
            FailureReason::classify(&json!({"codexErrorInfo":"contextWindowExceeded"}), false),
            FailureReason::Length
        );
        assert_eq!(
            FailureReason::classify(&json!({"codexErrorInfo":"modelNotFound"}), false),
            FailureReason::Model
        );
        assert_eq!(
            FailureReason::classify(
                &json!({"codexErrorInfo":{"responseStreamDisconnected":{}}}),
                true
            ),
            FailureReason::Partial
        );
        assert_eq!(
            FailureReason::classify(
                &json!({"codexErrorInfo":{"responseStreamDisconnected":{}}}),
                false
            ),
            FailureReason::Link
        );
        assert_eq!(
            FailureReason::classify(
                &json!({
                    "codexErrorInfo":{"httpConnectionFailed":{"httpStatusCode":400}},
                    "message": r#"unexpected status 400: {"error":{"message":"[AUDIO_INPUT] rejected","type":"gateway_error"}}"#
                }),
                false
            ),
            FailureReason::Audio
        );
        // Arbitrary unframed messages must never spoof a failure code.
        assert_eq!(
            FailureReason::classify(&json!({"message":"unauthorized: user prompt text"}), false),
            FailureReason::Unknown
        );
        let mut rows = vec![Entry {
            turn_id: "t".into(),
            user: true,
            body: "hi".into(),
            ..Default::default()
        }];
        let turn = json!({"id":"t","status":"failed"});
        assert_eq!(
            seal(&mut rows, &turn, None, "401", Some(FailureReason::Auth)),
            Some(TurnEnd::Failed)
        );
        assert_eq!(rows.last().unwrap().failure, Some(FailureReason::Auth));
    }
}
