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
#[derive(Default, Clone, Copy)]
pub struct Average {
    pub count: u64,
    first_sum: f64,
    duration: f64,
    output: u64,
}
impl Average {
    pub fn first(self) -> f64 {
        self.first_sum / self.count.max(1) as f64
    }
    pub fn speed(self) -> Option<f64> {
        (self.duration > 0.).then(|| self.output as f64 / self.duration)
    }
    fn record(&mut self, sample: Sample, duration: f64) {
        let Some(first) = sample.first else { return };
        if !sample.enabled || duration <= 0. {
            return;
        }
        self.first_sum += first;
        self.count += 1;
        if sample.output > 0 {
            self.duration += duration;
            self.output = self.output.saturating_add(sample.output);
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
        if !self.sample.enabled
            || (!self.turn.is_empty() && p["turnId"].as_str().is_some_and(|id| id != self.turn))
        {
            return;
        }
        match method {
            "item/agentMessage/delta"
                if p["delta"].as_str().is_some_and(|d| !d.trim().is_empty()) =>
            {
                self.sample
                    .first
                    .get_or_insert_with(|| self.since.elapsed().as_secs_f64());
            }
            "item/completed"
                if p["item"]["type"] == "agentMessage"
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
                let last = u["last"]["outputTokens"].as_u64().unwrap_or_default();
                if let Some(total) = u["total"]["outputTokens"].as_u64() {
                    let next = self
                        .sample
                        .last_total
                        .and_then(|old| total.checked_sub(old))
                        .unwrap_or(last);
                    self.sample.output = self.sample.output.saturating_add(next);
                    self.sample.last_total = Some(total);
                } else {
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
                    );
            }
            _ => {}
        }
    }
    pub fn average(&self) -> Option<Average> {
        self.averages
            .get(&self.active.id)
            .copied()
            .filter(|a| a.count != 0)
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
        );
    }
    assert!((a.first() - 0.4).abs() < 0.0001);
    assert_eq!(a.speed(), Some(30.));
}
