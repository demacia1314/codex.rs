use super::*;

/// A sample starts at dispatch, before thread/start or resume. Do not infer
/// first-token latency from a historical message or a reattached partial turn.
#[derive(Default)]
pub struct Sample {
    enabled: bool,
    first: Option<f64>,
    last_total: Option<u64>,
    output: u64,
}
#[derive(Default)]
pub struct Average {
    pub count: u64,
    first_sum: f64,
    duration: f64,
    output: u64,
    // A provider can emit its final token event after turn/completed. Keep
    // only the latest measured turn so stale/duplicate events can't inflate it.
    latest_id: String,
    missing_duration: Option<f64>,
}
impl Average {
    pub fn first(&self) -> f64 {
        self.first_sum / self.count.max(1) as f64
    }
    pub fn speed(&self) -> Option<f64> {
        (self.duration > 0.).then(|| self.output as f64 / self.duration)
    }
    fn record(&mut self, sample: Sample, duration: f64, turn_id: &str) {
        let Some(first) = sample.first else { return };
        if !sample.enabled || duration <= 0. {
            return;
        }
        self.first_sum += first;
        self.count += 1;
        turn_id.clone_into(&mut self.latest_id);
        self.missing_duration = Some(duration);
        self.add_usage(sample.output);
    }

    fn add_usage(&mut self, output: u64) {
        if output > 0
            && let Some(duration) = self.missing_duration.take()
        {
            self.duration += duration;
            self.output = self.output.saturating_add(output);
        }
    }
}
impl Chat {
    #[cfg(feature = "ui-smoke")]
    pub fn sample_rate(&mut self) {
        self.averages.insert(
            self.active.id.clone(),
            Average {
                count: 4,
                first_sum: 2.86,
                duration: 10.,
                output: 839,
                ..Default::default()
            },
        );
    }

    pub(super) fn start_timer(&mut self) {
        self.sample = Sample {
            enabled: true,
            ..Default::default()
        };
    }
    pub(super) fn observe_timing(&mut self, method: &str, p: &Value) {
        if method == "thread/tokenUsage/updated"
            && let Some(id) = p["turnId"].as_str().filter(|id| !id.is_empty())
            && let Some(avg) = self.averages.get_mut(&self.active.id)
            && id == avg.latest_id
        {
            if let Some(output) = p["tokenUsage"]["last"]["outputTokens"].as_u64() {
                avg.add_usage(output);
            }
            return;
        }
        if !self.sample.enabled
            || (!self.turn.is_empty() && p["turnId"].as_str().is_some_and(|id| id != self.turn))
        {
            return;
        }
        match method {
            "item/agentMessage/delta" | "item/plan/delta"
                if p["delta"].as_str().is_some_and(|d| !d.trim().is_empty()) =>
            {
                self.sample
                    .first
                    .get_or_insert_with(|| self.since.elapsed().as_secs_f64());
            }
            "item/started" | "item/completed"
                if matches!(p["item"]["type"].as_str(), Some("agentMessage" | "plan"))
                    && p["item"]["text"]
                        .as_str()
                        .is_some_and(|d| !d.trim().is_empty()) =>
            {
                self.sample
                    .first
                    .get_or_insert_with(|| self.since.elapsed().as_secs_f64());
            }
            "thread/tokenUsage/updated" => {
                let u = &p["tokenUsage"];
                let last = u["last"]["outputTokens"].as_u64();
                if let Some(total) = u["total"]["outputTokens"].as_u64() {
                    let next = self
                        .sample
                        .last_total
                        .and_then(|old| total.checked_sub(old))
                        .or(last)
                        .unwrap_or_default();
                    self.sample.output = self.sample.output.saturating_add(next);
                    self.sample.last_total = Some(total);
                } else if let Some(last) = last {
                    self.sample.output = last;
                }
            }
            "turn/completed"
                if p["turn"]["status"] == "completed"
                    && (self.turn.is_empty() || p["turn"]["id"] == self.turn) =>
            {
                self.averages
                    .entry(self.active.id.clone())
                    .or_default()
                    .record(
                        std::mem::take(&mut self.sample),
                        self.since.elapsed().as_secs_f64(),
                        p["turn"]["id"].as_str().unwrap_or_default(),
                    );
            }
            _ => {}
        }
    }
    pub fn live_first(&self) -> Option<f64> {
        self.sample
            .first
            .filter(|_| self.busy && self.sample.enabled)
    }

