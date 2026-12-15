//! Local, in-memory follow-ups. An item can leave this queue only through
//! its own receipt, an explicit edit or the end of its local session.
use super::*;

#[cfg(test)]
mod tests;

const MAX_MESSAGES: usize = 16;
const MAX_FILES: usize = 3;
const MAX_BYTES: u64 = 96 << 20;

struct FollowUp {
    id: u64,
    thread: String,
    project: String,
    owner: String,
    route: String,
    text: String,
    file: Option<capture::QueuedFile>,
    speech: Option<String>,
    prefs: V,
}
impl FollowUp {
    fn here(&self, link: &Link) -> bool {
        link.pin == self.thread
            && link.view["thread"] == self.thread
            && txt(&link.view["project"]) == self.project
            && txt(&link.view["owner"]) == self.owner
    }
    fn labels(&self, en: bool) -> (String, String) {
        let file = self.file.as_ref().map(|f| f.label(en));
        let (first, detail) = match self.text.trim().lines().next() {
            Some(text) => (text.to_owned(), file),
            None => (file.unwrap_or_default(), None),
        };
        let detail = detail
            .as_deref()
            .unwrap_or_else(|| txt(&self.prefs["model"]));
        let level = options::effort(en, txt(&self.prefs["effort"]));
        (first, format!("{level} · {detail}"))
    }
}

#[derive(Default)]
pub(super) struct FollowUps {
    next: u64,
    items: VecDeque<FollowUp>,
    // One local Core, one active turn. Items from other chats stay parked.
    after: Option<(String, String)>,
    pub(super) sending: Option<u64>,
    pub(super) visible: bool,
}

impl FollowUps {
    pub(super) fn pause(&mut self) {
        self.after = None;
    }
    pub(super) fn park(&mut self) -> Self {
        self.pause();
        self.visible = false;
        for file in self.items.iter_mut().filter_map(|q| q.file.as_mut()) {
            file.release_preview();
        }
        self.sending = None;
        std::mem::take(self)
    }
    pub(super) fn transcribing(&self) -> bool {
        self.sending
            .is_some_and(|id| self.items.iter().any(|q| q.id == id && q.speech.is_some()))
    }
    pub(super) fn active(&self) -> bool {
        !self.items.is_empty()
    }
    pub(super) fn count(&self, link: &Link) -> usize {
        self.items.iter().filter(|item| item.here(link)).count()
    }
    fn follows(&self, thread: &str, turn: &str) -> bool {
        self.after
            .as_ref()
            .is_some_and(|(t, id)| t == thread && id == turn)
    }
    fn position(&self, link: &Link) -> Option<usize> {
        self.items.iter().position(|item| item.here(link))
    }
    fn room(&self, link: &Link) -> bool {
        if self.items.len() >= MAX_MESSAGES {
            return false;
        }
        if !link.capture.ready() {
            return true;
        }
        let files = self.items.iter().filter_map(|i| i.file.as_ref());
        files.clone().count() < MAX_FILES
            && files.map(capture::QueuedFile::bytes).sum::<u64>() + link.capture.ready_size()
                <= MAX_BYTES
    }
    pub(super) fn receipt(&mut self, link: &mut Link, src: DraftKey, id: u64, turn: &str) -> bool {
        if self.sending != Some(id) {
            return false;
        }
        let Some(index) = self.position(link) else {
            return false;
        };
        if self.items[index].id != id {
            return false;
        }
        self.sending = None;
        let item = self.items.remove(index).unwrap();
        link.capture.queued_accepted(src, turn, item.file);
        if self.after.is_some() && self.position(link).is_some() {
            self.after = Some((link.pin.clone(), turn.into()));
        } else {
            self.pause();
        }
        true
    }
    fn reclaim(&mut self, link: &mut Link, index: usize, en: bool) {
        let Some(item) = self.items.get(index) else {
            return;
        };
        if self.sending.is_some()
            || !item.here(link)
            || link.capture.voice
            || (item.file.is_some() && link.capture.active())
        {
            return;
        }
        let Some(item) = self.items.remove(index) else {
            return;
        };
        if link.inputs[5].is_empty() && !link.capture.active() {
            link.view["prefs"] = item.prefs;
        }
        if !item.text.is_empty() {
            if !link.inputs[5].is_empty() {
                link.inputs[5].insert(0, '\n');
            }
            link.inputs[5].insert_str(0, &item.text);
        }
        if let Some(file) = item.file
            && !link.capture.restore_queued(file)
        {
            link.error(tr(
                en,
                "附件已失效，请重新选择",
                "Attachment expired. Choose it again.",
            ));
        }
        if self.position(link).is_none() {
            self.pause();
        }
        self.visible = false;
    }
}

