//! Incremental Android SSE bridge. A VM read may split a line or even one
//! UTF-8 code point, and a single read can also contain many complete events.
use super::{Translation, request};
use anyhow::{Result, ensure};
use serde_json::Value;
use std::io::Write;

const FIELD_LIMIT: usize = 4 * 1024 * 1024;
const BODY_LIMIT: usize = 16 * 1024 * 1024;
const RESPONSE_LIMIT: usize = 12 * 1024 * 1024;
const WAIT: u8 = 0;
const FINISHING: u8 = 1;
const COMPLETED: u8 = 2;

pub struct ChatStream {
    state: Option<Translation>,
    first: bool,
    cr: bool,
    line: Vec<u8>,
    data: Vec<u8>,
    total: usize,
    pending: Vec<Value>,
    error: &'static str,
}

impl ChatStream {
    pub fn begin(body: &[u8], zh: bool) -> Result<(Self, Vec<u8>)> {
        ensure!(body.len() <= RESPONSE_LIMIT);
        let (payload, names) = request(&serde_json::from_slice(body)?)?;
        let encoded = serde_json::to_vec(&payload)?;
        ensure!(encoded.len() <= RESPONSE_LIMIT);
        let state = Translation::new(names);
        let pending = vec![state.created()];
        Ok((
            Self {
                state: Some(state),
                first: true,
                cr: false,
                line: vec![],
                data: vec![],
                total: 0,
                pending,
                error: if zh {
                    "Chat Completions 流中断或输出不完整"
                } else {
                    "Incomplete Chat Completions stream."
                },
            },
            encoded,
        ))
    }

    fn line(&mut self) -> Result<bool> {
        let mut line = self.line.as_slice();
        if self.first {
            self.first = false;
            line = line.strip_prefix(b"\xef\xbb\xbf").unwrap_or(line);
        }
        if line.is_empty() {
            if self.data.is_empty() {
                return Ok(false);
            }
            self.data.pop();
            let done = self
                .state
                .as_mut()
                .expect("active stream")
                .accept(std::str::from_utf8(&self.data)?, &mut self.pending)?;
            self.data.clear();
            return Ok(done);
        }
        if let Some(value) = line.strip_prefix(b"data:") {
            let field = value.strip_prefix(b" ").unwrap_or(value);
            ensure!(self.data.len() + field.len() < FIELD_LIMIT);
            self.data.extend_from_slice(field);
            self.data.push(b'\n');
        }
        Ok(false)
    }
    fn ingest(&mut self, chunk: &[u8]) -> Result<bool> {
        ensure!(chunk.len() <= BODY_LIMIT - self.total);
        self.total += chunk.len();
        for &byte in chunk {
            if byte == b'\n' && std::mem::take(&mut self.cr) {
                continue;
            }
            self.cr = byte == b'\r';
            if self.cr || byte == b'\n' {
                let done = self.line()?;
                self.line.clear();
                if done {
                    return Ok(true);
                }
            } else {
                ensure!(self.line.len() < FIELD_LIMIT);
                self.line.push(byte);
            }
        }
        Ok(false)
    }

