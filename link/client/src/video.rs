//! Live local video clip registry and Responses/Chat multimodal injection.
//! Only explicitly user-attached video files registered by the host may be
//! read. Never open arbitrary paths from prompts or model responses.
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, Weak},
};

pub const MAX_VIDEO_BYTES: u64 = 48 * 1024 * 1024;
pub const MAX_INLINE_VIDEO_BYTES: u64 = 20 * 1024 * 1024;

static ACTIVE: Mutex<Vec<Weak<Clip>>> = Mutex::new(Vec::new());

pub struct Clip {
    alias_key: String,
    alias_canonical: Option<PathBuf>,
    video_path: PathBuf,
    name: String,
    mime: &'static str,
    size: u64,
}

pub fn sniff_video_mime(path: &Path, mime_hint: Option<&str>) -> Option<&'static str> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    let hint = mime_hint.map(str::to_ascii_lowercase);
    let header = {
        use std::io::Read;
        let mut f = std::fs::File::open(path).ok()?;
        let mut buf = [0u8; 16];
        let n = f.read(&mut buf).ok()?;
        buf[..n].to_vec()
    };
    if header.len() >= 12 && header.get(4..8) == Some(b"ftyp") {
        let brand = header.get(8..12).unwrap_or(&[]);
        if brand == b"qt  "
            || ext.as_deref() == Some("mov")
            || hint.as_deref() == Some("video/quicktime")
        {
            return Some("video/quicktime");
        }
        return Some("video/mp4");
    }
    if header.len() >= 4 && header.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        if ext.as_deref() == Some("mkv") || hint.as_deref() == Some("video/x-matroska") {
            return Some("video/x-matroska");
        }
        return Some("video/webm");
    }
    if header.len() >= 12 && header.starts_with(b"RIFF") && header.get(8..12) == Some(b"AVI ") {
        return Some("video/x-msvideo");
    }
    match ext.as_deref() {
        Some("mp4" | "m4v") => Some("video/mp4"),
        Some("mov") => Some("video/quicktime"),
        Some("webm") => Some("video/webm"),
        Some("mkv") => Some("video/x-matroska"),
        Some("avi") => Some("video/x-msvideo"),
        _ => match hint.as_deref() {
            Some("video/mp4") => Some("video/mp4"),
            Some("video/quicktime") => Some("video/quicktime"),
            Some("video/webm") => Some("video/webm"),
            Some("video/x-matroska") => Some("video/x-matroska"),
            Some("video/x-msvideo") => Some("video/x-msvideo"),
            _ => None,
        },
    }
}

impl Clip {
    /// Register a live video file associated with the generated fallback image
    /// (`alias_key`, e.g. `frames-<uuid>.jpg`).
    pub fn register(
        alias_key: &str,
        video_path: &str,
        mime_hint: Option<&str>,
    ) -> Option<Arc<Self>> {
        let path = PathBuf::from(video_path);
        let meta = std::fs::metadata(&path).ok()?;
        if !meta.is_file() || !(1..=MAX_VIDEO_BYTES).contains(&meta.len()) {
            return None;
        }
        let mime = sniff_video_mime(&path, mime_hint)?;
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.is_empty())
            .unwrap_or("video.mp4")
            .to_owned();
        let clip = Arc::new(Self {
            alias_key: alias_key.to_owned(),
            alias_canonical: std::fs::canonicalize(alias_key).ok(),
            video_path: std::fs::canonicalize(&path).unwrap_or(path),
            name,
            mime,
            size: meta.len(),
        });
        let mut entries = ACTIVE.lock().ok()?;
        entries.retain(|v| v.strong_count() > 0);
        entries.push(Arc::downgrade(&clip));
        Some(clip)
    }

    pub fn path(&self) -> &Path {
        &self.video_path
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn mime(&self) -> &'static str {
        self.mime
    }

    pub fn size(&self) -> u64 {
        self.size
    }

    pub fn read_bytes(&self) -> Option<Vec<u8>> {
        let meta = std::fs::metadata(&self.video_path).ok()?;
        if !meta.is_file() || meta.len() > MAX_VIDEO_BYTES {
            return None;
        }
        std::fs::read(&self.video_path).ok()
    }

    fn matches(&self, target: &str) -> bool {
        if self.alias_key == target {
            return true;
        }
        if let Some(canon) = &self.alias_canonical
            && (Path::new(target) == canon
                || std::fs::canonicalize(target).is_ok_and(|c| c == *canon))
        {
            return true;
        }
        false
    }
}

