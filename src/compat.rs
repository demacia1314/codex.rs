use axum::response::{IntoResponse, Response, Sse, sse::Event};
pub use codex_link::completions::request;
use codex_link::completions::{ToolNames, Translation};
use eventsource_stream::Eventsource;
use futures_util::StreamExt;
use serde_json::Value;
#[cfg(test)]
use serde_json::json;
use std::convert::Infallible;

fn event(value: Value) -> Result<Event, Infallible> {
    Ok(Event::default()
        .event(value["type"].as_str().unwrap())
        .data(value.to_string()))
}

fn translated(
    mut upstream: impl futures_util::Stream<Item = Result<String, ()>> + Unpin,
    names: ToolNames,
) -> impl futures_util::Stream<Item = Value> {
    async_stream::stream! {
        let mut state=Translation::new(names);
        let mut events=Vec::new();
        yield state.created();
        let mut finished_at=None;
        let failed=loop {
            let next=if let Some(deadline)=finished_at {
                tokio::time::timeout_at(deadline,upstream.next()).await.unwrap_or(None)
            } else {upstream.next().await};
            let Some(chunk)=next else{break false};
            let Ok(chunk)=chunk else{break true};
            match state.accept(&chunk,&mut events){
                Ok(true)=>break false,
                Ok(false)=>{},
                Err(_)=>break true,
            }
            if state.finishing() && finished_at.is_none(){
                finished_at=Some(tokio::time::Instant::now()+std::time::Duration::from_secs(1));
            }
            for value in events.drain(..){yield value;}
        };
        state.finish(failed,crate::i18n::text("Chat Completions 流中断或输出不完整"),&mut events);
        for value in events{yield value;}
    }
}

pub fn stream(response: reqwest::Response, names: ToolNames) -> Response {
    let chunks = response
        .bytes_stream()
        .eventsource()
        .map(|result| result.map(|chunk| chunk.data).map_err(|_| ()));
    Sse::new(translated(chunks, names).map(event)).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn finish_reason_does_not_wait_for_an_open_socket() {
        let data = json!({"choices":[{"delta":{"content":"done"},"finish_reason":"stop"}]});
        let chunks = futures_util::stream::iter([Ok(data.to_string())])
            .chain(futures_util::stream::pending());
        let events = tokio::time::timeout(
            std::time::Duration::from_secs(3),
            translated(chunks, ToolNames::default()).collect::<Vec<_>>(),
        )
        .await
        .unwrap();
        assert_eq!(events.last().unwrap()["type"], "response.completed");
    }
}
#[cfg(test)]
mod stream_tests {
    use super::*;
    use futures_util::stream::iter;

    fn choice(delta: Value, finish: Option<&str>) -> Result<String, ()> {
        Ok(json!({"choices":[{"delta":delta,"finish_reason":finish}]}).to_string())
    }

    #[tokio::test]
    async fn chat_image_only_and_audio_input() {
        let chunks = vec![choice(
            json!({"images":[{"image_url":{"url":"data:image/png;base64,YWJj"}}]}),
            Some("stop"),
        )];
        let events: Vec<_> = translated(iter(chunks), ToolNames::default())
            .collect()
            .await;
        let item = &events.last().unwrap()["response"]["output"][0];
        assert_eq!(item["type"], "image_generation_call");
        assert_eq!(item["result"], "YWJj");
        let (request, _) = request(&json!({"input":[{"type":"message","role":"user","content":[
            {"type":"input_audio","audio_url":"data:audio/wav;base64,QQ=="}
        ]}]}))
        .unwrap();
        let audio = &request["messages"][0]["content"];
        assert_eq!(audio[0]["input_audio"]["data"], "QQ==");
        assert_eq!(audio[0]["input_audio"]["format"], "wav");
    }
    #[tokio::test]
    async fn summaries_are_separate_and_usage_can_follow_finish() {
        let chunks = vec![
            choice(json!({"reasoning_summary":"Checking", "reasoning_content":"private-fixture"}), None),
            choice(json!({"reasoning_summary_text":" input"}), None),
            choice(json!({"content":"ok"}), Some("stop")),
            Ok(json!({"choices":[],"usage":{"prompt_tokens":4,"completion_tokens":3,"completion_tokens_details":{"reasoning_tokens":2}}}).to_string())
        ];
        let events: Vec<_> = translated(iter(chunks), ToolNames::default())
            .collect()
            .await;
        assert!(
            !serde_json::to_string(&events)
                .unwrap()
                .contains("private-fixture")
        );
        assert!(
            events
                .iter()
                .any(|v| v["type"] == "response.reasoning_summary_text.delta")
        );
        let end = events.last().unwrap();
        assert_eq!(end["type"], "response.completed");
        assert_eq!(
            end["response"]["output"][0]["summary"][0]["text"],
            "Checking input"
        );
        assert_eq!(end["response"]["output"][1]["content"][0]["text"], "ok");
        assert_eq!(end["response"]["usage"]["total_tokens"], 7);
        assert_eq!(
            end["response"]["usage"]["output_tokens_details"]["reasoning_tokens"],
            2
        );
    }

