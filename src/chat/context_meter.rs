//! A token event belongs to a turn, even after the worker has parked it.
//! The thread/read response does not include usage, so a cold read can fill
//! the meter from the newest Core token record without replaying a transcript.
use super::*;
use codex_link::Tokens;
use std::{
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, TryRecvError, sync_channel},
};

#[derive(Default)]
pub struct Meter {
    latest: String,
    read: Option<Receiver<Option<Tokens>>>,
}

const TAIL: u64 = 512 * 1024;

fn from_tail(bytes: &[u8], expected: &str) -> Option<Tokens> {
    for line in bytes.rsplit(|&b| b == b'\n') {
        // Never inspect chat messages or tool output as token records.
        if line.len() > 16_384
            || !line.starts_with(b"{")
            || !line
                .windows(11)
                .any(|v| v == b"\"event_msg\"" || v == b"\"compacted\"")
        {
            continue;
        }
        let Ok(event) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        if event["type"] == "compacted" {
            return None;
        }
        if event["type"] != "event_msg" {
            continue;
        }
        let p = &event["payload"];
        match p["type"].as_str() {
            Some("thread_rolled_back" | "context_compacted") => return None,
            Some("task_complete" | "task_started")
                if !expected.is_empty() && p["turn_id"].as_str().is_some_and(|t| t != expected) =>
            {
                return None;
            }
            Some("token_count") => {
                let info = &p["info"];
                if let Some(used) = info["last_token_usage"]["total_tokens"]
                    .as_u64()
                    .filter(|n| *n > 0)
                {
                    return Some(Tokens {
                        used,
                        window: info["model_context_window"].as_u64().unwrap_or_default(),
                    });
                }
            }
            _ => {}
        }
    }
    None
}

fn read_meter(root: &Path, path: &Path, id: &str, turn: &str) -> Option<Tokens> {
    if id.is_empty() || id.len() > 96 || !id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
    {
        return None;
    }
    let name = path.file_name()?.to_str()?;
    if !name.starts_with("rollout-")
        || !name.ends_with(&format!("-{id}.jsonl"))
        || !path.starts_with(root)
        || !path
            .canonicalize()
            .ok()?
            .starts_with(root.canonicalize().ok()?)
    {
        return None;
    }
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let offset = len.saturating_sub(TAIL);
    f.seek(SeekFrom::Start(offset)).ok()?;
    let mut buf = Vec::with_capacity((len - offset) as usize);
    f.take(TAIL).read_to_end(&mut buf).ok()?;
    // A seek into a quoted JSON payload is never the start of a real event.
    let pos = if offset == 0 {
        0
    } else {
        buf.iter().position(|&b| b == b'\n')? + 1
    };
    from_tail(&buf[pos..], turn)
}

impl Meter {
    fn poll(&mut self, ctx: &Context, usage: &mut u64, window: &mut u64) {
        let Some(rx) = &self.read else { return };
        let result = rx.try_recv();
        if matches!(result, Err(TryRecvError::Empty)) {
            ctx.request_repaint_after(std::time::Duration::from_millis(32));
            return;
        }
        self.read = None;
        if let Ok(Some(tokens)) = result
            && *usage == 0
        {
            *usage = tokens.used;
            if *window == 0 {
                *window = tokens.window;
            }
        }
    }
    pub(super) fn started(&mut self, id: &str) {
        if !id.is_empty() && self.latest != id {
            self.latest.clear();
            self.latest.push_str(id);
        }
    }
}

