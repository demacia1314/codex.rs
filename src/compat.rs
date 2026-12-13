use anyhow::{Context, Result, bail, ensure};
use axum::response::{IntoResponse, Response, Sse, sse::Event};
use eventsource_stream::Eventsource;
use futures_util::StreamExt;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    convert::Infallible,
};

fn content(value: &Value) -> Result<Value> {
    if value.is_string() {
        return Ok(value.clone());
    }
    let mut parts = Vec::new();
    for part in value.as_array().into_iter().flatten() {
        match part["type"].as_str() {
            Some("input_text" | "output_text" | "text") => {
                parts.push(json!({"type":"text","text":part["text"]}))
            }
            Some("input_image") if part["image_url"].is_string() => {
                parts.push(json!({"type":"image_url","image_url":{"url":part["image_url"]}}))
            }
            Some("input_audio") if part["audio_url"].is_string() => {
                let (header, raw) = part["audio_url"]
                    .as_str()
                    .and_then(|url| url.split_once(";base64,"))
                    .context("Missing inline audio")?;
                let format = match header {
                    "data:audio/wav" | "data:audio/x-wav" => "wav",
                    "data:audio/mpeg" | "data:audio/mp3" => "mp3",
                    _ => bail!("Unsupported audio format"),
                };
                parts
                    .push(json!({"type":"input_audio","input_audio":{"data":raw,"format":format}}));
            }
            _ => bail!("unsupported content"),
        }
    }
    if parts.iter().all(|part| part["type"] == "text") {
        return Ok(json!(
            parts
                .iter()
                .filter_map(|part| part["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n")
        ));
    }
    Ok(Value::Array(parts))
}

#[derive(Default)]
pub struct ToolNames {
    exported: BTreeMap<String, (String, String)>,
    aliases: BTreeMap<(String, String), String>,
    custom: BTreeSet<String>,
}

impl ToolNames {
    fn alias(&mut self, namespace: &str, name: &str) -> Result<String> {
        ensure!(!name.is_empty());
        let key = (namespace.to_owned(), name.to_owned());
        if let Some(previous) = self.aliases.get(&key) {
            return Ok(previous.clone());
        }
        let mut alias = if namespace.is_empty() {
            name.to_owned()
        } else {
            format!("{namespace}__{name}")
        };
        if alias.len() > 64
            || !alias
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
            || self.exported.contains_key(&alias)
        {
            let digest = Sha256::digest(serde_json::to_vec(&key)?);
            let suffix = format!("{digest:x}");
            let prefix: String = alias
                .chars()
                .take(39)
                .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '_' })
                .collect();
            alias = format!("{prefix}_{}", &suffix[..24]);
        }
        ensure!(!self.exported.contains_key(&alias));
        self.exported.insert(alias.clone(), key.clone());
        self.aliases.insert(key, alias.clone());
        Ok(alias)
    }

    fn function(&mut self, namespace: &str, tool: &Value) -> Result<Value> {
        let alias = self.alias(
            namespace,
            tool["name"].as_str().context("missing tool name")?,
        )?;
        let mut function =
            json!({"name":alias,"description":tool["description"],"parameters":tool["parameters"]});
        if tool["type"] == "custom" {
            self.custom.insert(alias);
            let grammar = tool["format"]["definition"].as_str().unwrap_or_default();
            let description =
                format!("Pass the exact tool input including all newlines.\n{grammar}");
            function["parameters"] = json!({
                "type":"object", "properties":{"input":{"type":"string","description":description}},
                "required":["input"], "additionalProperties":false
            });
        }
        if let Some(strict) = tool["strict"].as_bool() {
            function["strict"] = json!(strict);
        }
        Ok(json!({"type":"function","function":function}))
    }
}

