use anyhow::{Context, Result, bail, ensure};
use axum::response::{IntoResponse, Response, Sse, sse::Event};
use eventsource_stream::Eventsource;
use futures_util::StreamExt;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, convert::Infallible};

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
        if let Some(strict) = tool["strict"].as_bool() {
            function["strict"] = json!(strict);
        }
        Ok(json!({"type":"function","function":function}))
    }
}

pub fn request(body: &Value) -> Result<(Value, ToolNames)> {
    ensure!(body["previous_response_id"].is_null());
    let mut names = ToolNames::default();
    let mut tools = Vec::new();
    let declared = body["tools"].as_array().into_iter().flatten();
    for tool in declared.clone().filter(|tool| tool["type"] == "function") {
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
            ensure!(tool["type"] == "function", "unsupported namespace tool");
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
    let mut results = Vec::new();
    for item in body["input"].as_array().into_iter().flatten() {
        match item["type"].as_str() {
            Some("reasoning") => continue,
            Some("function_call") => {
                let alias = names.alias(
                    item["namespace"].as_str().unwrap_or_default(),
                    item["name"].as_str().context("missing call name")?,
                )?;
                calls.push(json!({"type":"function","id":item["call_id"],"function":{"name":alias,"arguments":item["arguments"]}}));
                continue;
            }
            Some("function_call_output") => {
                results.push(json!({"role":"tool","tool_call_id":item["call_id"],"content":content(&item["output"])?}));
                if results.len() == calls.len() {
                    messages.push(json!({"role":"assistant","content":null,"tool_calls":calls}));
                    messages.append(&mut results);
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
        messages.push(json!({"role":role,"content":content(&item["content"])?}));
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
    if choice["type"] == "function" {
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

pub fn stream(response: reqwest::Response, names: ToolNames) -> Response {
    let stream = async_stream::stream! {
        let mut upstream=response.bytes_stream().eventsource();
        let id=uuid::Uuid::new_v4().simple().to_string();
        let message_id=format!("msg_{id}");
        let response_id=format!("resp_{id}");
        let mut text=String::new();
        let mut calls=BTreeMap::<u64,Tool>::new();
        let mut finish=String::new();
        let mut usage=Value::Null;
        let mut failed=false;
        yield event(json!({"type":"response.created","response":{"id":response_id,"status":"in_progress"}}));
        while let Some(chunk)=upstream.next().await {
            let Ok(chunk)=chunk else {failed=true;break};
            if chunk.data.trim()=="[DONE]"{break;}
            let Ok(data)=serde_json::from_str::<Value>(&chunk.data) else {failed=true;break};
            if !data["error"].is_null(){failed=true;break;}
            if let Some(total)=data["usage"]["total_tokens"].as_u64(){usage=json!({"input_tokens":data["usage"]["prompt_tokens"],"output_tokens":data["usage"]["completion_tokens"],"total_tokens":total});}
            let choice=&data["choices"][0];
            if let Some(reason)=choice["finish_reason"].as_str(){finish=reason.to_owned();}
            if let Some(delta)=choice["delta"]["content"].as_str().filter(|value|!value.is_empty()){
                if text.is_empty(){yield event(json!({"type":"response.output_item.added","output_index":0,"item":{"type":"message","id":message_id,"role":"assistant","content":[]}}));}
                text.push_str(delta);
                yield event(json!({"type":"response.output_text.delta","item_id":message_id,"content_index":0,"output_index":0,"delta":delta}));
            }
            for part in choice["delta"]["tool_calls"].as_array().into_iter().flatten(){
                let call=calls.entry(part["index"].as_u64().unwrap_or_default()).or_default();
                if let Some(call_id)=part["id"].as_str(){call.id=call_id.to_owned();}
                if let Some(name)=part["function"]["name"].as_str(){call.name.push_str(name);}
                if let Some(delta)=part["function"]["arguments"].as_str(){call.arguments.push_str(delta);}
            }
        }
        if failed || !matches!(finish.as_str(),"stop"|"tool_calls") || (text.is_empty() && calls.is_empty()) || calls.values().any(|call|call.id.is_empty() || !names.exported.contains_key(&call.name) || serde_json::from_str::<Value>(&call.arguments).is_err()) {
            yield event(json!({"type":"response.failed","response":{"id":response_id,"status":"failed","error":{"code":"invalid_response","message":crate::i18n::text("Chat Completions 流中断或输出不完整")}}}));
            return;
        }
        let mut output=Vec::new();
        if !text.is_empty(){
            let item=json!({"type":"message","id":message_id,"role":"assistant","content":[{"type":"output_text","text":text}]});
            yield event(json!({"type":"response.output_item.done","output_index":0,"item":item}));
            output.push(item);
        }
        for call in calls.into_values(){
            let (namespace,name) = &names.exported[&call.name];
            let mut item=json!({"type":"function_call","id":format!("fc_{}",call.id),"call_id":call.id,"name":name,"arguments":""});
            if !namespace.is_empty() {item["namespace"]=json!(namespace);}
            yield event(json!({"type":"response.output_item.added","output_index":output.len(),"item":item}));
            item["arguments"]=json!(call.arguments);
            yield event(json!({"type":"response.output_item.done","output_index":output.len(),"item":item}));
            output.push(item);
        }
        yield event(json!({"type":"response.completed","response":{"id":response_id,"status":"completed","output":output,"usage":usage}}));
    };
    Sse::new(stream).into_response()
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
}