impl Chat {
    pub(super) fn poll_context(&mut self, ctx: &Context) {
        self.meter.poll(ctx, &mut self.usage, &mut self.window);
        for doc in &mut self.background {
            doc.meter.poll(ctx, &mut doc.usage, &mut doc.window);
        }
    }
    pub(super) fn restore_context(&mut self, thread: &Value, source: Option<&str>) {
        let id = &self.active.id;
        let last = thread["turns"]
            .as_array()
            .and_then(|v| v.last())
            .and_then(|v| v["id"].as_str())
            .unwrap_or_default();
        self.meter.started(if self.turn.is_empty() {
            last
        } else {
            &self.turn
        });
        if self.temporary || id.is_empty() || last.is_empty() || self.usage != 0 {
            return;
        }
        if let Some((_, _, tokens)) = self
            .recent_usage
            .iter()
            .rev()
            .find(|(key, turn, _)| (key == id || Some(key.as_str()) == source) && turn == last)
        {
            self.usage = tokens.used;
            self.window = tokens.window;
            return;
        }
        let Some(path) = thread["path"].as_str().filter(|p| !p.is_empty()) else {
            return;
        };
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let Some(root) = self.engine.sessions.clone() else {
            return;
        };
        let path = PathBuf::from(path.strip_prefix(r"\\?\").unwrap_or(path));
        let id = id.clone();
        let turn = last.to_owned();
        let (tx, rx) = sync_channel(1);
        self.meter.read = Some(rx);
        runtime.spawn_blocking(move || {
            let _ = tx.send(read_meter(&root, &path, &id, &turn));
        });
    }

    pub(super) fn observe_context(&mut self, p: &Value) {
        let id = p["turnId"].as_str().unwrap_or_default();
        let expected = if self.turn.is_empty() {
            self.meter.latest.as_str()
        } else {
            &self.turn
        };
        if !id.is_empty() && !expected.is_empty() && id != expected {
            return;
        }
        let u = &p["tokenUsage"];
        if let Some(window) = u["modelContextWindow"].as_u64().filter(|n| *n > 0) {
            self.window = window;
        }
        let last = &u["last"];
        let Some(used) = last["totalTokens"]
            .as_u64()
            .or_else(|| {
                last["inputTokens"]
                    .as_u64()?
                    .checked_add(last["outputTokens"].as_u64()?)
            })
            .filter(|n| *n > 0)
        else {
            return;
        };
        self.meter.read = None;
        self.meter.started(id);
        self.usage = used;
        if !self.temporary && !self.meter.latest.is_empty() {
            let tokens = Tokens {
                used,
                window: self.window,
            };
            if let Some((_, _, value)) = self
                .recent_usage
                .back_mut()
                .filter(|(key, turn, _)| key == &self.active.id && turn == &self.meter.latest)
            {
                *value = tokens;
            } else {
                if self.recent_usage.len() >= 256 {
                    self.recent_usage.pop_front();
                }
                self.recent_usage.push_back((
                    self.active.id.clone(),
                    self.meter.latest.clone(),
                    tokens,
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn packet(turn: &str, used: u64, window: u64) -> Value {
        json!({"method":"thread/tokenUsage/updated","params":{"threadId":"one","turnId":turn,"tokenUsage":{"modelContextWindow":window,"last":{"totalTokens":used}}}})
    }
    #[tokio::test]
    async fn live_sample_beats_an_empty_or_delayed_record_and_stays_with_its_turn() {
        let (engine, _wire) = Engine::test_channel();
        let mut chat = Chat::with_engine(engine, &Settings::default());
        chat.active.id = "one".into();
        chat.ready = true;
        chat.notify(packet("a", 8730, 258400));
        assert_eq!((chat.usage, chat.window), (8730, 258400));
        chat.notify(json!({"method":"turn/started","params":{"threadId":"one","turn":{"id":"b"}}}));
        let (tx, rx) = sync_channel(1);
        chat.meter.read = Some(rx);
        tx.send(Some(Tokens {
            used: 50,
            window: 60,
        }))
        .unwrap();
        chat.notify(packet("b", 9120, 0));
        chat.poll_context(&Context::default());
        chat.notify(packet("a", 1000, 2000));
        chat.notify(packet("b", 0, 0));
        assert_eq!((chat.usage, chat.window), (9120, 258400));
        chat.notify(json!({"method":"turn/completed","params":{"threadId":"one","turn":{"id":"b","status":"completed"}}}));
        chat.notify(packet("a", 11, 20));
        assert_eq!((chat.usage, chat.window), (9120, 258400));
        chat.notify(packet("b", 9321, 0));
        assert_eq!((chat.usage, chat.window), (9321, 258400));
        chat.usage = 0;
        chat.window = 0;
        chat.meter = Default::default();
        chat.active.id = "fork".into();
        chat.restore_context(&json!({"turns":[{"id":"b"}]}), None);
        assert_eq!(chat.usage, 0);
        chat.restore_context(&json!({"turns":[{"id":"a"}]}), Some("one"));
        assert_eq!((chat.usage, chat.window), (8730, 258400));
    }
    #[test]
    fn cold_restore_rejects_wrong_files_and_invalidation_records() {
        let temp = tempfile::tempdir().unwrap();
        let p = temp.path().join("rollout-today-abc.jsonl");
        let count = json!({"type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"total_tokens":25000},"model_context_window":258400}}});
        let end = json!({"type":"event_msg","payload":{"type":"task_complete","turn_id":"t"}});
        let text = format!(
            "{}\n{count}\n{end}\n{{\"type\":\"event_msg\",\"payload\":",
            "a".repeat(601 * 1024)
        );
        std::fs::write(&p, text).unwrap();
        assert_eq!(
            read_meter(temp.path(), &p, "abc", "t"),
            Some(Tokens {
                used: 25000,
                window: 258400
            })
        );
        assert_eq!(read_meter(temp.path(), &p, "abc", "other"), None);
        assert_eq!(read_meter(temp.path(), &p, "bad", "t"), None);
        assert_eq!(read_meter(&temp.path().join("sub"), &p, "abc", "t"), None);
        for marker in [
            json!({"type":"compacted"}),
            json!({"type":"event_msg","payload":{"type":"thread_rolled_back"}}),
        ] {
            assert_eq!(
                from_tail(format!("{count}\n{marker}\n").as_bytes(), "t"),
                None
            );
        }
    }
}