fn call_id(item: &Value) -> Result<&str> {
    item["call_id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .context("missing tool call id")
}

fn callable(tool: &Value) -> bool {
    matches!(tool["type"].as_str(), Some("function" | "custom"))
}

pub fn request(body: &Value) -> Result<(Value, ToolNames)> {
    ensure!(body["previous_response_id"].is_null());
    let mut names = ToolNames::default();
    let mut tools = Vec::new();
    let declared = body["tools"].as_array().into_iter().flatten();
    for tool in declared.clone().filter(|tool| callable(tool)) {
        tools.push(names.function("", tool)?);
    }
    for group in declared.filter(|tool| tool["type"] == "namespace") {
        let namespace = group["name"]
            .as_str()
            .filter(|name| !name.is_empty())
            .context("missing namespace")?;
        for tool in group["tools"]
            .as_array()
            .context("missing namespace tools")?
        {
            ensure!(callable(tool), "unsupported namespace tool");
            tools.push(names.function(namespace, tool)?);
        }
    }
    let exported = names.exported.len();
    ensure!(exported == tools.len(), "duplicate function declaration");
    let mut messages = Vec::new();
    if let Some(instructions) = body["instructions"]
        .as_str()
        .filter(|value| !value.is_empty())
    {
        messages.push(json!({"role":"system","content":instructions}));
    }
    if let Some(input) = body["input"].as_str() {
        messages.push(json!({"role":"user","content":input}));
    }
    let mut calls = Vec::new();
    let mut pending = BTreeSet::new();
    let mut results = Vec::new();
    let mut deferred = Vec::new();
    for item in body["input"].as_array().into_iter().flatten() {
        match item["type"].as_str() {
            Some("reasoning" | "image_generation_call") => continue,
            Some("function_call" | "custom_tool_call") => {
                let alias = names.alias(
                    item["namespace"].as_str().unwrap_or_default(),
                    item["name"].as_str().context("missing call name")?,
                )?;
                let id = call_id(item)?;
                ensure!(pending.insert(id), "duplicate tool call");
                let arguments = if item["type"] == "custom_tool_call" {
                    let input = item["input"].as_str().context("missing tool input")?;
                    json!({"input":input}).to_string()
                } else {
                    item["arguments"]
                        .as_str()
                        .context("missing arguments")?
                        .to_owned()
                };
                calls.push(json!({"type":"function","id":id,"function":{"name":alias,"arguments":arguments}}));
                continue;
            }
            Some("function_call_output" | "custom_tool_call_output") => {
                let id = call_id(item)?;
                ensure!(pending.remove(id), "unmatched tool result");
                results.push(
                    json!({"role":"tool","tool_call_id":id,"content":content(&item["output"])?}),
                );
                if pending.is_empty() {
                    messages.push(json!({"role":"assistant","content":null,"tool_calls":calls}));
                    messages.append(&mut results);
                    messages.append(&mut deferred);
                    calls.clear();
                }
                continue;
            }
            Some("message") | None => {}
            _ => bail!("unsupported item"),
        }
        let role = match item["role"].as_str() {
            Some("developer" | "system") => "system",
            Some("assistant") => "assistant",
            Some("user") => "user",
            _ => bail!("unsupported role"),
        };
        let message = json!({"role":role,"content":content(&item["content"])?});
        if pending.is_empty() {
            messages.push(message);
        } else {
            // Chat requires one adjacent block of results after parallel calls.
            deferred.push(message);
        }
    }
    ensure!(calls.is_empty() && results.is_empty());
    let mut payload = json!({"model":body["model"],"messages":messages,"stream":true});
    if !tools.is_empty() {
        payload["tools"] = Value::Array(tools);
        if let Some(parallel) = body["parallel_tool_calls"].as_bool() {
            payload["parallel_tool_calls"] = json!(parallel);
        }
    }
    let choice = &body["tool_choice"];
    if callable(choice) {
        let alias = names.alias(
            choice["namespace"].as_str().unwrap_or_default(),
            choice["name"]
                .as_str()
                .context("missing selected function")?,
        )?;
        ensure!(
            payload["tools"].as_array().is_some_and(|tools| {
                tools.iter().any(|tool| tool["function"]["name"] == alias)
            })
        );
        payload["tool_choice"] = json!({"type":"function","function":{"name":alias}});
    } else if matches!(choice.as_str(), Some("auto" | "none" | "required")) {
        ensure!(choice != "required" || payload["tools"].is_array());
        if payload["tools"].is_array() {
            payload["tool_choice"] = choice.clone();
        }
    } else if !choice.is_null() {
        bail!("unsupported tool selection");
    }
    if let Some(limit) = body["max_output_tokens"].as_u64() {
        payload["max_completion_tokens"] = json!(limit);
    }
    if let Some(tier) = body["service_tier"].as_str() {
        payload["service_tier"] = json!(tier);
    }
    if body["text"]["format"]["type"] == "json_schema" {
        let mut schema = body["text"]["format"].clone();
        schema.as_object_mut().unwrap().remove("type");
        payload["response_format"] = json!({"type":"json_schema","json_schema":schema});
    }
    if let Some(effort) = body["reasoning"]["effort"].as_str() {
        payload["reasoning_effort"] = json!(effort);
    }
    if names.exported.len() != exported {
        names.exported.retain(|alias, _| {
            payload["tools"].as_array().is_some_and(|list| {
                list.iter()
                    .any(|tool| tool["function"]["name"].as_str() == Some(alias))
            })
        });
    }
    Ok((payload, names))
}

fn event(value: Value) -> Result<Event, Infallible> {
    Ok(Event::default()
        .event(value["type"].as_str().unwrap())
        .data(value.to_string()))
}

#[derive(Default)]
struct Tool {
    id: String,
    name: String,
    arguments: String,
}

fn collect_calls(calls: &mut BTreeMap<u64, Tool>, delta: &Value) -> Result<()> {
    let parts = &delta["tool_calls"];
    if parts.is_null() {
        return Ok(());
    }
    let parts = parts.as_array().context("invalid tool list")?;
    for part in parts {
        let index = match part["index"].as_u64() {
            Some(index) => index,
            None if parts.len() == 1 && calls.len() <= 1 => 0,
            None => bail!("ambiguous tool index"),
        };
        let call = calls.entry(index).or_default();
        if let Some(id) = part["id"].as_str().filter(|id| !id.is_empty()) {
            ensure!(call.id.is_empty() || call.id == id, "conflicting tool ID");
            call.id = id.to_owned();
        }
        let function = &part["function"];
        if let Some(name) = function["name"].as_str() {
            call.name.push_str(name);
        }
        if !function["arguments"].is_null() {
            call.arguments.push_str(
                function["arguments"]
                    .as_str()
                    .context("invalid arguments")?,
            );
        }
    }
    Ok(())
}

// Check the entire batch before sending even the first tool to the engine.
fn tool_items(calls: BTreeMap<u64, Tool>, names: &ToolNames) -> Result<Vec<Value>> {
    let mut ids = BTreeSet::new();
    let mut items = Vec::with_capacity(calls.len());
    for call in calls.into_values() {
        ensure!(
            !call.id.is_empty() && ids.insert(call.id.clone()),
            "invalid tool ID"
        );
        let (namespace, name) = names.exported.get(&call.name).context("unknown tool")?;
        let args: Value = serde_json::from_str(&call.arguments)?;
        let args = args.as_object().context("expected JSON object")?;
        let mut item = if names.custom.contains(&call.name) {
            ensure!(args.len() == 1, "unexpected custom tool fields");
            let input = args
                .get("input")
                .and_then(Value::as_str)
                .context("missing custom input")?;
            json!({"type":"custom_tool_call","id":format!("ctc_{}",call.id),"call_id":call.id,"name":name,"input":input})
        } else {
            json!({"type":"function_call","id":format!("fc_{}",call.id),"call_id":call.id,"name":name,"arguments":call.arguments})
        };
        if !namespace.is_empty() {
            item["namespace"] = json!(namespace);
        }
        items.push(item);
    }
    Ok(items)
}

fn usage_counts(data: &Value) -> Option<Value> {
    // Usage may arrive in an isolated final chunk. Partial counters are not
    // a valid Responses usage object and must not invalidate a complete answer.
    let input = data["prompt_tokens"].as_u64()?;
    let output = data["completion_tokens"].as_u64()?;
    let total = data["total_tokens"]
        .as_u64()
        .unwrap_or_else(|| input.saturating_add(output));
    let mut usage = json!({"input_tokens":input,"output_tokens":output,"total_tokens":total});
    if let Some(reasoning) = data["completion_tokens_details"]["reasoning_tokens"].as_u64() {
        usage["output_tokens_details"] = json!({"reasoning_tokens":reasoning});
    }
    if let Some(cached) = data["prompt_tokens_details"]["cached_tokens"].as_u64() {
        usage["input_tokens_details"] = json!({"cached_tokens":cached});
    }
    Some(usage)
}

fn summary_end(id: &str, summary: &str) -> [Value; 2] {
    let item =
        json!({"type":"reasoning","id":id,"summary":[{"type":"summary_text","text":summary}]});
    [
        json!({"type":"response.reasoning_summary_text.done","output_index":0,"summary_index":0,"item_id":id,"text":summary}),
        json!({"type":"response.output_item.done","output_index":0,"item":item}),
    ]
}

fn translated(
    mut upstream: impl futures_util::Stream<Item = Result<String, ()>> + Unpin,
    names: ToolNames,
) -> impl futures_util::Stream<Item = Value> {
    async_stream::stream! {
        let id = uuid::Uuid::new_v4().simple().to_string();
        let message_id = format!("msg_{id}");
        let summary_id = format!("rs_{id}");
        let response_id = format!("resp_{id}");
        let mut output = Vec::new();
        let mut text = String::new();
        let mut summary = String::new();
        let mut images=Vec::new();
        let mut calls = BTreeMap::new();
        let mut finish = String::new();
        let mut usage = Value::Null;
        let mut failed = false;
        yield json!({"type":"response.created","response":{"id":response_id,"status":"in_progress"}});
        // Some providers send a finish reason but leave the SSE connection
        // open. Allow a short grace period for a final usage chunk.
        let mut finished_at = None;
        loop {
            let next = if let Some(deadline) = finished_at {
                tokio::time::timeout_at(deadline, upstream.next()).await.unwrap_or(None)
            } else {
                upstream.next().await
            };
            let Some(chunk) = next else { break };
            let Ok(chunk) = chunk else { failed = true; break };
            if chunk.trim() == "[DONE]" { break; }
            let Ok(data) = serde_json::from_str::<Value>(&chunk) else { failed = true; break };
            if !data["error"].is_null() { failed = true; break; }
            if let Some(counts) = usage_counts(&data["usage"]) { usage = counts; }
            if data["choices"].as_array().is_some_and(Vec::is_empty)
                || (data["choices"].is_null() && data["usage"].is_object()) {
                continue;
            }
            let choice = &data["choices"][0];
            if !choice.is_object() || !finish.is_empty() { failed = true; break; }
            if let Some(reason) = choice["finish_reason"].as_str().filter(|s| !s.is_empty()) {
                finish = reason.to_owned();
                finished_at = Some(tokio::time::Instant::now() + std::time::Duration::from_secs(1));
            }
            let delta = &choice["delta"];
            for image in delta["images"].as_array().into_iter().flatten().chain(delta["content"].as_array().into_iter().flatten()){
                if let Some(url)=image["image_url"]["url"].as_str().or_else(||image["image_url"].as_str())
                    && let Some((ty,data))=url.split_once(";base64,")
                    && matches!(ty,"data:image/png"|"data:image/jpeg"|"data:image/webp") && !data.is_empty() && data.len()<48*1024*1024 && images.len()<8
                {
                    images.push(json!({"id":format!("ig_{}",uuid::Uuid::new_v4().simple()),"type":"image_generation_call","status":"completed","result":data}));
                }
            }
            // Forward explicitly published summaries only, never private
            // reasoning_content or raw model reasoning.
            if text.is_empty() && let Some(part) = delta["reasoning_summary"].as_str()
                .or_else(|| delta["reasoning_summary_text"].as_str())
                .filter(|part| !part.is_empty()) {
                if summary.is_empty() {
                    yield json!({"type":"response.output_item.added","output_index":0,"item":{"type":"reasoning","id":summary_id,"summary":[]}});
                    yield json!({"type":"response.reasoning_summary_part.added","item_id":summary_id,"output_index":0,"summary_index":0,"part":{"type":"summary_text","text":""}});
                }
                summary.push_str(part);
                yield json!({"type":"response.reasoning_summary_text.delta","item_id":summary_id,"output_index":0,"summary_index":0,"delta":part});
            }
            let content = delta["content"].as_str().filter(|part| !part.is_empty());
            if content.is_some() && text.is_empty() && !summary.is_empty() {
                let [done, item] = summary_end(&summary_id, &summary);
                output.push(item["item"].clone());
                yield done;
                yield item;
            }
            if let Some(part) = content {
                if text.is_empty() {
                    yield json!({"type":"response.output_item.added","output_index":output.len(),"item":{"type":"message","id":message_id,"role":"assistant","content":[]}});
                }
                text.push_str(part);
                yield json!({"type":"response.output_text.delta","item_id":message_id,"content_index":0,"output_index":output.len(),"delta":part});
            }
            if collect_calls(&mut calls, delta).is_err() { failed = true; break; }
        }
        if !failed && matches!(finish.as_str(), "length" | "content_filter") {
            let reason = if finish == "length" { "max_output_tokens" } else { "content_filter" };
            yield json!({"type":"response.incomplete","response":{"id":response_id,"status":"incomplete","incomplete_details":{"reason":reason},"usage":usage}});
            return;
        }
        // A clean EOF after finish_reason is acceptable for providers that
        // omit [DONE]. A transport error or [DONE] without finish_reason isn't.
        let tools = tool_items(calls, &names);
        let valid = !failed && matches!(finish.as_str(), "stop" | "tool_calls")
            && tools.as_ref().is_ok_and(|items| !items.is_empty() || ((!text.is_empty() || !images.is_empty()) && finish == "stop"));
        if !valid {
            yield json!({"type":"response.failed","response":{"id":response_id,"status":"failed","error":{"code":"invalid_response","message":crate::i18n::text("Chat Completions 流中断或输出不完整")}}});
            return;
        }
        if text.is_empty() && !summary.is_empty() {
            let [done, item] = summary_end(&summary_id, &summary);
            output.push(item["item"].clone());
            yield done;
            yield item;
        }
        if !text.is_empty() {
            let item = json!({"type":"message","id":message_id,"role":"assistant","content":[{"type":"output_text","text":text}]});
            yield json!({"type":"response.output_item.done","output_index":output.len(),"item":item});
            output.push(item);
        }
        for item in images{
            yield json!({"type":"response.output_item.done","output_index":output.len(),"item":item});
            output.push(item);
        }
        for item in tools.unwrap_or_default() {
            let mut start = item.clone();
            let field = if item["type"] == "custom_tool_call" {"input"} else {"arguments"};
            start[field] = json!("");
            yield json!({"type":"response.output_item.added","output_index":output.len(),"item":start});
            yield json!({"type":"response.output_item.done","output_index":output.len(),"item":item});
            output.push(item);
        }
        yield json!({"type":"response.completed","response":{"id":response_id,"status":"completed","output":output,"usage":usage}});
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

    #[test]
    fn namespace_aliases_are_unique_and_reversible() {
        let long_name = "工具".repeat(48);
        let body = json!({"model":"mock","tools":[
            {"type":"function","name":"alpha__lookup"},
            {"type":"namespace","name":"alpha","tools":[{"type":"function","name":"lookup"}]},
            {"type":"namespace","name":"beta","tools":[{"type":"function","name":"lookup"},{"type":"function","name":long_name}]}
        ], "tool_choice":{"type":"function","namespace":"alpha","name":"lookup"},"input":[
            {"type":"function_call","call_id":"one","namespace":"alpha","name":"lookup","arguments":"{}"},
            {"type":"function_call_output","call_id":"one","output":"ok"},
            {"type":"function_call","call_id":"two","namespace":"removed","name":"lookup","arguments":"{}"},
            {"type":"function_call_output","call_id":"two","output":"previous"}
        ]});
        let (payload, names) = request(&body).unwrap();
        assert_eq!(names.exported.len(), 4);
        assert!(!names.exported.contains_key("removed__lookup"));
        let chosen = payload["tool_choice"]["function"]["name"].as_str().unwrap();
        assert_eq!(
            payload["messages"][0]["tool_calls"][0]["function"]["name"],
            chosen
        );
        assert_ne!(chosen, "alpha__lookup");
        assert_eq!(names.exported[chosen], ("alpha".into(), "lookup".into()));
        assert!(
            names
                .exported
                .keys()
                .all(|name| name.is_ascii() && name.len() <= 64)
        );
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
        let audio =
            content(&json!([{"type":"input_audio","audio_url":"data:audio/wav;base64,QQ=="}]))
                .unwrap();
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
