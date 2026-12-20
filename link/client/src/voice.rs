//! Core can omit native audio for model aliases outside its own catalog, and
//! third-party gateways vary in how they represent Responses audio and
//! Responses-Lite tool declarations. Only an exact, live recording or
//! user-selected audio attachment supplied by the sender may fill an omitted
//! slot. Never open an arbitrary path from a request or synthesize a prompt.
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, Weak},
};

const MAX_AUDIO_BYTES: u64 = 24 * 1024 * 1024;
const OMITTED_TEXT: &str = "audio content omitted because you do not support audio input";

static ACTIVE: Mutex<Vec<Weak<Clip>>> = Mutex::new(Vec::new());

pub struct Clip {
    path: String,
    canonical: Option<PathBuf>,
    mime: &'static str,
    format: &'static str,
    bytes: Vec<u8>,
}

fn sniff_audio(
    bytes: &[u8],
    ext_hint: Option<&str>,
    mime_hint: Option<&str>,
) -> Option<(&'static str, &'static str)> {
    if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WAVE") {
        return Some(("audio/wav", "wav"));
    }
    if bytes.len() >= 4 && bytes.starts_with(b"fLaC") {
        return Some(("audio/flac", "flac"));
    }
    if bytes.len() >= 4 && bytes.starts_with(b"OggS") {
        return Some(("audio/ogg", "ogg"));
    }
    if bytes.len() >= 4 && bytes.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        let audio_hint = mime_hint.is_some_and(|m| m.starts_with("audio/"))
            || ext_hint
                .is_some_and(|e| e.eq_ignore_ascii_case("weba") || e.eq_ignore_ascii_case("webm"));
        if audio_hint {
            return Some(("audio/webm", "webm"));
        }
    }
    if bytes.len() >= 3
        && (bytes.starts_with(b"ID3") || (bytes[0] == 0xFF && (bytes[1] & 0xE0) == 0xE0))
    {
        return Some(("audio/mpeg", "mp3"));
    }
    if bytes.len() >= 12 && bytes.get(4..8) == Some(b"ftyp") {
        let audio_hint = mime_hint.is_some_and(|m| m.starts_with("audio/"))
            || ext_hint.is_some_and(|e| {
                e.eq_ignore_ascii_case("m4a")
                    || e.eq_ignore_ascii_case("m4b")
                    || e.eq_ignore_ascii_case("aac")
            })
            || matches!(bytes.get(8..12), Some(b"M4A " | b"M4B "));
        if audio_hint {
            return Some(("audio/mp4", "m4a"));
        }
    }
    None
}

impl Clip {
    pub fn register(path: &str) -> Option<Arc<Self>> {
        Self::register_with_mime(path, None)
    }

    pub fn register_with_mime(path: &str, mime_hint: Option<&str>) -> Option<Arc<Self>> {
        let file = Path::new(path);
        let ext = file.extension().and_then(|e| e.to_str());
        let allowed_ext = ext.is_some_and(|e| {
            e.eq_ignore_ascii_case("wav")
                || e.eq_ignore_ascii_case("mp3")
                || e.eq_ignore_ascii_case("m4a")
                || e.eq_ignore_ascii_case("ogg")
                || e.eq_ignore_ascii_case("flac")
                || e.eq_ignore_ascii_case("webm")
                || e.eq_ignore_ascii_case("aac")
        });
        let allowed_mime = mime_hint.is_some_and(|m| m.starts_with("audio/"));
        if !allowed_ext && !allowed_mime {
            return None;
        }
        let len = file.metadata().ok()?.len();
        if !(44..=MAX_AUDIO_BYTES).contains(&len) {
            return None;
        }
        let bytes = std::fs::read(file).ok()?;
        let (mime, format) = sniff_audio(&bytes, ext, mime_hint)?;
        let clip = Arc::new(Self {
            path: path.to_owned(),
            canonical: std::fs::canonicalize(file).ok(),
            mime,
            format,
            bytes,
        });
        let mut entries = ACTIVE.lock().ok()?;
        entries.retain(|v| v.strong_count() > 0);
        entries.push(Arc::downgrade(&clip));
        Some(clip)
    }

    pub fn mime(&self) -> &'static str {
        self.mime
    }

    pub fn format(&self) -> &'static str {
        self.format
    }

    fn matches(&self, target: &str) -> bool {
        if self.path == target {
            return true;
        }
        if let Some(canon) = &self.canonical
            && (Path::new(target) == canon
                || std::fs::canonicalize(target).is_ok_and(|c| c == *canon))
        {
            return true;
        }
        false
    }
}