/// Models supporting OpenAI Responses API `input_video_reference` + `video_read`
/// server execution (e.g. `gpt-6.3-astra`).
pub fn supports_responses_video_read(model: &str) -> bool {
    let lower = model.to_ascii_lowercase();
    lower.contains("astra")
}

/// Models commonly accepting inline base64 `video_url` / `input_video` payloads.
pub fn supports_inline_video(model: &str) -> bool {
    let lower = model.to_ascii_lowercase();
    lower.contains("astra")
        || lower.contains("gemini")
        || lower.contains("qwen") && (lower.contains("vl") || lower.contains("omni"))
        || lower.contains("glm-4v")
        || lower.contains("glm-4.5v")
        || lower.contains("internvl")
        || lower.contains("kimi-vl")
}

/// Find registered desktop video clips referenced by `<image name=[Image #N] path="...">`
/// spans in the latest user message. Returns `(part_start_index, clip)`.
pub fn find_registered_spans(body: &Value) -> Vec<(usize, Arc<Clip>)> {
    let mut found = Vec::new();
    let Some(input) = body["input"].as_array() else {
        return found;
    };
    let Some(row) = input.iter().rev().find(|r| r["role"] == "user") else {
        return found;
    };
    let Some(parts) = row["content"].as_array() else {
        return found;
    };
    let active: Vec<Arc<Clip>> = ACTIVE
        .lock()
        .ok()
        .map(|entries| entries.iter().rev().filter_map(Weak::upgrade).collect())
        .unwrap_or_default();
    if active.is_empty() {
        return found;
    }
    let mut i = 0;
    while i + 2 < parts.len() {
        let span = &parts[i..i + 3];
        let header = span[0]["text"].as_str().unwrap_or_default();
        if let Some((index, path)) = header
            .strip_prefix("<image name=[Image #")
            .and_then(|s| s.strip_suffix("\">"))
            .and_then(|s| s.split_once("] path=\""))
            && index.parse::<u32>().is_ok()
            && span[0]["type"] == "input_text"
            && span[1]["type"] == "input_image"
            && span[2]["type"] == "input_text"
            && span[2]["text"] == "</image>"
            && let Some(clip) = active.iter().find(|c| c.matches(path))
        {
            found.push((i, clip.clone()));
            i += 3;
            continue;
        }
        i += 1;
    }
    found
}

fn ensure_video_read_tool(body: &mut Value) {
    let Some(obj) = body.as_object_mut() else {
        return;
    };
    let entry = obj.entry("tools").or_insert_with(|| json!([]));
    let Some(tools) = entry.as_array_mut() else {
        return;
    };
    if !tools.iter().any(|t| t["type"] == "video_read") {
        tools.push(json!({"type": "video_read", "execution": "server"}));
    }
}

/// Replace desktop `<image ...>` video sheet spans with OpenAI Responses
/// `input_video_reference` + `video_read` tool.
pub fn inject_spans_file_ids(body: &mut Value, replacements: &[(usize, String)]) -> bool {
    if replacements.is_empty() {
        return false;
    }
    let Some(input) = body["input"].as_array_mut() else {
        return false;
    };
    let Some(row) = input.iter_mut().rev().find(|r| r["role"] == "user") else {
        return false;
    };
    let Some(parts) = row["content"].as_array_mut() else {
        return false;
    };
    let mut ordered = replacements.to_vec();
    ordered.sort_by_key(|a| std::cmp::Reverse(a.0));
    let mut changed = false;
    for (start, file_id) in ordered {
        if start + 2 < parts.len() && !file_id.is_empty() {
            parts.splice(
                start..start + 3,
                [json!({
                    "type": "input_video_reference",
                    "execution": "server",
                    "file_id": file_id
                })],
            );
            changed = true;
        }
    }
    if changed {
        ensure_video_read_tool(body);
    }
    changed
}