impl OnDevice {
    pub(super) fn can_enqueue(&self, link: &Link) -> bool {
        let turn = txt(&link.view["turn"]);
        !self.fatal
            && !self.switching
            && !self.pending()
            && self.route == CoreRoute::Ready
            && !link.pin.is_empty()
            && link.view["thread"] == link.pin
            && link.view["busy"] == true
            && !turn.is_empty()
            && !txt(&link.view["project"]).is_empty()
            && self.profile["thread"] == link.pin
            && self.profile["key"] == true
            && self.profile["authPending"] != true
            && !txt(&self.profile["route"]).is_empty()
            && !link.capture.voice
            && (!link.capture.active() || link.capture.ready())
            && (!link.inputs[5].trim().is_empty() || link.capture.ready())
            && (!link.capture.recorded() || !txt(&self.profile["speechId"]).is_empty())
            && (self.next_turns.position(link).is_none()
                || self.next_turns.follows(&link.pin, turn))
    }

    pub(super) fn enqueue(&mut self, link: &mut Link, consent: Option<&V>) {
        if !self.can_enqueue(link)
            || !self.next_turns.room(link)
            || link.capture.recorded() != consent.is_some()
            || consent.is_some() && consent != self.voice_consent(link).as_ref()
        {
            return;
        }
        let q = &mut self.next_turns;
        q.next += 1;
        link.commit_edit(None);
        link.error.clear();
        q.items.push_back(FollowUp {
            id: q.next,
            thread: link.pin.clone(),
            project: txt(&link.view["project"]).into(),
            owner: txt(&link.view["owner"]).into(),
            route: txt(&self.profile["route"]).into(),
            prefs: link.view["prefs"].clone(),
            text: std::mem::take(&mut link.inputs[5]),
            file: link.capture.take_queued(),
            speech: consent.map(|c| txt(&c["speechId"]).into()),
        });
        q.after = Some((link.pin.clone(), txt(&link.view["turn"]).into()));
        self.recurring = None;
    }

    // Only an explicit completion from the active Core can release one
    // previously authorized follow-up. Polls, history and "idle" are not receipts.
    pub(super) fn advance(&mut self, link: &mut Link, event: &V, en: bool) {
        let after = txt(&event["turn"]);
        if !self.next_turns.follows(&link.pin, after) || self.next_turns.sending.is_some() {
            return;
        }
        let Some(at) = self.next_turns.position(link) else {
            self.next_turns.pause();
            return;
        };
        let item = &self.next_turns.items[at];
        if event["advance"] != true
            || !self.available(link)
            || self.profile["thread"] != link.pin
            || self.profile["key"] != true
            || self.profile["route"] != item.route
            || item
                .speech
                .as_ref()
                .is_some_and(|s| self.profile["speechId"] != *s)
            || self.ask.is_some()
            || self.next_turns.visible
            || link.capture.voice
        {
            self.next_turns.pause();
            return;
        }
        let prefs = &item.prefs;
        let mut body = json!({"op":"send","text":item.text,"queueTicket":item.id,
            "afterTurn":after,"project":item.project,"owner":item.owner,"route":item.route,
            "model":prefs["model"],"effort":prefs["effort"],"plan":prefs["plan"],"tier":prefs["tier"]});
        let mut row = json!({"user":true,"text":item.text});
        if let Some(file) = &item.file {
            let Some(token) = file.token() else {
                self.next_turns.pause();
                link.error(tr(
                    en,
                    "附件已失效，队列已暂停",
                    "Attachment expired. Queue paused.",
                ));
                return;
            };
            body["token"] = json!(token);
            row["files"] = json!([file.name()]);
        }
        if let Some(service) = &item.speech {
            body["voiceService"] = json!(service);
        }
        self.next_turns.sending = Some(item.id);
        self.queue(link, body);
        let start = Instant::now();
        self.first = None;
        self.start = Some(start);
        self.reveal_sent = true;
        self.echo = Some(Echo {
            expected_turn: None,
            preparing: None,
            row,
            start,
            turn: None,
        });
    }