pub fn is_omitted_marker(text: &str) -> bool {
    let trimmed = text.trim();
    let inner = trimmed
        .strip_prefix('<')
        .and_then(|s| s.strip_suffix('>'))
        .unwrap_or(trimmed);
    inner == OMITTED_TEXT
}

pub fn parse_audio_data_url(url: &str) -> Option<(&'static str, &'static str, &str)> {
    let rest = url.strip_prefix("data:")?;
    let (meta, raw) = rest.split_once(";base64,")?;
    if raw.is_empty() {
        return None;
    }
    let media_type = meta.split(';').next()?.trim().to_ascii_lowercase();
    let (mime, format) = match media_type.as_str() {
        "audio/wav" | "audio/x-wav" | "audio/wave" | "audio/vnd.wave" => ("audio/wav", "wav"),
        "audio/mpeg" | "audio/mp3" | "audio/x-mpeg" => ("audio/mpeg", "mp3"),
        "audio/mp4" | "audio/m4a" | "audio/x-m4a" | "audio/aac" => ("audio/mp4", "m4a"),
        "audio/ogg" | "audio/opus" => ("audio/ogg", "ogg"),
        "audio/webm" => ("audio/webm", "webm"),
        "audio/flac" | "audio/x-flac" => ("audio/flac", "flac"),
        _ => return None,
    };
    Some((mime, format, raw))
}

pub fn restore(body: &mut Value) -> bool {
    let Some(input) = body["input"].as_array_mut() else {
        return false;
    };
    let mut changed = false;
    for row in input.iter_mut().rev().filter(|r| r["role"] == "user") {
        let Some(parts) = row["content"].as_array_mut() else {
            continue;
        };
        let mut i = 0;
        while i + 2 < parts.len() {
            let span = &parts[i..i + 3];
            let header = span[0]["text"].as_str().unwrap_or_default();
            let Some((index, path)) = header
                .strip_prefix("<audio name=[Audio #")
                .and_then(|s| s.strip_suffix("\">"))
                .and_then(|s| s.split_once("] path=\""))
            else {
                i += 1;
                continue;
            };
            if index.parse::<u32>().is_err()
                || span[0]["type"] != "input_text"
                || span[2]["type"] != "input_text"
                || span[2]["text"] != "</audio>"
            {
                i += 1;
                continue;
            }
            if span[1]["type"] == "input_audio" {
                parts.remove(i + 2);
                parts.remove(i);
            } else if span[1]["type"] == "input_text"
                && span[1]["text"].as_str().is_some_and(is_omitted_marker)
            {
                let clip = ACTIVE.lock().ok().and_then(|a| {
                    a.iter()
                        .rev()
                        .filter_map(Weak::upgrade)
                        .find(|v| v.matches(path))
                });
                let Some(clip) = clip else {
                    i += 3;
                    continue;
                };
                let url = format!("data:{};base64,{}", clip.mime, STANDARD.encode(&clip.bytes));
                parts.splice(i..i + 3, [json!({"type":"input_audio","audio_url":url})]);
            } else {
                i += 3;
                continue;
            }
            changed = true;
            i += 1;
        }
        // The latest user message is the only one being sent now.
        break;
    }
    changed
}

/// Restore an audio attachment when an older Core serializes it as a local
/// attachment without the three-part omission marker. The caller supplies the
/// file that was selected for this turn, so no path from the model request is
/// ever opened. Existing inline audio is left untouched.
pub fn restore_from_path(body: &mut Value, path: &str, mime_hint: Option<&str>) -> bool {
    if has_input_audio(body) {
        return false;
    }
    let Some(clip) = Clip::register_with_mime(path, mime_hint) else {
        return false;
    };
    let Some(input) = body["input"].as_array_mut() else {
        return false;
    };
    let Some(row) = input.iter_mut().rev().find(|row| row["role"] == "user") else {
        return false;
    };
    let Some(parts) = row["content"].as_array_mut() else {
        return false;
    };
    let url = format!("data:{};base64,{}", clip.mime, STANDARD.encode(&clip.bytes));
    for part in parts.iter_mut() {
        if part["type"] == "input_text" && part["text"].as_str().is_some_and(is_omitted_marker) {
            *part = json!({"type":"input_audio","audio_url":url});
            return true;
        }
    }
    // Some older cores omit the marker entirely. Appending to the current user
    // content preserves the user's text while making the audio available to a
    // Responses-capable model.
    parts.push(json!({"type":"input_audio","audio_url":url}));
    true
}

