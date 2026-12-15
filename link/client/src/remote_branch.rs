//! A fork is a one-time independent action. Never retry it on network errors.
//! Only the original, authorized private subscription can redirect this UI.
use super::*;

pub(super) struct Pending {
    id: String,
    device: String,
    pin: String,
    sent: Instant,
    restore: Option<String>,
}

impl Link {
    pub(super) fn can_fork(&self) -> bool {
        self.has_control()
            && self.branch.is_none()
            && self.send_pending.is_none()
            && !self.waiting_for_view()
            && !self.binding_pin()
            && !self.pin.is_empty()
            && !self.pin.starts_with("draft-")
            && self.view["thread"] == self.pin
            && self.view["forkSupported"] == true
            && self.view["busy"] != true
            && !txt(&self.view["scope"]).is_empty()
    }

    pub(super) fn request_fork(&mut self, ctx: &Context, after: Option<&str>) {
        self.branch_request(ctx, after, None);
    }

    #[cfg(any(target_os = "android", test))]
    pub(super) fn rewind_text(&self) -> Option<(&str, &str)> {
        if !self.can_fork() {
            return None;
        }
        let before = self.view["rewindTurnId"].as_str()?;
        let row = array(&self.view["rows"])
            .iter()
            .rev()
            .find(|r| r["user"] == true)?;
        let text = row["text"].as_str()?;
        (!before.is_empty()
            && before.len() <= 128
            && row["turnId"] == before
            && row["truncated"] != true
            && !text.trim().is_empty()
            && text.len() <= 16000)
            .then_some((before, text))
    }
    #[cfg(any(target_os = "android", test))]
    pub(super) fn request_rewind(&mut self, ctx: &Context) {
        if let Some((before, text)) = self.rewind_text() {
            self.branch_request(ctx, None, Some((before.to_owned(), text.to_owned())));
        }
    }

    fn branch_request(
        &mut self,
        ctx: &Context,
        after: Option<&str>,
        rewind: Option<(String, String)>,
    ) {
        if !self.can_fork() {
            return;
        }
        #[cfg(any(target_os = "android", test))]
        if self.mobile
            && (self.upload_percent().is_some() || self.capture.active() && !self.capture.ready())
        {
            return;
        }
        let Some(id) = transfer::random_id() else {
            self.error = "Fork declined".into();
            return;
        };
        let mut action = json!({"kind":"fork","thread":self.pin,"turn":self.view["turn"],
             "scope":self.view["scope"],"forkId":id});
        if let Some((before, _)) = &rewind {
            action["beforeTurnId"] = json!(before);
        }
        if let Some(turn) = after {
            if turn.is_empty()
                || !array(&self.view["rows"])
                    .iter()
                    .any(|r| r["turnId"] == turn)
            {
                return;
            }
            action["afterTurnId"] = json!(turn);
        }
        if self.send(
            ctx,
            json!({"op":"send","device":self.target,"pin":self.pin,"action":action}),
        ) {
            self.branch = Some(Pending {
                id,
                device: self.target.clone(),
                pin: self.pin.clone(),
                sent: Instant::now(),
                restore: rewind.map(|(_, text)| text),
            });
            self.error.clear();
            ctx.request_repaint();
        }
    }

    pub(super) fn fork_ack(&mut self, ctx: &Context, view: &V) -> bool {
        let ack = &view["forkAck"];
        let Some(p) = self.branch.as_ref() else {
            return false;
        };
        if self.pin != p.pin
            || self.target != p.device
            || view["thread"] != p.pin
            || ack["id"] != p.id
        {
            return false;
        }
        let restore = self.branch.take().and_then(|p| p.restore);
        let target = txt(&ack["thread"]);
        if ack["accepted"] == true
            && !target.is_empty()
            && target != self.pin
            && !target.starts_with("draft-")
        {
            self.select_remote(ctx, target, false);
            if self.pin == target {
                if let Some(text) = restore {
                    let key = DraftKey {
                        device: self.target.clone(),
                        thread: target.into(),
                    };
                    // The source remains an independent draft, including its file.
                    if !self.drafts.iter().any(|(k, _)| k == &key) {
                        self.cache_draft(key, text);
                    }
                }
                return true;
            }
        }
        self.error = "Fork declined".into();
        false
    }

    pub(super) fn reject_fork(&mut self, id: &str) {
        if self.branch.as_ref().is_some_and(|b| b.id == id) {
            self.error = "Fork unconfirmed".into();
            self.branch = None;
        }
    }

    pub(super) fn poll_fork(&mut self, ctx: &Context) {
        if let Some(p) = &self.branch {
            if p.pin != self.pin || p.device != self.target {
                self.branch = None;
            } else if let Some(left) = Duration::from_secs(30).checked_sub(p.sent.elapsed()) {
                ctx.request_repaint_after(left);
            } else {
                self.error = "Fork unconfirmed".into();
                self.branch = None;
            }
        }
    }
}