    #[tokio::test]
    async fn truncated_and_misleading_completions_are_never_successful() {
        for chunks in [
            vec![
                choice(json!({"content":"partial"}), None),
                Ok("[DONE]".into()),
            ],
            vec![choice(json!({"content":"partial"}), Some("tool_calls"))],
            vec![choice(json!({"content":"partial"}), Some("stop")), Err(())],
            vec![
                choice(json!({"content":"partial"}), Some("stop")),
                Ok("{".into()),
            ],
        ] {
            let events: Vec<_> = translated(iter(chunks), ToolNames::default())
                .collect()
                .await;
            assert_eq!(events.last().unwrap()["type"], "response.failed");
        }
        for (finish, reason) in [
            ("length", "max_output_tokens"),
            ("content_filter", "content_filter"),
        ] {
            let chunks = [choice(json!({"content":"partial"}), Some(finish))];
            let events: Vec<_> = translated(iter(chunks), ToolNames::default())
                .collect()
                .await;
            let last = events.last().unwrap();
            assert_eq!(last["type"], "response.incomplete");
            assert_eq!(last["response"]["incomplete_details"]["reason"], reason);
        }
    }

    #[tokio::test]
    async fn custom_tool_round_trip_preserves_multiline_text_and_call_id() {
        let mut body = json!({"tools":[{"type":"namespace","name":"edit","tools":[{"type":"custom","name":"patch"}]}]});
        let (payload, names) = request(&body).unwrap();
        assert_eq!(
            payload["tools"][0]["function"]["parameters"]["required"][0],
            "input"
        );
        let text = "line one\nline two\n";
        let arguments = json!({"input":text}).to_string();
        let chunks = vec![
            choice(
                json!({"tool_calls":[{"index":0,"id":"one","function":{"name":"edit__patch","arguments":&arguments[..5]}}]}),
                None,
            ),
            choice(
                json!({"tool_calls":[{"index":0,"function":{"arguments":&arguments[5..]}}]}),
                Some("tool_calls"),
            ),
            Ok("[DONE]".into()),
        ];
        let events: Vec<_> = translated(iter(chunks), names).collect().await;
        let call = &events.last().unwrap()["response"]["output"][0];
        assert_eq!(call["type"], "custom_tool_call");
        assert_eq!(call["input"], text);
        assert_eq!(call["namespace"], "edit");
        body["input"] =
            json!([call,{"type":"custom_tool_call_output","call_id":"one","output":"ok"}]);
        let (payload, _) = request(&body).unwrap();
        assert_eq!(
            payload["messages"][0]["tool_calls"][0]["function"]["arguments"],
            arguments
        );
        assert_eq!(payload["messages"][1]["tool_call_id"], "one");
        body["input"][1]["call_id"] = json!("wrong");
        assert!(request(&body).is_err());
    }

    #[tokio::test]
    async fn malformed_parallel_batch_never_dispatches_a_partial_call() {
        for (id, args) in [("two", "{"), ("one", "{}"), ("two", "null")] {
            let (_, names) =
                request(&json!({"tools":[{"type":"function","name":"lookup"}]})).unwrap();
            let chunks = [choice(
                json!({"tool_calls":[
                    {"index":0, "id":"one","function":{"name":"lookup","arguments":"{}"}},
                    {"index":1, "id":id, "function":{"name":"lookup","arguments":args}}
                ]}),
                Some("tool_calls"),
            )];
            let events: Vec<_> = translated(iter(chunks), names).collect().await;
            assert_eq!(events.last().unwrap()["type"], "response.failed");
            assert!(
                !events
                    .iter()
                    .any(|event| event["type"] == "response.output_item.done")
            );
        }
    }
}