pub fn has_input_audio(body: &Value) -> bool {
    body["input"].as_array().is_some_and(|items| {
        items.iter().any(|item| {
            item["content"]
                .as_array()
                .is_some_and(|parts| parts.iter().any(|part| part["type"] == "input_audio"))
        })
    })
}

/// Convert OpenAI Responses `{"type":"input_audio","audio_url":"data:..."}`
/// into the nested `{"type":"input_audio","input_audio":{"data":...,"format":...}}`
/// schema expected by OpenRouter, LiteLLM and OpenAI-compatible Responses relays.
pub fn to_nested_input_audio(body: &mut Value) -> bool {
    let Some(items) = body["input"].as_array_mut() else {
        return false;
    };
    let mut changed = false;
    for item in items.iter_mut() {
        let Some(parts) = item["content"].as_array_mut() else {
            continue;
        };
        for part in parts.iter_mut() {
            if part["type"] == "input_audio"
                && let Some(url) = part["audio_url"].as_str()
                && let Some((_, format, raw)) = parse_audio_data_url(url)
            {
                *part = json!({
                    "type": "input_audio",
                    "input_audio": {
                        "data": raw,
                        "format": format
                    }
                });
                changed = true;
            }
        }
    }
    changed
}

/// Convert `input_audio` parts into flat `{"type":"input_audio","data":...,"format":...}`.
pub fn to_flat_input_audio(body: &mut Value) -> bool {
    let Some(items) = body["input"].as_array_mut() else {
        return false;
    };
    let mut changed = false;
    for item in items.iter_mut() {
        let Some(parts) = item["content"].as_array_mut() else {
            continue;
        };
        for part in parts.iter_mut() {
            if part["type"] != "input_audio" {
                continue;
            }
            let extracted = part["audio_url"]
                .as_str()
                .and_then(parse_audio_data_url)
                .map(|(_, format, raw)| (format.to_owned(), raw.to_owned()))
                .or_else(|| {
                    let obj = part["input_audio"].as_object()?;
                    Some((
                        obj.get("format")?.as_str()?.to_owned(),
                        obj.get("data")?.as_str()?.to_owned(),
                    ))
                });
            if let Some((format, raw)) = extracted {
                *part = json!({
                    "type": "input_audio",
                    "data": raw,
                    "format": format
                });
                changed = true;
            }
        }
    }
    changed
}

pub struct InlineAudio {
    pub item_index: usize,
    pub part_index: usize,
    pub mime: &'static str,
    pub format: &'static str,
    pub bytes: Vec<u8>,
}

pub fn extract_inline_audios(body: &Value) -> Vec<InlineAudio> {
    let mut out = Vec::new();
    let Some(items) = body["input"].as_array() else {
        return out;
    };
    for (item_index, item) in items.iter().enumerate() {
        let Some(parts) = item["content"].as_array() else {
            continue;
        };
        for (part_index, part) in parts.iter().enumerate() {
            if part["type"] != "input_audio" {
                continue;
            }
            let Some((mime, format, raw)) =
                part["audio_url"].as_str().and_then(parse_audio_data_url)
            else {
                continue;
            };
            if let Ok(bytes) = STANDARD.decode(raw)
                && !bytes.is_empty()
                && bytes.len() <= MAX_AUDIO_BYTES as usize
            {
                out.push(InlineAudio {
                    item_index,
                    part_index,
                    mime,
                    format,
                    bytes,
                });
            }
        }
    }
    out
}

pub fn apply_audio_file_ids(body: &mut Value, uploaded: &[(usize, usize, String)]) -> bool {
    let Some(items) = body["input"].as_array_mut() else {
        return false;
    };
    let mut changed = false;
    for (item_index, part_index, file_id) in uploaded {
        if let Some(part) = items
            .get_mut(*item_index)
            .and_then(|item| item["content"].as_array_mut())
            .and_then(|parts| parts.get_mut(*part_index))
            && part["type"] == "input_audio"
        {
            *part = json!({"type": "input_audio", "file_id": file_id});
            changed = true;
        }
    }
    changed
}

