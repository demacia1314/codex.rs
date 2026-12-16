//! Translates a Responses request and streamed Chat Completions output for
//! both native clients. Network access and credentials stay with the caller.
#[cfg(any(target_os = "android", test))]
pub mod mobile;

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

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
            Some("input_audio") => {
                if let Some(url) = part["audio_url"].as_str() {
                    let (_, format, raw) = crate::voice::parse_audio_data_url(url)
                        .context("Unsupported inline audio")?;
                    parts.push(
                        json!({"type":"input_audio","input_audio":{"data":raw,"format":format}}),
                    );
                } else if let Some(obj) = part["input_audio"].as_object()
                    && let (Some(raw), Some(format)) = (
                        obj.get("data").and_then(Value::as_str),
                        obj.get("format").and_then(Value::as_str),
                    )
                    && !raw.is_empty()
                    && !format.is_empty()
                {
                    parts.push(
                        json!({"type":"input_audio","input_audio":{"data":raw,"format":format}}),
                    );
                } else if let (Some(raw), Some(format)) =
                    (part["data"].as_str(), part["format"].as_str())
                    && !raw.is_empty()
                    && !format.is_empty()
                {
                    parts.push(
                        json!({"type":"input_audio","input_audio":{"data":raw,"format":format}}),
                    );
                } else {
                    bail!("Missing inline audio");
                }
            }
            Some("input_video") if part["video_url"].is_string() => {
                parts.push(json!({"type":"video_url","video_url":{"url":part["video_url"]}}))
            }
            Some("video_url") if part["video_url"]["url"].is_string() => {
                parts.push(json!({"type":"video_url","video_url":{"url":part["video_url"]["url"]}}))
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

fn strip_encrypted(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.remove("encrypted");
            for child in map.values_mut() {
                strip_encrypted(child);
            }
        }
        Value::Array(arr) => {
            for child in arr.iter_mut() {
                strip_encrypted(child);
            }
        }
        _ => {}
    }
}

fn normalize_namespace(ns: &str) -> &str {
    if ns == "functions" { "" } else { ns }
}

fn collect_declared_tools(
    declared: &[Value],
    names: &mut ToolNames,
    tools: &mut Vec<Value>,
) -> Result<()> {
    for tool in declared.iter().filter(|tool| callable(tool)) {
        let name = tool["name"].as_str().context("missing tool name")?;
        if names
            .aliases
            .contains_key(&(String::new(), name.to_owned()))
        {
            continue;
        }
        let mut clean = tool.clone();
        strip_encrypted(&mut clean);
        tools.push(names.function("", &clean)?);
    }
    for group in declared.iter().filter(|tool| {
        tool["type"] == "namespace" || (tool["tools"].is_array() && tool["name"].is_string())
    }) {
        let raw_ns = group["name"]
            .as_str()
            .filter(|name| !name.is_empty())
            .context("missing namespace")?;
        let namespace = normalize_namespace(raw_ns);
        for tool in group["tools"]
            .as_array()
            .context("missing namespace tools")?
        {
            if !callable(tool) {
                if tool["type"].is_string() {
                    ensure!(
                        matches!(tool["type"].as_str(), Some("web_search" | "video_read")),
                        "unsupported namespace tool"
                    );
                    continue;
                }
                bail!("unsupported namespace tool");
            }
            let name = tool["name"].as_str().context("missing tool name")?;
            if names
                .aliases
                .contains_key(&(namespace.to_owned(), name.to_owned()))
            {
                continue;
            }
            let mut clean = tool.clone();
            strip_encrypted(&mut clean);
            tools.push(names.function(namespace, &clean)?);
        }
    }
    Ok(())
}

