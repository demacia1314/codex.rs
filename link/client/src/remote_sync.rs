//! Wait for a snapshot of the selected device and chat. A relay heartbeat,
//! or another loading snapshot, is not evidence that the host finished reading.
use super::*;

pub(super) struct Wait {
    next: Instant,
    retries: u8,
}

impl Default for Wait {
    fn default() -> Self {
        Self {
            next: Instant::now() + Duration::from_secs(5),
            retries: 0,
        }
    }
}

impl Link {
    #[cfg(test)]
    pub(super) fn advance_sync_wait(&mut self, elapsed: Duration) {
        self.sync_wait.as_mut().unwrap().next -= elapsed;
    }
    pub(super) fn waiting_for_view(&self) -> bool {
        !self.view.is_object() || self.view["loading"] == true || self.view["unavailable"] == true
    }

    // A draft just acquired a real thread id. Its first snapshot is safe to
    // display, but the relay may still be subscribed to the draft pin.
    pub(super) fn binding_pin(&self) -> bool {
        self.sync_wait.is_some() && !self.waiting_for_view()
    }

    pub(super) fn wait_title(&self, en: bool) -> &'static str {
        if !self.online {
            tr(en, "正在重新连接", "Reconnecting")
        } else if self.view["unavailable"] == true {
            tr(en, "此会话不可用", "Conversation unavailable")
        } else if self.can_retry_view() {
            tr(en, "设备还没有返回会话", "No reply from the device yet")
        } else if self.view["loading"] == true {
            tr(en, "正在同步独立会话…", "Syncing independent chat…")
        } else {
            tr(en, "正在同步会话…", "Loading conversation…")
        }
    }

    pub(super) fn can_retry_view(&self) -> bool {
        self.online
            && (self.view["unavailable"] == true
                || self
                    .sync_wait
                    .as_ref()
                    .is_some_and(|w| w.retries >= 2 && w.next <= Instant::now()))
    }

    pub(super) fn loading_pin(&mut self) {
        let threads = self.view["threads"].take();
        self.change_view(json!({"independent":true,"loading":true,"threads":threads}));
    }

    fn reread_view(&mut self, ctx: &Context) -> bool {
        !self.target.is_empty()
            && self.online
            && (self.sync_wait.is_some() || self.waiting_for_view())
            && self.send(
                ctx,
                json!({"op":"watch","device":self.target,"pin":self.pin,"refresh":true}),
            )
    }

    pub(super) fn retry_view(&mut self, ctx: &Context) {
        if self.reread_view(ctx) {
            self.sync_wait = Some(Wait::default());
            if self.view["unavailable"] == true {
                self.loading_pin();
            }
            ctx.request_repaint();
        }
    }

    pub(super) fn poll_view(&mut self, ctx: &Context) {
        let Some(wait) = &mut self.sync_wait else {
            return;
        };
        if !self.online {
            return;
        }
        let now = Instant::now();
        if wait.next > now {
            ctx.request_repaint_after(wait.next - now);
        } else if wait.retries < 2 {
            // Space retries from the actual wake-up, even after Android was
            // suspended. Keep the subscription, draft and pending receipts.
            wait.retries += 1;
            let delay = Duration::from_secs(10);
            wait.next = now + delay;
            self.reread_view(ctx);
            ctx.request_repaint_after(delay);
        }
    }
}