/// Replace the latest user message's inline `input_audio` part with a Files API `file_id`.
pub fn replace_latest_audio_file_id(body: &mut Value, file_id: &str) -> bool {
    if file_id.is_empty() {
        return false;
    }
    let Some(items) = body["input"].as_array_mut() else {
        return false;
    };
    for item in items.iter_mut().rev().filter(|r| r["role"] == "user") {
        let Some(parts) = item["content"].as_array_mut() else {
            continue;
        };
        for part in parts.iter_mut() {
            if part["type"] == "input_audio" && part.get("file_id").is_none() {
                *part = json!({"type": "input_audio", "file_id": file_id});
                return true;
            }
        }
        break;
    }
    false
}

fn strip_encrypted_schema_markers(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.remove("encrypted");
            for child in map.values_mut() {
                strip_encrypted_schema_markers(child);
            }
        }
        Value::Array(arr) => {
            for child in arr.iter_mut() {
                strip_encrypted_schema_markers(child);
            }
        }
        _ => {}
    }
}

/// Convert Codex Core's Responses-Lite extensions (`additional_tools` input items
/// and `reasoning.context`, emitted for `gpt-6.3-astra`) into standard public
/// `/v1/responses` top-level `tools` when an upstream Responses endpoint rejects
/// Responses-Lite items.
pub fn flatten_responses_lite(body: &mut Value) -> bool {
    let mut changed = false;
    if let Some(reasoning) = body.get_mut("reasoning").and_then(Value::as_object_mut)
        && reasoning.remove("context").is_some()
    {
        changed = true;
    }
    let mut lifted = Vec::new();
    if let Some(input) = body.get_mut("input").and_then(Value::as_array_mut) {
        let before = input.len();
        input.retain(|item| {
            if item["type"] == "additional_tools" {
                if let Some(groups) = item["tools"].as_array() {
                    for entry in groups {
                        if entry["type"] == "namespace" && entry["name"] == "functions" {
                            if let Some(inner) = entry["tools"].as_array() {
                                for tool in inner {
                                    let mut clean = tool.clone();
                                    strip_encrypted_schema_markers(&mut clean);
                                    lifted.push(clean);
                                }
                            }
                        } else {
                            let mut clean = entry.clone();
                            strip_encrypted_schema_markers(&mut clean);
                            lifted.push(clean);
                        }
                    }
                }
                false
            } else {
                true
            }
        });
        if input.len() != before {
            changed = true;
        }
    }
    if !lifted.is_empty() {
        let existing = body
            .as_object_mut()
            .map(|obj| obj.entry("tools").or_insert_with(|| json!([])));
        if let Some(Value::Array(tools)) = existing {
            tools.extend(lifted);
        }
    }
    changed
}

pub fn has_responses_lite(body: &Value) -> bool {
    body.get("reasoning")
        .and_then(|r| r.get("context"))
        .is_some()
        || body["input"]
            .as_array()
            .is_some_and(|items| items.iter().any(|item| item["type"] == "additional_tools"))
}

