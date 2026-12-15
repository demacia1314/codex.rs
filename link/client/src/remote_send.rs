//! A busy desktop can accept a steer or a queued follow-up. Keep the choice
//! bound to its original turn, including while an attachment uploads.
use super::*;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum SendMode {
    Send,
    Steer,
    Queue,
}

impl SendMode {
    pub(super) fn label(self, en: bool) -> &'static str {
        match self {
            Self::Send => tr(en, "发送", "Send"),
            Self::Steer => tr(en, "立即发送", "Send now"),
            Self::Queue => tr(en, "排队", "Queue"),
        }
    }
}

pub(super) struct Receipt {
    pub(super) id: String,
    pub(super) mode: SendMode,
    pin: String,
    pub(super) choice: Option<(String, String)>,
    sent: Instant,
}

impl Receipt {
    pub(super) fn label(&self, en: bool) -> &'static str {
        if self.mode == SendMode::Queue {
            tr(en, "等待电脑确认排队", "Waiting to queue")
        } else {
            tr(en, "等待电脑确认接收", "Waiting for PC receipt")
        }
    }
}

impl Link {
    pub(super) fn pending_here(&self) -> bool {
        self.send_pending
            .as_ref()
            .is_some_and(|(d, _)| Some(d) == self.destination.as_ref())
    }

    #[cfg(test)]
    pub(super) fn expire_text_receipt(&mut self) {
        self.text_receipt.as_mut().unwrap().sent -= Duration::from_secs(33);
    }
    pub(super) fn supports_send(&self, mode: SendMode) -> bool {
        if !self.online || self.waiting_for_view() {
            return false;
        }
        if self.view["busy"] != true || self.view["mobile"] == true {
            return mode == SendMode::Send;
        }
        self.has_control()
            && !self.pin.is_empty()
            && self.view["thread"] == self.pin
            && !txt(&self.view["scope"]).is_empty()
            && self.view["turn"].is_string()
            && match mode {
                SendMode::Send => false,
                SendMode::Steer => {
                    self.view["steerSupported"] == true && !txt(&self.view["turn"]).is_empty()
                }
                SendMode::Queue => self.view["queueSupported"] == true,
            }
    }

    pub(super) fn primary_send(&self) -> SendMode {
        if self.supports_send(SendMode::Steer) {
            SendMode::Steer
        } else if self.supports_send(SendMode::Queue) {
            SendMode::Queue
        } else {
            SendMode::Send
        }
    }

    pub(super) fn message_body(&self, text: &str, mode: SendMode) -> V {
        let mut body = self.envelope("message", text);
        match mode {
            SendMode::Steer => {
                body["action"]["steer"] = true.into();
                // This turn has already selected a model and effort. Don't
                // resend a stale preference as part of a follow-up.
                body["action"]
                    .as_object_mut()
                    .unwrap()
                    .remove("preferences");
            }
            SendMode::Queue => body["action"]["queue"] = true.into(),
            SendMode::Send => {}
        }
        body
    }

    pub(super) fn submit_text(&mut self, ctx: &Context, text: &str, mode: SendMode) {
        self.submit_bound(ctx, text, mode, None);
    }

    pub(super) fn submit_bound(
        &mut self,
        ctx: &Context,
        text: &str,
        mode: SendMode,
        reply: Option<(&str, &[usize])>,
    ) {
        if self.binding_pin()
            || self.branch.is_some()
            || self.send_pending.is_some()
            || !self.supports_send(mode)
            || text.trim().is_empty()
        {
            return;
        }
        let Some(dest) = self.destination.clone() else {
            return;
        };
        let mut body = self.message_body(text, mode);
        if let Some((id, picks)) = reply {
            if mode != SendMode::Steer
                || self.view["messageAckSupported"] != true
                || questions::pending(&self.view).is_none_or(|(_, row)| {
                    row["questionId"] != id
                        || questions::assemble(&row["questions"], picks).as_deref() != Some(text)
                })
            {
                return;
            }
            body["action"]
                .as_object_mut()
                .unwrap()
                .remove("preferences");
            body["action"]["answerTo"] = json!(id);
            body["action"]["picks"] = json!(picks);
        }
        let receipt = if self.view["messageAckSupported"] == true {
            if !self.has_control()
                || self.pin.is_empty()
                || txt(&self.view["scope"]).is_empty()
                || (self.view["thread"] != self.pin && !self.pin.starts_with("draft-"))
            {
                return;
            }
            let Some(id) = transfer::random_id() else {
                self.error = "Message declined".into();
                return;
            };
            body["action"]["messageId"] = json!(id);
            Some(Receipt {
                id,
                pin: self.pin.clone(),
                sent: Instant::now(),
                choice: reply.map(|(id, _)| (txt(&self.view["turn"]).to_owned(), id.to_owned())),
                mode,
            })
        } else {
            None
        };
        if self.send(ctx, body) {
            self.error.clear();
            self.queued = false;
            self.send_pending = Some((dest, text.into()));
            self.text_receipt = receipt;
            ctx.request_repaint();
        }
    }

    pub(super) fn text_ack(&mut self, view: &V) {
        let ack = &view["messageAck"];
        if let Some(pending) = &self.text_receipt
            && pending.pin == self.pin
            && let (Some(id), Some(accepted)) = (ack["id"].as_str(), ack["accepted"].as_bool())
        {
            self.finish_text(id, Some(accepted));
        }
    }

    pub(super) fn finish_text(&mut self, id: &str, accepted: Option<bool>) {
        if self.text_receipt.as_ref().is_none_or(|p| p.id != id) {
            return;
        }
        #[cfg(any(target_os = "android", test))]
        self.confirm_mobile_echo(accepted);
        let choice = self.text_receipt.take().and_then(|p| p.choice);
        if self
            .confirm
            .as_ref()
            .is_some_and(|(_, b)| b["op"] == "leave_upload" && b["id"] == id)
        {
            self.confirm = None;
        }
        let Some((key, text)) = self.send_pending.take() else {
            return;
        };
        if accepted == Some(true) {
            if let Some(answer) = choice {
                if self.destination.as_ref() == Some(&key) {
                    self.answered = Some(answer);
                    questions::retire(&mut self.view, self.answered.as_ref());
                }
                self.error.clear();
                return;
            }
            // An edit while waiting belongs to the next message.
            if self.destination.as_ref() == Some(&key) {
                if self.inputs[5] == text {
                    self.inputs[5].clear();
                }
            } else {
                self.drafts.retain(|(k, s)| *k != key || *s != text);
            }
            self.error.clear();
        } else {
            self.error = if accepted.is_some() {
                "Message declined"
            } else {
                "Message unconfirmed"
            }
            .into();
        }
    }

    pub(super) fn poll_text(&mut self, ctx: &Context) {
        let Some(pending) = &self.text_receipt else {
            return;
        };
        let remaining = Duration::from_secs(32).saturating_sub(pending.sent.elapsed());
        if !remaining.is_zero()
            && self.pin == pending.pin
            && self
                .send_pending
                .as_ref()
                .is_some_and(|(key, _)| key.device == self.target)
        {
            ctx.request_repaint_after(remaining);
            return;
        }
        let id = pending.id.clone();
        self.finish_text(&id, None);
        if self.online && self.pin.starts_with("draft-") {
            // Re-read any thread assignment deferred while waiting for the ack.
            self.send(
                ctx,
                json!({"op":"watch","device":self.target,"pin":self.pin,"refresh":true}),
            );
        }
    }
}
