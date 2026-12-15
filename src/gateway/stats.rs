//! In-memory route telemetry. Never retain requests, responses or credentials.
use super::*;
use futures_util::StreamExt;
use serde::Deserialize;
use std::hash::{DefaultHasher, Hash, Hasher};

const MAX_ROUTES: usize = 128;
const MAX_CAPTURE: usize = 256 * 1024;

#[derive(Default)]
pub(super) struct Book {
    rows: VecDeque<Row>,
    next: u64,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct Row {
    key: u64,
    serial: u64,
    pub provider: String,
    pub model: String,
    pub counts: Counts,
}

#[derive(Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct Counts {
    pub requests: u64,
    pub ok: u64,
    pub failed: u64,
    pub sse_ok: u64,
    pub sse_failed: u64,
    pub cancelled: u64,
    pub unknown: u64,
    pub reported: u64,
    pub input: u64,
    pub output: u64,
    pub tokens: u64,
    header_ms: u64,
    headers: u64,
}

impl Counts {
    pub fn running(&self) -> u64 {
        self.requests
            .saturating_sub(self.ok + self.failed + self.cancelled + self.unknown)
    }

    pub fn header_ms(&self) -> Option<u64> {
        self.header_ms.checked_div(self.headers)
    }

    fn add(&mut self, rhs: Self) {
        self.requests += rhs.requests;
        self.ok += rhs.ok;
        self.failed += rhs.failed;
        self.sse_ok += rhs.sse_ok;
        self.sse_failed += rhs.sse_failed;
        self.cancelled += rhs.cancelled;
        self.unknown += rhs.unknown;
        self.reported += rhs.reported;
        self.input = self.input.saturating_add(rhs.input);
        self.output = self.output.saturating_add(rhs.output);
        self.tokens = self.tokens.saturating_add(rhs.tokens);
        self.header_ms = self.header_ms.saturating_add(rhs.header_ms);
        self.headers += rhs.headers;
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct Snapshot {
    pub rows: Vec<Row>,
    pub total: Counts,
    pub health: Vec<Health>,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct Health {
    pub name: String,
    pub keys: usize,
    pub cooling: usize,
    pub down_secs: u64,
    pub next_key_secs: u64,
}

fn label(value: &str) -> String {
    value.chars().take(160).collect()
}

fn seconds(end: Option<Instant>, now: Instant) -> u64 {
    end.and_then(|at| at.checked_duration_since(now))
        .map_or(0, |duration| duration.as_millis().div_ceil(1000) as u64)
}

impl Gateway {
    #[cfg(feature = "ui-smoke")]
    pub(crate) fn example_stats(&self) {
        let mut book = self.stats.lock().unwrap();
        for (id, provider, model, ok, failed, input, output, ms) in [
            (1, "Development", "coding", 36, 1, 142500, 29632, 385),
            (2, "Local", "review", 14, 0, 46832, 8415, 128),
        ] {
            book.rows.push_back(Row {
                key: id,
                serial: id,
                provider: provider.into(),
                model: model.into(),
                counts: Counts {
                    requests: ok + failed,
                    ok,
                    failed,
                    input,
                    output,
                    tokens: input + output,
                    reported: ok,
                    headers: ok,
                    header_ms: ms * ok,
                    sse_ok: ok,
                    ..Default::default()
                },
            });
        }
    }
    pub(crate) fn route_stats(&self) -> Option<Snapshot> {
        if let Some(value) = self.remote.try_lock().ok()?.as_ref() {
            return serde_json::from_value(value["stats"].clone()).ok();
        }
        // A contended frame can retry shortly. Never wait on the router or
        // hold a lock across layout, network I/O or JSON decoding.
        let rows: Vec<_> = self.stats.try_lock().ok()?.rows.iter().cloned().collect();
        let mut total = Counts::default();
        for row in &rows {
            total.add(row.counts);
        }
        let state = self.inner.try_lock().ok()?;
        let now = Instant::now();
        let mut health = Vec::new();
        let mut cooling_keys = HashMap::<&str, (usize, Instant)>::new();
        for ((id, _), &until) in &state.cooldown {
            if until > now {
                let (count, next) = cooling_keys.entry(id).or_insert((0, until));
                *count += 1;
                *next = (*next).min(until);
            }
        }
        for provider in state.settings.active().take(MAX_ROUTES) {
            let cooling = cooling_keys.get(provider.id.as_str());
            health.push(Health {
                name: label(&provider.name),
                keys: provider.keys.len(),
                cooling: cooling.map_or(0, |(count, _)| *count),
                down_secs: seconds(state.down.get(&provider.id).copied(), now),
                next_key_secs: seconds(cooling.map(|(_, deadline)| *deadline), now),
            });
        }
        Some(Snapshot {
            rows,
            total,
            health,
        })
    }

    pub(crate) fn clear_route_stats(&self) {
        // Keep the serial counter so an older stream cannot change a new row.
        self.stats.lock().unwrap().rows.clear();
    }
}

enum Outcome {
    Success,
    Failure,
    Completed,
    Interrupted,
    Cancelled,
    Unknown,
}

// The guard owns no route key or request data. It is also dropped on a client
// cancellation (even when the response body has not yet been polled).
pub(super) struct Attempt {
    book: Arc<Mutex<Book>>,
    serial: u64,
    finished: bool,
}

impl Attempt {
    pub(super) fn start(gateway: &Gateway, route: &Route) -> Self {
        let mut hasher = DefaultHasher::new();
        (&route.id, &route.model).hash(&mut hasher);
        let key = hasher.finish();
        let mut book = gateway.stats.lock().unwrap();
        let mut row = if let Some(index) = book.rows.iter().position(|row| row.key == key) {
            book.rows.remove(index).unwrap()
        } else {
            book.next = book.next.wrapping_add(1);
            Row {
                key,
                serial: book.next,
                provider: String::new(),
                model: label(&route.model),
                counts: Counts::default(),
            }
        };
        row.provider = label(&route.name);
        row.counts.requests += 1;
        let serial = row.serial;
        book.rows.push_front(row);
        book.rows.truncate(MAX_ROUTES);
        Self {
            book: gateway.stats.clone(),
            serial,
            finished: false,
        }
    }

    fn update(&self, f: impl FnOnce(&mut Counts)) {
        let mut book = self.book.lock().unwrap();
        if let Some(row) = book.rows.iter_mut().find(|row| row.serial == self.serial) {
            f(&mut row.counts);
        }
    }

    pub(super) fn headers(&mut self, elapsed: Duration, status: StatusCode) {
        self.update(|counts| {
            counts.headers += 1;
            counts.header_ms = counts.header_ms.saturating_add(elapsed.as_millis() as u64);
        });
        if !status.is_success() {
            self.fail();
        }
    }

    pub(super) fn fail(&mut self) {
        self.finish(Outcome::Failure, None);
    }

    fn finish(&mut self, outcome: Outcome, usage: Option<Usage>) {
        if self.finished {
            return;
        }
        self.finished = true;
        self.update(|counts| {
            match outcome {
                Outcome::Success => counts.ok += 1,
                Outcome::Failure => counts.failed += 1,
                Outcome::Completed => {
                    counts.ok += 1;
                    counts.sse_ok += 1;
                }
                Outcome::Interrupted => {
                    counts.failed += 1;
                    counts.sse_failed += 1;
                }
                Outcome::Cancelled => counts.cancelled += 1,
                Outcome::Unknown => counts.unknown += 1,
            }
            if let Some(usage) = usage
                && let Some(total) = usage.total()
            {
                counts.reported += 1;
                counts.input = counts
                    .input
                    .saturating_add(usage.input_tokens.unwrap_or_default());
                counts.output = counts
                    .output
                    .saturating_add(usage.output_tokens.unwrap_or_default());
                counts.tokens = counts.tokens.saturating_add(total);
            }
        });
    }

    pub(super) fn observe(mut self, response: Response, streaming: bool) -> Response {
        let (parts, body) = response.into_parts();
        let sse = streaming
            || parts
                .headers
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| {
                    v.split(';')
                        .next()
                        .unwrap_or_default()
                        .trim()
                        .eq_ignore_ascii_case("text/event-stream")
                });
        let encoded = parts
            .headers
            .get(header::CONTENT_ENCODING)
            .is_some_and(|v| v != "identity");
        let mut body = body.into_data_stream();
        let stream = async_stream::stream! {
            let mut scanner = Scanner::default();
            while let Some(chunk) = body.next().await {
                if !self.finished {
                    match &chunk {
                        Ok(bytes) if !encoded => {
                            if let Some(outcome) = scanner.feed(bytes, sse) {
                                self.finish(outcome,scanner.usage);
                            }
                        }
                        Ok(_) => (),
                        Err(_) => self.finish(if sse {Outcome::Interrupted} else {Outcome::Failure},scanner.usage),
                    }
                }
                // Observe each original chunk inline without a secondary
                // channel, waiting for a full event or changing any bytes.
                yield chunk;
            }
            if !self.finished {
                let outcome = if encoded { Outcome::Unknown } else { scanner.end(sse) };
                self.finish(outcome,scanner.usage);
            }
        };
        Response::from_parts(parts, Body::from_stream(stream))
    }
}

impl Drop for Attempt {
    fn drop(&mut self) {
        self.finish(Outcome::Cancelled, None);
    }
}

#[derive(Deserialize, Clone, Copy)]
struct Usage {
    #[serde(alias = "prompt_tokens")]
    input_tokens: Option<u64>,
    #[serde(alias = "completion_tokens")]
    output_tokens: Option<u64>,
    total_tokens: Option<u64>,
}

impl Usage {
    fn total(self) -> Option<u64> {
        self.total_tokens
            .or_else(|| self.input_tokens?.checked_add(self.output_tokens?))
    }
}

#[derive(Deserialize)]
struct Envelope {
    #[serde(rename = "type")]
    kind: Option<String>,
    status: Option<String>,
    usage: Option<Usage>,
    response: Option<Details>,
}

#[derive(Deserialize)]
struct Details {
    status: Option<String>,
    usage: Option<Usage>,
}

// Only inspect a bounded amount of one event. Split on bytes because both
// UTF-8 characters and CRLF delimiters can straddle transport chunks.
#[derive(Default)]
struct Scanner {
    data: Vec<u8>,
    line: Vec<u8>,
    event: Option<Outcome>,
    usage: Option<Usage>,
    previous_cr: bool,
    overflow: bool,
    skipped: bool,
}

fn terminal(kind: &str) -> Option<Outcome> {
    match kind {
        "response.completed" => Some(Outcome::Completed),
        "error" | "response.failed" | "response.incomplete" | "response.cancelled" => {
            Some(Outcome::Interrupted)
        }
        _ => None,
    }
}

impl Scanner {
    fn feed(&mut self, bytes: &[u8], sse: bool) -> Option<Outcome> {
        if !sse {
            if self.data.len().saturating_add(bytes.len()) > MAX_CAPTURE {
                self.overflow = true;
            } else if !self.overflow {
                self.data.extend_from_slice(bytes);
            }
            return None;
        }
        for &byte in bytes {
            if byte == b'\n' && self.previous_cr {
                self.previous_cr = false;
                continue;
            }
            self.previous_cr = byte == b'\r';
            if matches!(byte, b'\n' | b'\r') {
                if self.line.is_empty() {
                    if let Some(outcome) = self.dispatch() {
                        return Some(outcome);
                    }
                } else {
                    if let Some(data) = self.line.strip_prefix(b"data:") {
                        if !self.data.is_empty() {
                            self.data.push(b'\n');
                        }
                        self.data
                            .extend_from_slice(data.strip_prefix(b" ").unwrap_or(data));
                    } else if let Some(kind) = self.line.strip_prefix(b"event:") {
                        self.event = std::str::from_utf8(kind)
                            .ok()
                            .and_then(|s| terminal(s.trim()));
                    }
                    self.line.clear();
                }
            } else if self.line.len() + self.data.len() < MAX_CAPTURE {
                self.line.push(byte);
            } else {
                self.overflow = true;
                // Keep a marker until the actual line ending arrives.
                if self.line.is_empty() {
                    self.line.push(b'#');
                }
            }
        }
        None
    }

    fn dispatch(&mut self) -> Option<Outcome> {
        let explicit = self.event.take();
        let outcome = if self.overflow {
            self.skipped = true;
            // A very large terminal event may include the entire answer.
            // An explicit event name is still usable, but never guess usage.
            explicit
        } else if self.data.is_empty() {
            None
        } else {
            self.decode(true).or_else(|| {
                // Standard Responses always carries a typed data envelope.
                // An event label alone cannot validate malformed JSON.
                if explicit.is_some() {
                    Some(Outcome::Interrupted)
                } else {
                    None
                }
            })
        };
        self.data.clear();
        self.overflow = false;
        outcome
    }

    fn decode(&mut self, sse: bool) -> Option<Outcome> {
        let parsed: Envelope = serde_json::from_slice(&self.data).ok()?;
        let details = parsed.response.as_ref();
        if let Some(usage) = details.and_then(|r| r.usage).or(parsed.usage)
            && usage.total().is_some()
        {
            self.usage = Some(usage);
        }
        let status = details
            .and_then(|r| r.status.as_deref())
            .or(parsed.status.as_deref());
        if matches!(status, Some("failed" | "incomplete" | "cancelled")) {
            return Some(if sse {
                Outcome::Interrupted
            } else {
                Outcome::Failure
            });
        }
        if sse {
            parsed.kind.as_deref().and_then(terminal)
        } else {
            Some(Outcome::Success)
        }
    }

    fn end(&mut self, sse: bool) -> Outcome {
        if !sse {
            if self.overflow {
                return Outcome::Success;
            }
            return self.decode(false).unwrap_or(Outcome::Success);
        }
        // The engine requires a dispatched terminal event. An unclosed line
        // or [DONE] alone must never turn an interrupted stream into a success.
        if self.skipped || self.overflow {
            Outcome::Unknown
        } else {
            Outcome::Interrupted
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;

    fn fixture() -> (Gateway, Route) {
        let provider = Provider {
            id: "fixture".into(),
            name: "Local fixture".into(),
            base: "http://127.0.0.1:1/v1".into(),
            models: vec![crate::config::Mapping::parse("alias=upstream")],
            keys: vec!["test-only".into(), "another-test-key".into()],
            ..Default::default()
        };
        let gateway = Gateway::new(Settings {
            providers: vec![provider],
            ..Default::default()
        })
        .unwrap();
        let route = gateway
            .inner
            .lock()
            .unwrap()
            .routes("alias")
            .remove(0)
            .remove(0);
        (gateway, route)
    }

    async fn observe(gateway: &Gateway, route: &Route, raw: &str, sse: bool) {
        let mut attempt = Attempt::start(gateway, route);
        attempt.headers(Duration::from_millis(35), StatusCode::OK);
        let pieces: Vec<_> = raw
            .as_bytes()
            .chunks(3)
            .map(|part| Ok::<_, std::io::Error>(Bytes::copy_from_slice(part)))
            .collect();
        let body = Body::from_stream(futures_util::stream::iter(pieces));
        let response = Response::builder()
            .header("x-test", "kept")
            .body(body)
            .unwrap();
        let result = attempt.observe(response, sse);
        assert_eq!(result.headers()["x-test"], "kept");
        let bytes = to_bytes(result.into_body(), usize::MAX).await.unwrap();
        assert_eq!(bytes.as_ref(), raw.as_bytes());
    }

    #[tokio::test]
    async fn split_crlf_and_usage_are_observed_without_changing_stream_bytes() {
        let (gateway, route) = fixture();
        let raw = concat!(
            ": ping\r\n\r\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"测试\"}\r\n\r\n",
            "event: response.completed\r\ndata: {\"type\":\"response.completed\",\r\n",
            "data: \"response\":{\"status\":\"completed\",\"usage\":{\"input_tokens\":5,\"output_tokens\":3,\"total_tokens\":8}}}\r\n\r\n",
            "data: [DONE]\r\n\r\n",
        );
        observe(&gateway, &route, raw, true).await;
        observe(
            &gateway,
            &route,
            r#"{"usage":{"prompt_tokens":10,"completion_tokens":2}}"#,
            false,
        )
        .await;
        let snapshot = gateway.route_stats().unwrap();
        assert_eq!(snapshot.rows.len(), 1);
        assert_eq!(snapshot.rows[0].model, "upstream");
        let total = snapshot.total;
        assert_eq!(
            (total.requests, total.ok, total.sse_ok, total.running()),
            (2, 2, 1, 0)
        );
        assert_eq!(
            (total.input, total.output, total.tokens, total.reported),
            (15, 5, 20, 2)
        );
        assert_eq!(total.header_ms(), Some(35));
    }

    #[tokio::test]
    async fn upstream_failure_truncation_and_client_drop_are_distinct() {
        let (gateway, route) = fixture();
        for raw in [
            "data: {\"type\":\"response.failed\"}\n\n",
            "data: {\"type\":\"response.incomplete\",\"response\":{\"usage\":{\"total_tokens\":9}}}\n\n",
            "data: {\"type\":\"response.output_text.delta\"}\n\ndata: [DONE]\n\n",
            "data: {\"type\":\"response.completed\",\"response\":{\"status\":\"failed\"}}\n\n",
        ] {
            observe(&gateway, &route, raw, true).await;
        }
        let response = Attempt::start(&gateway, &route).observe(Response::new(Body::empty()), true);
        assert_eq!(gateway.route_stats().unwrap().total.running(), 1);
        drop(response);
        let total = gateway.route_stats().unwrap().total;
        assert_eq!(
            (
                total.requests,
                total.failed,
                total.sse_failed,
                total.cancelled,
                total.ok
            ),
            (5, 4, 4, 1, 0)
        );
        assert_eq!((total.reported, total.tokens), (1, 9));
    }

    #[test]
    fn clearing_does_not_resurrect_requests_or_forget_cooldowns() {
        let (gateway, route) = fixture();
        let mut old = Attempt::start(&gateway, &route);
        let mut failed = Attempt::start(&gateway, &route);
        failed.headers(Duration::from_millis(7), StatusCode::TOO_MANY_REQUESTS);
        gateway.inner.lock().unwrap().record(
            &route,
            StatusCode::TOO_MANY_REQUESTS,
            Duration::from_millis(7),
            60,
            "RATE_LIMIT",
        );
        let total = gateway.route_stats().unwrap().total;
        assert_eq!((total.requests, total.failed, total.running()), (2, 1, 1));
        gateway.clear_route_stats();
        let active = Attempt::start(&gateway, &route);
        old.fail();
        let snapshot = gateway.route_stats().unwrap();
        assert_eq!(
            (
                snapshot.total.requests,
                snapshot.total.failed,
                snapshot.total.running()
            ),
            (1, 0, 1)
        );
        assert_eq!(snapshot.health[0].cooling, 1);
        assert!(snapshot.health[0].next_key_secs > 0);
        assert_eq!(gateway.events().len(), 1);
        assert!(!gateway.events()[0].contains("test-only"));
        drop(active);
    }

    #[test]
    fn bounded_rows_and_parser_recover_after_oversized_chunks() {
        let (gateway, mut route) = fixture();
        for index in 0..MAX_ROUTES + 10 {
            route.model = index.to_string();
            Attempt::start(&gateway, &route).fail();
        }
        let snapshot = gateway.route_stats().unwrap();
        assert_eq!(snapshot.rows.len(), MAX_ROUTES);
        assert_eq!(snapshot.total.failed, MAX_ROUTES as u64);
        let mut scanner = Scanner::default();
        assert!(scanner.feed(&vec![b'x'; MAX_CAPTURE * 2], true).is_none());
        assert!(scanner.line.len() <= MAX_CAPTURE);
        assert!(matches!(
            scanner.feed(b"\n\ndata: {\"type\":\"response.completed\"}\n\n", true),
            Some(Outcome::Completed)
        ));
        let guard = gateway.inner.lock().unwrap();
        assert!(gateway.route_stats().is_none());
        drop(guard);
    }
}