pub fn request(body: &Value) -> Result<(Value, ToolNames)> {
    ensure!(body["previous_response_id"].is_null());
    let mut names = ToolNames::default();
    let mut tools = Vec::new();
    if let Some(declared) = body["tools"].as_array() {
        collect_declared_tools(declared, &mut names, &mut tools)?;
    }
    for item in body["input"].as_array().into_iter().flatten() {
        if item["type"] == "additional_tools"
            && let Some(declared) = item["tools"].as_array()
        {
            collect_declared_tools(declared, &mut names, &mut tools)?;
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
            Some("reasoning" | "image_generation_call" | "additional_tools") => continue,
            Some("function_call" | "custom_tool_call") => {
                let alias = names.alias(
                    normalize_namespace(item["namespace"].as_str().unwrap_or_default()),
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
    let mut payload = json!({"model":body["model"],"messages":messages,"stream":true,
        "stream_options":{"include_usage":true}});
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

/// One upstream stream, including partial tool calls. No output tool is
/// committed until the entire batch passes validation at end of stream.
pub struct Translation {
    names: ToolNames,
    response_id: String,
    message_id: String,
    summary_id: String,
    text: String,
    summary: String,
    output: Vec<Value>,
    images: Vec<Value>,
    calls: BTreeMap<u64, Tool>,
    finish: String,
    usage: Value,
}

impl Translation {
    pub fn new(names: ToolNames) -> Self {
        let id = uuid::Uuid::new_v4().simple().to_string();
        Self {
            names,
            response_id: format!("resp_{id}"),
            message_id: format!("msg_{id}"),
            summary_id: format!("rs_{id}"),
            text: String::new(),
            summary: String::new(),
            output: Vec::new(),
            images: Vec::new(),
            calls: BTreeMap::new(),
            finish: String::new(),
            usage: Value::Null,
        }
    }

    pub fn created(&self) -> Value {
        json!({"type":"response.created","response":{"id":self.response_id,"status":"in_progress"}})
    }

    /// Allow one short grace period for trailing usage after a finish reason.
    pub fn finishing(&self) -> bool {
        !self.finish.is_empty()
    }

    fn close_summary(&mut self, events: &mut Vec<Value>) {
        let [done, item] = summary_end(&self.summary_id, &self.summary);
        self.output.push(item["item"].clone());
        events.extend([done, item]);
    }

    /// Accept one complete SSE data field. Returns true for [DONE].
    pub fn accept(&mut self, chunk: &str, events: &mut Vec<Value>) -> Result<bool> {
        if chunk.trim() == "[DONE]" {
            return Ok(true);
        }
        let data: Value = serde_json::from_str(chunk)?;
        ensure!(data["error"].is_null(), "upstream error");
        if let Some(counts) = usage_counts(&data["usage"]) {
            self.usage = counts;
        }
        if data["choices"].as_array().is_some_and(Vec::is_empty)
            || (data["choices"].is_null() && data["usage"].is_object())
        {
            return Ok(false);
        }
        let choice = &data["choices"][0];
        ensure!(choice.is_object() && !self.finishing(), "unexpected choice");
        if let Some(reason) = choice["finish_reason"].as_str().filter(|s| !s.is_empty()) {
            self.finish = reason.to_owned();
        }
        let delta = &choice["delta"];
        collect_calls(&mut self.calls, delta)?;
        for image in delta["images"]
            .as_array()
            .into_iter()
            .flatten()
            .chain(delta["content"].as_array().into_iter().flatten())
        {
            if let Some(url) = image["image_url"]["url"]
                .as_str()
                .or_else(|| image["image_url"].as_str())
                && let Some((ty, data)) = url.split_once(";base64,")
                && matches!(ty, "data:image/png" | "data:image/jpeg" | "data:image/webp")
                && !data.is_empty()
                && data.len() < 48 * 1024 * 1024
                && self.images.len() < 8
            {
                self.images.push(json!({"id":format!("ig_{}",uuid::Uuid::new_v4().simple()),"type":"image_generation_call","status":"completed","result":data}));
            }
        }
        // Only forward summaries explicitly made public by the provider.
        if self.text.is_empty()
            && let Some(part) = delta["reasoning_summary"]
                .as_str()
                .or_else(|| delta["reasoning_summary_text"].as_str())
                .filter(|part| !part.is_empty())
        {
            if self.summary.is_empty() {
                events.push(json!({"type":"response.output_item.added","output_index":0,"item":{"type":"reasoning","id":self.summary_id,"summary":[]}}));
                events.push(json!({"type":"response.reasoning_summary_part.added","item_id":self.summary_id,"output_index":0,"summary_index":0,"part":{"type":"summary_text","text":""}}));
            }
            self.summary.push_str(part);
            events.push(json!({"type":"response.reasoning_summary_text.delta","item_id":self.summary_id,"output_index":0,"summary_index":0,"delta":part}));
        }
        if let Some(part) = delta["content"].as_str().filter(|part| !part.is_empty()) {
            if self.text.is_empty() {
                if !self.summary.is_empty() {
                    self.close_summary(events);
                }
                events.push(json!({"type":"response.output_item.added","output_index":self.output.len(),"item":{"type":"message","id":self.message_id,"role":"assistant","content":[]}}));
            }
            self.text.push_str(part);
            events.push(json!({"type":"response.output_text.delta","item_id":self.message_id,"content_index":0,"output_index":self.output.len(),"delta":part}));
        }
        Ok(false)
    }

    /// EOF is only a success after an explicit finish reason. A transport error
    /// invalidates the batch even if some text has already been shown.
    pub fn finish(mut self, failed: bool, error: &str, events: &mut Vec<Value>) {
        if !failed && matches!(self.finish.as_str(), "length" | "content_filter") {
            let reason = if self.finish == "length" {
                "max_output_tokens"
            } else {
                "content_filter"
            };
            events.push(json!({"type":"response.incomplete","response":{"id":self.response_id,"status":"incomplete","incomplete_details":{"reason":reason},"usage":self.usage}}));
            return;
        }
        let tools = tool_items(std::mem::take(&mut self.calls), &self.names);
        let valid = !failed
            && matches!(self.finish.as_str(), "stop" | "tool_calls")
            && tools.as_ref().is_ok_and(|items| {
                !items.is_empty()
                    || ((!self.text.is_empty() || !self.images.is_empty()) && self.finish == "stop")
            });
        if !valid {
            events.push(json!({"type":"response.failed","response":{"id":self.response_id,"status":"failed","error":{"code":"invalid_response","message":error}}}));
            return;
        }
        if self.text.is_empty() && !self.summary.is_empty() {
            self.close_summary(events);
        }
        if !self.text.is_empty() {
            let item = json!({"type":"message","id":self.message_id,"role":"assistant","content":[{"type":"output_text","text":self.text}]});
            events.push(json!({"type":"response.output_item.done","output_index":self.output.len(),"item":item}));
            self.output.push(item);
        }
        for item in self.images {
            events.push(json!({"type":"response.output_item.done","output_index":self.output.len(),"item":item}));
            self.output.push(item);
        }
        for item in tools.unwrap_or_default() {
            let mut start = item.clone();
            let field = if item["type"] == "custom_tool_call" {
                "input"
            } else {
                "arguments"
            };
            start[field] = json!("");
            events.push(json!({"type":"response.output_item.added","output_index":self.output.len(),"item":start}));
            events.push(json!({"type":"response.output_item.done","output_index":self.output.len(),"item":item}));
            self.output.push(item);
        }
        events.push(json!({"type":"response.completed","response":{"id":self.response_id,"status":"completed","output":self.output,"usage":self.usage}}));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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

    #[test]
    fn astra_additional_tools_and_multimodal_audio_video_translate_cleanly() {
        let body = json!({
            "model": "gpt-6.3-astra",
            "tool_choice": "auto",
            "parallel_tool_calls": false,
            "reasoning": {"effort": "low", "context": "all_turns"},
            "input": [
                {
                    "type": "additional_tools",
                    "id": "at_1",
                    "role": "developer",
                    "tools": [{
                        "type": "namespace",
                        "name": "functions",
                        "description": "",
                        "tools": [
                            {"type": "custom", "name": "exec", "description": "run js", "format": {"type": "grammar", "syntax": "lark", "definition": "start: /.+/"}},
                            {"type": "function", "name": "wait", "description": "wait", "parameters": {"type": "object", "properties": {"id": {"type": "string", "encrypted": true}}}}
                        ]
                    }]
                },
                {
                    "type": "message",
                    "role": "user",
                    "content": [
                        {"type": "input_audio", "audio_url": "data:audio/ogg;base64,T2dnUw=="},
                        {"type": "input_video", "video_url": "data:video/mp4;base64,AAAA"}
                    ]
                }
            ]
        });
        let (payload, names) = request(&body).unwrap();
        assert_eq!(payload["tools"].as_array().unwrap().len(), 2);
        assert_eq!(payload["tools"][0]["function"]["name"], "exec");
        assert_eq!(payload["tools"][1]["function"]["name"], "wait");
        assert!(
            payload["tools"][1]["function"]["parameters"]["properties"]["id"]
                .get("encrypted")
                .is_none()
        );
        assert_eq!(names.exported["exec"], (String::new(), "exec".into()));
        let content = payload["messages"][0]["content"].as_array().unwrap();
        assert_eq!(content[0]["type"], "input_audio");
        assert_eq!(content[0]["input_audio"]["format"], "ogg");
        assert_eq!(content[1]["type"], "video_url");
        assert_eq!(content[1]["video_url"]["url"], "data:video/mp4;base64,AAAA");
    }
}
