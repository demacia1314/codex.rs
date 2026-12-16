//! Core can omit native audio for model aliases outside its own catalog.
//! Only an exact, live recording supplied by the sender may fill that slot.
//! Never open a path from a request or synthesize a text prompt.
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, Weak},
};

static ACTIVE: Mutex<Vec<Weak<Clip>>> = Mutex::new(Vec::new());
pub struct Clip {
    path: String,
    canonical: Option<PathBuf>,
    bytes: Vec<u8>,
}

impl Clip {
    pub fn register(path: &str) -> Option<Arc<Self>> {
        let file = Path::new(path);
        if !file.extension()?.eq_ignore_ascii_case("wav")
            || !(44..=4_500_000).contains(&file.metadata().ok()?.len())
        {
            return None;
        }
        let bytes = std::fs::read(file).ok()?;
        if !bytes.starts_with(b"RIFF") || bytes.get(8..12) != Some(b"WAVE") {
            return None;
        }
        let clip = Arc::new(Self {
            path: path.to_owned(),
            canonical: std::fs::canonicalize(file).ok(),
            bytes,
        });
        let mut entries = ACTIVE.lock().ok()?;
        entries.retain(|v| v.strong_count() > 0);
        entries.push(Arc::downgrade(&clip));
        Some(clip)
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
                && span[1]["text"] == "audio content omitted because you do not support audio input"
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
                let url = format!("data:audio/wav;base64,{}", STANDARD.encode(&clip.bytes));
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn voice_bytes_survive_both_protocols() {
        let path = std::env::temp_dir().join(format!("voice-{}.wav", uuid::Uuid::new_v4()));
        let bytes=b"RIFF\x24\x00\x00\x00WAVEfmt \x10\x00\x00\x00\x01\x00\x01\x00\x80\x3e\x00\x00\x00\x7d\x00\x00\x02\x00\x10\x00data\x02\x00\x00\x00\x34\x12";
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
}