    fn request_queue(&mut self, link: &mut Link, en: bool) {
        if !self.next_turns.room(link) {
            link.error(tr(
                en,
                "队列已满，请先取回一项",
                "Queue full. Move an item back to the composer.",
            ));
        } else if link.capture.recorded() {
            self.ask_voice(link, en);
        } else {
            self.enqueue(link, None);
        }
    }
    pub(super) fn queue_button(
        &mut self,
        link: &mut Link,
        ui: &Ui,
        r: Rect,
        en: bool,
        solid: bool,
    ) {
        if action(
            ui,
            r,
            (
                "enqueue",
                &link.pin,
                txt(&link.view["turn"]),
                link.capture.generation(),
            ),
            tr(en, "排队", "Queue"),
            if solid { Tone::Solid } else { Tone::Subtle },
            self.can_enqueue(link),
        ) {
            self.request_queue(link, en);
            ui.ctx().request_repaint();
        }
    }
    pub(super) fn queue_bar(
        &mut self,
        link: &mut Link,
        ui: &Ui,
        r: Rect,
        en: bool,
        steer: bool,
        add: bool,
    ) {
        let mut left = r;
        if add {
            let [more, stop] = split(left, 59.);
            left = more;
            let turn = txt(&link.view["turn"]);
            if action(
                ui,
                stop,
                ("queue-stop", &link.pin, turn),
                tr(en, "停止", "Stop"),
                Tone::Danger,
                true,
            ) {
                self.dispatch(link, json!({"op":"stop","turn":turn}));
                return;
            }
            if steer {
                let [more, slot] = split(left, 64.);
                left = more;
                self.queue_button(link, ui, slot, en, false);
            }
        }
        let n = self.next_turns.count(link);
        if n > 0 {
            let label = if self.next_turns.after.is_some() {
                tr(en, "排队中", "Queued")
            } else {
                tr(en, "待处理", "Paused")
            };
            let chip = left.with_max_x((left.left() + 138.).min(left.right()));
            if action(
                ui,
                chip,
                ("manage-queue", &link.pin),
                &if chip.width() < 91. {
                    format!("≡ {n}")
                } else {
                    format!("{label} · {n}")
                },
                Tone::Subtle,
                !self.pending() && !self.switching && !link.capture.voice,
            ) {
                link.commit_edit(None);
                self.next_turns.visible = true;
                ui.ctx().request_repaint();
            }
        } else if left.width() > 32. {
            self.task_status(ui, left, en);
        }
    }
    pub(super) fn queue_sheet(&mut self, link: &mut Link, ui: &Ui, en: bool) {
        if !self.next_turns.visible {
            return;
        }
        let enq = &mut self.next_turns;
        let mut reclaim = None;
        let mut move_up = None;
        let mut close = false;
        let bounds = ui.available_rect_before_wrap();
        let response = Modal::new(Id::new(("core-queue", &link.pin)))
            .backdrop_color(Color32::from_black_alpha(185))
            .frame(Frame::NONE)
            .show(ui.ctx(), |ui| {
                ui.set_width((bounds.width() - 16.).clamp(198., 430.));
                panel_group(ui, |ui| {
                    section(
                        ui,
                        if enq.after.is_some() {
                            tr(en, "排队中", "Queued messages")
                        } else {
                            tr(en, "已暂停 · 取回后可编辑", "Paused · return to edit")
                        },
                    );
                    ScrollArea::vertical()
                        .id_salt("queued-items")
                        .max_height((bounds.height() - 139.).clamp(60., 464.))
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            let mut previous = None;
                            for (index, item) in
                                enq.items.iter().enumerate().filter(|(_, q)| q.here(link))
                            {
                                let row = space(ui, 64.);
                                let [main, restore] = split(row, 70.);
                                let [text, up] = split(main, 46.);
                                let (label, meta) = item.labels(en);
                                line(
                                    ui,
                                    text.left_center() - vec2(0., 10.),
                                    text.width() - 4.,
                                    &label,
                                    14.,
                                    palette(ui).text,
                                );
                                let effort = txt(&item.prefs["effort"]);
                                line(
                                    ui,
                                    text.left_center() + vec2(0., 11.),
                                    text.width() - 4.,
                                    &meta,
                                    12.,
                                    options::effort_color(effort, ui.visuals().dark_mode),
                                );
                                if let Some(earlier) = previous {
                                    let (tap, press) = hit(
                                        ui,
                                        up,
                                        ("promote", item.id),
                                        tr(en, "上移", "Move up"),
                                        true,
                                    );
                                    arrow(
                                        ui,
                                        up.center() - vec2(0., press),
                                        -Vec2::Y,
                                        palette(ui).mint,
                                    );
                                    if tap {
                                        move_up = Some((index, earlier));
                                    }
                                }
                                if action(
                                    ui,
                                    restore,
                                    ("reclaim", item.id),
                                    tr(en, "取回", "Edit"),
                                    Tone::Subtle,
                                    item.file.is_none() || !link.capture.active(),
                                ) {
                                    reclaim = Some(index);
                                }
                                previous = Some(index);
                            }
                        });
                    ui.add_space(7.);
                    let done = space(ui, 44.);
                    close = action(ui, done, "done", tr(en, "完成", "Done"), Tone::Text, true);
                });
            });
        if let Some(index) = reclaim {
            enq.reclaim(link, index, en);
        } else if let Some((a, b)) = move_up {
            enq.items.swap(a, b);
        }
        if close || response.should_close() {
            enq.visible = false;
        }
    }
}