    /// The first byte is a local status for the Java transport. Only the
    /// remaining UTF-8 SSE bytes go over the loopback socket to Core.
    pub fn feed(&mut self, chunk: &[u8], eof: bool, broken: bool) -> Result<Vec<u8>> {
        ensure!(self.state.is_some(), "already closed");
        let result = self.ingest(chunk);
        let failed =
            broken || result.is_err() || (eof && (!self.line.is_empty() || !self.data.is_empty()));
        let terminal = failed || eof || result.unwrap_or(false);
        let status = if terminal {
            self.state
                .take()
                .expect("active stream")
                .finish(failed, self.error, &mut self.pending);
            COMPLETED
        } else if self.state.as_ref().is_some_and(Translation::finishing) {
            FINISHING
        } else {
            WAIT
        };
        let mut encoded = vec![status];
        for event in self.pending.drain(..) {
            let kind = event["type"].as_str().expect("typed response");
            write!(encoded, "event: {kind}\ndata: ")?;
            serde_json::to_writer(&mut encoded, &event)?;
            encoded.extend_from_slice(b"\n\n");
        }
        Ok(encoded)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn basic() -> ChatStream {
        ChatStream::begin(br#"{"input":"hello","model":"echo"}"#, false)
            .unwrap()
            .0
    }
    fn collect(stream: &mut ChatStream, bytes: &[u8], size: usize) -> Vec<Value> {
        let mut output = String::new();
        for chunk in bytes.chunks(size) {
            let batch = stream.feed(chunk, false, false).unwrap();
            output.push_str(std::str::from_utf8(&batch[1..]).unwrap());
        }
        output
            .lines()
            .filter_map(|l| l.strip_prefix("data: "))
            .map(|s| serde_json::from_str(s).unwrap())
            .collect()
    }

    #[test]
    fn boundaries_multiline_utf8_usage_and_late_frames() {
        let s = concat!(
            "\u{feff}: ping\r\nevent: message\r\ndata: {\"choices\":\r\n",
            "data: [{\"delta\":{\"reasoning_content\":\"do not send\",\"content\":\"明早🐈\"},\"finish_reason\":\"stop\"}]}\r\n\r\n",
            "data:{\"usage\":{\"prompt_tokens\":117,\"completion_tokens\":5}}\r\r",
            "data: [DONE]\n\n"
        );
        for size in 1..=s.len() {
            let mut session = basic();
            let events = collect(&mut session, s.as_bytes(), size);
            let last = events.last().unwrap();
            assert_eq!(events[0]["type"], "response.created");
            assert_eq!(last["type"], "response.completed");
            assert_eq!(last["response"]["usage"]["total_tokens"], 122);
            assert_eq!(
                last["response"]["output"][0]["content"][0]["text"],
                "明早🐈"
            );
            assert!(!format!("{events:?}").contains("do not send"));
            assert!(session.feed(b"data: [DONE]\n\n", false, false).is_err());
        }
    }

    #[test]
    fn stream_state_cannot_cross_requests() {
        let body = json!({"model":"local","input":"test","tools":[{"type":"namespace","name":"notes","tools":[{"type":"function","name":"open"}]}]});
        let (mut one, packet) =
            ChatStream::begin(&serde_json::to_vec(&body).unwrap(), true).unwrap();
        let mut two = basic();
        let packet: Value = serde_json::from_slice(&packet).unwrap();
        assert_eq!(packet["messages"][0]["content"], "test");
        assert_eq!(packet["stream_options"]["include_usage"], true);
        let name = &packet["tools"][0]["function"]["name"];
        let part = json!({"choices":[{"delta":{"tool_calls":[{"id":"once","index":0,"function":{"name":name,"arguments":"{\"id\":"}}]}}]});
        let end = json!({"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"2}"}}]},"finish_reason":"tool_calls"}]});
        let data = format!("data: {part}\n\ndata: {end}\n\ndata: [DONE]\n\n");
        let success = collect(&mut one, data.as_bytes(), 3);
        let failure = collect(&mut two, data.as_bytes(), 12);
        let tool = &success.last().unwrap()["response"]["output"][0];
        assert_eq!(tool["namespace"], "notes");
        assert_eq!(tool["arguments"], "{\"id\":2}");
        assert_eq!(failure.last().unwrap()["type"], "response.failed");
        assert_eq!(failure.len(), 2);
    }

    #[test]
    fn no_completion_on_transport_or_framing_errors() {
        let data = br#"data: {"choices":[{"delta":{"content":"hello"},"finish_reason":"stop"}]}

"#;
        for (suffix, broken) in [
            (b"".as_slice(), true),
            (b"data: {", false),
            (b"data: bad\n\n", false),
            (b"data: \xff\n\n", false),
        ] {
            let mut s = basic();
            assert_eq!(s.feed(data, false, false).unwrap()[0], FINISHING);
            let done = s.feed(suffix, true, broken).unwrap();
            assert!(
                std::str::from_utf8(&done[1..])
                    .unwrap()
                    .contains("response.failed")
            );
        }
        let mut s = basic();
        let huge = s.feed(&vec![b'x'; FIELD_LIMIT + 1], false, false).unwrap();
        assert_eq!(huge[0], COMPLETED);
        assert!(
            std::str::from_utf8(&huge[1..])
                .unwrap()
                .contains("response.failed")
        );
        let mut s = basic();
        s.feed(data, false, false).unwrap();
        let eof = s.feed(&[], true, false).unwrap();
        assert!(
            std::str::from_utf8(&eof[1..])
                .unwrap()
                .contains("response.completed")
        );
    }
}