    pub fn average(&self) -> Option<&Average> {
        self.averages.get(&self.active.id).filter(|a| a.count != 0)
    }
}
#[cfg(test)]
#[test]
fn average_excludes_missing_counts_and_weights_by_time() {
    let mut a = Average::default();
    for (first, duration, output) in [(0.2, 2., 100), (0.4, 8., 200), (0.6, 2., 0)] {
        a.record(
            Sample {
                enabled: true,
                first: Some(first),
                output,
                ..Default::default()
            },
            duration,
            "turn",
        );
    }
    assert!((a.first() - 0.4).abs() < 0.0001);
    assert_eq!(a.speed(), Some(30.));
}

#[cfg(test)]
#[tokio::test]
async fn visible_plan_starts_latency_and_late_usage_belongs_to_its_own_turn() {
    let (engine, _wire) = Engine::test_channel();
    let mut chat = Chat::with_engine(engine, &Settings::default());
    chat.active.id = "thread".into();
    chat.ready = true;
    let plan = |id, text| {
        json!({"method":"item/plan/delta","params":{
            "threadId":"thread","turnId":id,"itemId":"plan","delta":text
        }})
    };
    let started =
        |id| json!({"method":"turn/started","params":{"threadId":"thread","turn":{"id":id}}});
    let end = |id, status| json!({"method":"turn/completed","params":{"threadId":"thread","turn":{"id":id,"status":status}}});
    let tokens = |id, n| {
        json!({"method":"thread/tokenUsage/updated","params":{
            "threadId":"thread","turnId":id,"tokenUsage":{"last":{"outputTokens":n}}
        }})
    };
    chat.notify(started("a"));
    chat.since -= std::time::Duration::from_millis(400);
    chat.notify(plan("other", "ignored"));
    chat.notify(plan("a", "  "));
    assert_eq!(chat.live_first(), None);
    chat.notify(plan("a", "Plan"));
    let first = chat.live_first().unwrap();
    assert!(first >= 0.4);
    assert!(chat.average().is_none());
    chat.notify(end("a", "completed"));
    assert_eq!(chat.live_first(), None);
    assert_eq!(chat.average().unwrap().first(), first);
    assert_eq!(chat.average().unwrap().speed(), None);
    chat.notify(started("b"));
    chat.notify(tokens("unknown", 2000));
    assert_eq!(chat.average().unwrap().speed(), None);
    chat.notify(tokens("a", 43));
    chat.notify(tokens("a", 43));
    assert_eq!(chat.average().unwrap().output, 43);
    assert!(chat.average().unwrap().speed().unwrap() > 0.);
    assert_eq!(chat.sample.output, 0);
    chat.notify(plan("b", "Not finished"));
    chat.notify(end("b", "interrupted"));
    chat.notify(tokens("b", 77));
    assert_eq!(chat.average().unwrap().output, 43);
    assert_eq!(chat.average().unwrap().count, 1);
}

#[cfg(test)]
#[tokio::test]
async fn first_visible_non_streaming_text_is_timed_once_and_usage_survives_empty_updates() {
    let (engine, _wire) = Engine::test_channel();
    let mut chat = Chat::with_engine(engine, &Settings::default());
    chat.active.id = "thread".into();
    chat.start_timer();
    chat.busy = true;
    chat.since -= std::time::Duration::from_secs(2);
    chat.turn = "t".into();
    let item = json!({"turnId":"t","item":{"type":"agentMessage","text":"Visible"}});
    chat.observe_timing("item/started", &item);
    let first = chat.live_first().unwrap();
    chat.observe_timing("item/completed", &item);
    chat.observe_timing(
        "thread/tokenUsage/updated",
        &json!({"turnId":"t","tokenUsage":{"last":{"outputTokens":67}}}),
    );
    chat.observe_timing(
        "thread/tokenUsage/updated",
        &json!({"turnId":"t","tokenUsage":{}}),
    );
    chat.observe_timing(
        "turn/completed",
        &json!({"turn":{"id":"t","status":"completed"}}),
    );
    let avg = chat.average().unwrap();
    assert_eq!(avg.first(), first);
    assert_eq!(avg.output, 67);
    assert_eq!(avg.count, 1);
    chat.active.id = "other".into();
    assert!(chat.average().is_none());
}