/// Replace desktop `<image ...>` video sheet spans with inline `input_video`
/// (`video_url: data:<mime>;base64,...`).
pub fn inject_spans_inline(
    body: &mut Value,
    replacements: &[(usize, &'static str, Vec<u8>)],
) -> bool {
    if replacements.is_empty() {
        return false;
    }
    let Some(input) = body["input"].as_array_mut() else {
        return false;
    };
    let Some(row) = input.iter_mut().rev().find(|r| r["role"] == "user") else {
        return false;
    };
    let Some(parts) = row["content"].as_array_mut() else {
        return false;
    };
    let mut ordered: Vec<_> = replacements.iter().collect();
    ordered.sort_by_key(|a| std::cmp::Reverse(a.0));
    let mut changed = false;
    for (start, mime, bytes) in ordered {
        if *start + 2 < parts.len()
            && !bytes.is_empty()
            && bytes.len() <= MAX_INLINE_VIDEO_BYTES as usize
        {
            let url = format!("data:{mime};base64,{}", STANDARD.encode(bytes));
            parts.splice(
                *start..*start + 3,
                [json!({
                    "type": "input_video",
                    "video_url": url
                })],
            );
            changed = true;
        }
    }
    changed
}

fn strip_android_frames_suffix(parts: &mut [Value]) {
    for part in parts.iter_mut() {
        if part["type"] == "input_text"
            && let Some(text) = part["text"].as_str()
            && text.contains(" · 4 frames")
        {
            part["text"] = json!(text.replace(" · 4 frames", ""));
        }
    }
}

fn replace_user_images(body: &mut Value, frame_count: usize, replacement: Value) -> bool {
    if frame_count == 0 {
        return false;
    }
    let Some(input) = body["input"].as_array_mut() else {
        return false;
    };
    let Some(row) = input.iter_mut().rev().find(|r| r["role"] == "user") else {
        return false;
    };
    let Some(parts) = row["content"].as_array_mut() else {
        return false;
    };
    let image_positions: Vec<usize> = parts
        .iter()
        .enumerate()
        .filter_map(|(i, p)| (p["type"] == "input_image").then_some(i))
        .collect();
    if image_positions.len() < frame_count {
        return false;
    }
    let targets = &image_positions[image_positions.len() - frame_count..];
    let insert_at = targets[0];
    for &idx in targets.iter().rev() {
        // Also remove any Core <image ...> / </image> wrappers adjacent to this frame.
        if idx + 1 < parts.len()
            && parts[idx + 1]["type"] == "input_text"
            && parts[idx + 1]["text"] == "</image>"
        {
            parts.remove(idx + 1);
        }
        parts.remove(idx);
        if idx > 0
            && parts[idx - 1]["type"] == "input_text"
            && parts[idx - 1]["text"]
                .as_str()
                .is_some_and(|t| t.starts_with("<image name=[Image #"))
        {
            parts.remove(idx - 1);
        }
    }
    let clamped = insert_at.min(parts.len());
    parts.insert(clamped, replacement);
    strip_android_frames_suffix(parts);
    true
}

/// Android helper: replace the `frame_count` fallback frame `input_image` parts
/// in the latest user message with `input_video_reference` + `video_read` tool.
pub fn inject_user_frames_file_id(body: &mut Value, frame_count: usize, file_id: &str) -> bool {
    if file_id.is_empty() {
        return false;
    }
    let replaced = replace_user_images(
        body,
        frame_count,
        json!({
            "type": "input_video_reference",
            "execution": "server",
            "file_id": file_id
        }),
    );
    if replaced {
        ensure_video_read_tool(body);
    }
    replaced
}

/// Android helper: replace the `frame_count` fallback frame `input_image` parts
/// in the latest user message with inline `input_video` (`data:<mime>;base64,...`).
pub fn inject_user_frames_inline(
    body: &mut Value,
    frame_count: usize,
    mime: &str,
    bytes: &[u8],
) -> bool {
    if bytes.is_empty() || bytes.len() > MAX_INLINE_VIDEO_BYTES as usize {
        return false;
    }
    let url = format!("data:{mime};base64,{}", STANDARD.encode(bytes));
    replace_user_images(
        body,
        frame_count,
        json!({
            "type": "input_video",
            "video_url": url
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_video_spans_upgrade_to_astra_reference_and_inline_video() {
        let dir = std::env::temp_dir();
        let sheet = dir.join(format!("frames-{}.jpg", uuid::Uuid::new_v4()));
        let movie = dir.join(format!("clip-{}.mp4", uuid::Uuid::new_v4()));
        std::fs::write(&sheet, b"\xff\xd8\xff\xd9").unwrap();
        let mp4 = b"\x00\x00\x00\x18ftypmp42\x00\x00\x00\x00mp42isom";
        std::fs::write(&movie, mp4).unwrap();
        let clip = Clip::register(sheet.to_str().unwrap(), movie.to_str().unwrap(), None).unwrap();
        assert_eq!(clip.mime(), "video/mp4");
        let base = json!({
            "model": "gpt-6.3-astra",
            "input": [{
                "type": "message",
                "role": "user",
                "content": [
                    {"type": "input_text", "text": format!("<image name=[Image #1] path=\"{}\">", sheet.display())},
                    {"type": "input_image", "image_url": "data:image/jpeg;base64,/9j/"},
                    {"type": "input_text", "text": "</image>"},
                    {"type": "input_text", "text": "What happens in this clip?"}
                ]
            }]
        });
        let spans = find_registered_spans(&base);
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].0, 0);

        let mut astra = base.clone();
        assert!(inject_spans_file_ids(
            &mut astra,
            &[(0, "file-vid-1".into())]
        ));
        assert_eq!(
            astra["input"][0]["content"][0],
            json!({"type":"input_video_reference","execution":"server","file_id":"file-vid-1"})
        );
        assert_eq!(
            astra["tools"][0],
            json!({"type":"video_read","execution":"server"})
        );

        let mut inline = base.clone();
        assert!(inject_spans_inline(
            &mut inline,
            &[(0, clip.mime(), mp4.to_vec())]
        ));
        assert_eq!(inline["input"][0]["content"][0]["type"], "input_video");
        let (chat, _) = crate::completions::request(&inline).unwrap();
        assert_eq!(chat["messages"][0]["content"][0]["type"], "video_url");
        assert!(
            chat["messages"][0]["content"][0]["video_url"]["url"]
                .as_str()
                .unwrap()
                .starts_with("data:video/mp4;base64,")
        );

        let _ = std::fs::remove_file(sheet);
        let _ = std::fs::remove_file(movie);
    }

    #[test]
    fn android_frame_replacement_strips_four_frames_suffix() {
        let mut body = json!({
            "model": "gpt-6.3-astra",
            "input": [{
                "type": "message",
                "role": "user",
                "content": [
                    {"type": "input_image", "image_url": "data:image/jpeg;base64,a"},
                    {"type": "input_image", "image_url": "data:image/jpeg;base64,b"},
                    {"type": "input_image", "image_url": "data:image/jpeg;base64,c"},
                    {"type": "input_image", "image_url": "data:image/jpeg;base64,d"},
                    {"type": "input_text", "text": "Look at this\n[clip.mp4] · 4 frames"}
                ]
            }]
        });
        assert!(inject_user_frames_file_id(&mut body, 4, "file-123"));
        let content = body["input"][0]["content"].as_array().unwrap();
        assert_eq!(content.len(), 2);
        assert_eq!(content[0]["type"], "input_video_reference");
        assert_eq!(content[0]["file_id"], "file-123");
        assert_eq!(content[1]["text"], "Look at this\n[clip.mp4]");
        assert_eq!(
            body["tools"][0],
            json!({"type":"video_read","execution":"server"})
        );
    }
}
