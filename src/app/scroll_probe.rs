//! GPU fixture for 30 s rolling history checks. Compiled only into ui-smoke.
//! This consumes the app's own surface and never captures another window.
use super::*;
use std::path::PathBuf;

pub(super) struct Probe {
    start: Instant,
    previous: Option<Instant>,
    frames: Vec<[u64; 5]>,
    updates: Vec<[u64; 4]>,
    previous_update: Option<Instant>,
    capture: bool,
    report: PathBuf,
    requests: u64,
    done: bool,
}

impl Probe {
    pub(super) fn new() -> Option<Self> {
        Some(Self {
            start: Instant::now(),
            previous: None,
            frames: Vec::with_capacity(8000),
            updates: Vec::with_capacity(8000),
            previous_update: None,
            capture: std::env::var_os("CODEX_RS_FRAME_NO_SCREENSHOT").is_none(),
            report: std::env::var_os("CODEX_RS_FRAME_REPORT")?.into(),
            requests: 0,
            done: false,
        })
    }

    pub(super) fn offset(&self) -> f32 {
        let secs = self.start.elapsed().as_secs_f32();
        1040. * secs + 165. * (secs * 2.1).sin()
    }

    pub(super) fn update_cost(&mut self, began: Instant, previous_cpu: Option<f32>) {
        let t = began.saturating_duration_since(self.start);
        if t.as_secs() >= 2 && !self.done {
            let interval = self.previous_update.replace(began).map_or(0, |prev| {
                began.saturating_duration_since(prev).as_micros() as u64
            });
            self.updates.push([
                t.as_micros() as u64,
                interval,
                began.elapsed().as_micros() as u64,
                (previous_cpu.unwrap_or_default() * 1e6) as u64,
            ]);
        }
    }

    pub(super) fn sample(&mut self, ctx: &Context) {
        if self.done {
            return;
        }
        let now = Instant::now();
        let elapsed = now.duration_since(self.start);
        if self.capture && elapsed.as_secs_f32() >= 2. {
            ctx.input(|input| {
                for event in &input.events {
                    let Event::Screenshot { image, .. } = event else {
                        continue;
                    };
                    let us = self
                        .previous
                        .replace(now)
                        .map(|p| now.duration_since(p).as_micros() as u64)
                        .unwrap_or(0);
                    // Inspect only the transcript, excluding title, rail and composer.
                    // A solid fill (including a white flash) has no luminance range.
                    let w = image.width();
                    let mut lo = 255u8;
                    let mut hi = 0u8;
                    let mut signature = 0u64;
                    for y in (image.height() * 15 / 100..image.height() * 61 / 100).step_by(5) {
                        let slice = &image.pixels[y * w + w * 37 / 100..y * w + w * 94 / 100];
                        for pixel in slice.iter().step_by(7) {
                            let v = pixel.g();
                            lo = lo.min(v);
                            hi = hi.max(v);
                            signature = signature.rotate_left(5) ^ u64::from(v);
                        }
                    }
                    self.frames.push([
                        elapsed.as_micros() as u64,
                        us,
                        u64::from(hi.saturating_sub(lo)),
                        signature,
                        self.offset() as u64,
                    ]);
                }
            });
        }
        if self
            .frames
            .first()
            .zip(self.frames.last())
            .is_some_and(|(a, b)| b[0] - a[0] >= 30_000_000)
            || (!self.capture
                && self
                    .updates
                    .first()
                    .zip(self.updates.last())
                    .is_some_and(|(a, b)| b[0] - a[0] >= 30_000_000))
            || elapsed.as_secs() >= 48
        {
            let data = serde_json::json!({
                "columns":["elapsed_us","interval_us","green_span","surface_hash","scroll_pt"],
                "requests_including_warmup":self.requests, "frames":self.frames,
                "update_columns":["elapsed_us","interval_us","app_update_us","last_eframe_cpu_us"],
                "updates":self.updates, "capture":self.capture,
                "pixels_per_point":ctx.pixels_per_point()
            });
            std::fs::write(&self.report, serde_json::to_vec(&data).unwrap()).unwrap();
            self.done = true;
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        if self.capture {
            self.requests += 1;
            ctx.send_viewport_cmd(ViewportCommand::Screenshot(Default::default()));
        }
        ctx.request_repaint();
    }
}