/// Build an RFC 7578 `multipart/form-data` body for `POST /v1/files` (`purpose=user_data`).
pub fn multipart_file_body(filename: &str, mime: &str, bytes: &[u8]) -> (String, Vec<u8>) {
    let boundary = format!("----CodexMedia{}", uuid::Uuid::new_v4().simple());
    let safe_name: String = filename
        .chars()
        .map(|c| match c {
            '"' | '\r' | '\n' | '\\' => '_',
            _ => c,
        })
        .collect();
    let safe_name = if safe_name.is_empty() {
        "upload.bin"
    } else {
        safe_name.as_str()
    };
    let mut body = Vec::with_capacity(bytes.len() + 384);
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"purpose\"\r\n\r\nuser_data\r\n\
             --{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{safe_name}\"\r\n\
             Content-Type: {mime}\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={boundary}"), body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_bytes_survive_both_protocols() {
        let path = std::env::temp_dir().join(format!("voice-{}.wav", uuid::Uuid::new_v4()));
        let bytes = b"RIFF\x24\x00\x00\x00WAVEfmt \x10\x00\x00\x00\x01\x00\x01\x00\x80\x3e\x00\x00\x00\x7d\x00\x00\x02\x00\x10\x00data\x02\x00\x00\x00\x34\x12";
        std::fs::write(&path, bytes).unwrap();
        let mut body = json!({"model":"test","input":[{"type":"message","role":"user","content":[
            {"type":"input_text","text":format!("<audio name=[Audio #1] path=\"{}\">",path.display())},
            {"type":"input_text","text":"audio content omitted because you do not support audio input"},
            {"type":"input_text","text":"</audio>"}]}]});
        assert!(!restore(&mut body));
        let _clip = Clip::register(path.to_str().unwrap()).unwrap();
        std::fs::remove_file(path).unwrap();
        assert!(restore(&mut body));
        let content = body["input"][0]["content"].as_array().unwrap();
        assert_eq!(content.len(), 1);
        assert_eq!(
            content[0]["audio_url"],
            format!("data:audio/wav;base64,{}", STANDARD.encode(bytes))
        );
        let (chat, _) = crate::completions::request(&body).unwrap();
        let data = &chat["messages"][0]["content"][0]["input_audio"];
        assert_eq!(data["format"], "wav");
        assert_eq!(
            STANDARD.decode(data["data"].as_str().unwrap()).unwrap(),
            bytes
        );
    }

    #[test]
    fn bracketed_omission_and_mp3_and_nested_adaptation_work() {
        let path = std::env::temp_dir().join(format!("clip-{}.mp3", uuid::Uuid::new_v4()));
        let mut mp3 = vec![b'I', b'D', b'3', 3, 0, 0, 0, 0, 0, 0];
        mp3.extend_from_slice(&[0u8; 64]);
        std::fs::write(&path, &mp3).unwrap();
        let _clip = Clip::register(path.to_str().unwrap()).unwrap();
        std::fs::remove_file(&path).unwrap();
        let mut body = json!({"model":"gemini-2.5-pro","input":[{"type":"message","role":"user","content":[
            {"type":"input_text","text":format!("<audio name=[Audio #1] path=\"{}\">", path.display())},
            {"type":"input_text","text":"<audio content omitted because you do not support audio input>"},
            {"type":"input_text","text":"</audio>"}]}]});
        assert!(restore(&mut body));
        assert_eq!(
            body["input"][0]["content"][0]["audio_url"],
            format!("data:audio/mpeg;base64,{}", STANDARD.encode(&mp3))
        );
        let mut nested = body.clone();
        assert!(to_nested_input_audio(&mut nested));
        assert_eq!(
            nested["input"][0]["content"][0]["input_audio"]["format"],
            "mp3"
        );
        let mut by_id = body.clone();
        assert!(replace_latest_audio_file_id(&mut by_id, "file-audio-1"));
        assert_eq!(by_id["input"][0]["content"][0]["file_id"], "file-audio-1");
    }

    #[test]
    fn local_audio_path_is_inlined_when_core_omits_the_marker() {
        let path = std::env::temp_dir().join(format!("local-audio-{}.wav", uuid::Uuid::new_v4()));
        let bytes = b"RIFF\x24\x00\x00\x00WAVEfmt \x10\x00\x00\x00\x01\x00\x01\x00\x80\x3e\x00\x00\x00\x7d\x00\x00\x02\x00\x10\x00data\x02\x00\x00\x00\x34\x12";
        std::fs::write(&path, bytes).unwrap();
        let mut body = json!({"input":[{"type":"message","role":"user","content":[
            {"type":"input_text","text":"请听这段录音"}]}]});
        assert!(restore_from_path(
            &mut body,
            path.to_str().unwrap(),
            Some("audio/wav")
        ));
        assert_eq!(body["input"][0]["content"].as_array().unwrap().len(), 2);
        assert_eq!(body["input"][0]["content"][1]["type"], "input_audio");
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn flatten_responses_lite_lifts_additional_tools_and_strips_context() {
        let mut body = json!({
            "model": "gpt-6.3-astra",
            "reasoning": {"effort": "low", "context": "all_turns"},
            "input": [
                {
                    "type": "additional_tools",
                    "id": "at_1",
                    "role": "developer",
                    "tools": [{
                        "type": "namespace",
                        "name": "functions",
                        "tools": [
                            {"type": "custom", "name": "exec", "description": "run"},
                            {"type": "function", "name": "wait", "parameters": {"type": "object", "properties": {"msg": {"type": "string", "encrypted": true}}}}
                        ]
                    }]
                },
                {"type": "message", "role": "user", "content": [{"type": "input_text", "text": "hi"}]}
            ]
        });
        assert!(has_responses_lite(&body));
        assert!(flatten_responses_lite(&mut body));
        assert!(!has_responses_lite(&body));
        assert!(body["reasoning"].get("context").is_none());
        assert_eq!(body["input"].as_array().unwrap().len(), 1);
        let tools = body["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 2);
        assert_eq!(tools[0]["name"], "exec");
        assert!(
            tools[1]["parameters"]["properties"]["msg"]
                .get("encrypted")
                .is_none()
        );
    }
}
