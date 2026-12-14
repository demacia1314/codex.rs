use super::*;
mod compose;

fn picker_id() -> Id {
    Id::new("link-mobile-picker")
}

pub(crate) fn dismiss(ctx: &Context) -> bool {
    capture::dismiss(ctx) || ctx.data_mut(|d| d.remove_temp::<String>(picker_id()).is_some())
}

fn picker(ui: &Ui, en: bool, view: &V) -> Option<String> {
    let mut choice = None;
    let r = ui.available_rect_before_wrap();
    let response = Modal::new(Id::new("mobile-threads"))
        .backdrop_color(Color32::from_black_alpha(185))
        .frame(Frame::NONE)
        .show(ui.ctx(), |ui| {
            ui.set_width((r.width() - 16.).clamp(190., 422.));
            panel_group(ui, |ui| {
                section(ui, tr(en, "切换对话", "Switch conversation"));
                ScrollArea::vertical()
                    .id_salt("thread-list")
                    .max_height((r.height() - 158.).clamp(58., 466.))
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        let threads = array(&view["threads"]);
                        if threads.is_empty() {
                            body(
                                ui,
                                tr(en, "暂无其他会话", "No other conversations"),
                                14.,
                                SUB,
                            );
                            ui.add_space(8.);
                        }
                        for thread in threads {
                            let id = txt(&thread["id"]);
                            if id.is_empty() {
                                continue;
                            }
                            let text = match txt(&thread["title"]) {
                                "" => tr(en, "新对话", "New chat"),
                                text => text,
                            };
                            let active = thread["id"] == view["thread"];
                            let row = space(ui, 54.);
                            let (tapped, pressed) = hit(ui, row, ("open", id), text, true);
                            paint(
                                ui,
                                Art::Chat,
                                row.left_center() + vec2(15., 0.),
                                22.,
                                pressed,
                            );
                            line(
                                ui,
                                row.left_center() + vec2(34., 0.),
                                row.width() - 53.,
                                text,
                                15.,
                                if active { MINT } else { TEXT },
                            );
                            if active {
                                block(
                                    ui.painter(),
                                    row.right_center() - vec2(12., 3.),
                                    6.,
                                    6.,
                                    MINT,
                                );
                            }
                            rule(ui, row.left_bottom() - vec2(0., 1.), row.width());
                            if tapped {
                                if !active || view["loading"] == true || view["unavailable"] == true
                                {
                                    choice = Some(id.to_owned());
                                }
                                dismiss(ui.ctx());
                            }
                        }
                    });
                ui.add_space(9.);
                let cancel = space(ui, 48.);
                if action(
                    ui,
                    cancel,
                    "close-picker",
                    tr(en, "取消", "Cancel"),
                    Tone::Subtle,
                    true,
                ) {
                    dismiss(ui.ctx());
                }
            });
        });
    if response.should_close() {
        dismiss(ui.ctx());
    }
    choice
}

fn message(ui: &mut Ui, en: bool, item: &V) {
    let user = item["user"] == true;
    let text = txt(&item["text"]);
    if user {
        transcript::files(ui, item);
    }
    if text.is_empty() {
        return;
    }
    if user {
        if item["truncated"] == true {
            transcript::partial(ui, en);
        }
        let w = ui.available_width();
        let galley = ui.painter().layout(
            text.to_owned(),
            FontId::proportional(16.),
            TEXT,
            w * 0.85 - 25.,
        );
        let r = space(ui, galley.size().y + 22.);
        if ui.is_rect_visible(r) {
            let bubble = r.with_min_x(r.right() - galley.size().x - 24.);
            panel(
                ui.painter(),
                bubble,
                FACE.lerp_to_gamma(MINT, 0.14),
                Stroke::new(1_f32, FACE.lerp_to_gamma(MINT, 0.36)),
            );
            ui.painter()
                .galley(bubble.left_top() + vec2(12., 11.), galley, TEXT);
        }
    } else {
        let header = space(ui, 28.);
        paint(
            ui,
            Art::Prompt,
            header.left_center() + vec2(11., 0.),
            20.,
            0.,
        );
        line(
            ui,
            header.left_center() + vec2(28., 0.),
            header.width() - 30.,
            "Codex",
            14.,
            MINT,
        );
        ui.add_space(5.);
        transcript::reply(ui, item, en, true);
    }
    ui.add_space(if en { 19. } else { 17. });
}

impl Link {
    pub(super) fn remote(&mut self, ui: &mut Ui, en: bool) {
        let l = |a, b| tr(en, a, b);
        let ctx = ui.ctx().clone();
        let r = ui.available_rect_before_wrap();
        let short = r.height() < 400.;
        let Some(peer) = array(&self.data["devices"])
            .iter()
            .find(|d| d["id"] == self.target && d["connected"] == true && d["online"] == true)
        else {
            dismiss(&ctx);
            self.watch(&ctx, "");
            ctx.request_repaint();
            return;
        };
        let loaded = self.view.is_object();
        let phone = self.view["mobile"] == true;
        let can_control = self.online && loaded && peer["level"] == 2;
        let loading = self.view["loading"] == true;
        let unavailable = self.view["unavailable"] == true;
        let control = can_control && !loading && !unavailable;
        let busy = self.online && self.view["busy"] == true;
        let independent = self.view["independent"] == true;
        let uploading = self.upload_percent();
        let waiting = self.delivery_id().is_some() || self.text_receipt.is_some();
        let binding = self.binding_pin();
        let awaiting = l("等待电脑接收", "Waiting for PC");
        let switch = can_control && !phone && independent && uploading.is_none();
        let uploads = control && !phone && self.view["uploads"] == true;
        // A permission change must never leave the microphone running behind
        // a read-only, loading or disconnected screen.
        if !uploads && self.capture.active() && (self.online || !self.capture.ready()) {
            self.capture.clear();
        }
        let card_h = if uploads && self.capture.active() && r.height() >= 142. {
            64.
        } else {
            0.
        };
        let attach_w = if uploads { 52. } else { 0. };
        let compact = (self.composing() || card_h > 0.) && r.height() < 155. + card_h;
        let head = r.with_max_y(
            r.top()
                + if compact {
                    0.
                } else if short {
                    56.
                } else {
                    70.
                },
        );
        if !compact {
            let back = head.with_max_x(head.left() + 44.);
            let shared = peer["user"] != self.session["user"];
            let back_label = if uploading.is_some() {
                l("取消", "Cancel")
            } else if shared {
                l("断开", "Leave")
            } else {
                l("返回", "Back")
            };
            if hit(ui, back, ("back", uploading.is_some()), back_label, true).0 {
                dismiss(&ctx);
                self.leave(&ctx);
                ctx.request_repaint();
                return;
            }
            arrow(ui, back.center() - vec2(3., 9.), -Vec2::X, MINT);
            center(ui, back.translate(vec2(-3., 11.)), back_label, 11.5, MINT);
            let title = match txt(&self.view["title"]) {
                _ if !loaded || phone => txt(&peer["label"]),
                "" if loading || unavailable => array(&self.view["threads"])
                    .iter()
                    .find(|t| t["id"] == self.pin)
                    .map(|t| txt(&t["title"]))
                    .filter(|s| !s.is_empty())
                    .unwrap_or(l("会话", "Conversation")),
                "" => l("新对话", "New chat"),
                title => title,
            };
            let label = if binding {
                self.wait_title(en).to_owned()
            } else if let Some(pending) = &self.text_receipt {
                pending.label(en).to_owned()
            } else if waiting {
                awaiting.to_owned()
            } else if uploading.is_some() {
                l("上传中 · 取消后可切换会话", "Cancel upload to switch chats").to_owned()
            } else if !loaded {
                if peer["mobile"] == true {
                    "Android".to_owned()
                } else {
                    l("电脑", "Desktop").to_owned()
                }
            } else if !phone && !independent && can_control {
                l(
                    "升级电脑端以独立切换会话",
                    "Update desktop for independent chats",
                )
                .to_owned()
            } else if shared {
                format!(
                    "@{}  ·  {}",
                    txt(&peer["user"]),
                    access::scope(en, phone, &peer["level"])
                )
            } else if phone {
                access::scope(en, true, &peer["level"]).to_owned()
            } else {
                format!(
                    "{}  ·  {}",
                    txt(&peer["label"]),
                    match txt(&self.view["model"]) {
                        "" => "Codex",
                        model => model,
                    }
                )
            };
            let title_rect = head
                .with_min_x(back.right())
                .with_max_x(head.right() - if switch { 49. } else { 0. });
            line(
                ui,
                title_rect.left_center() - vec2(0., 10.),
                title_rect.width() - if switch { 20. } else { 1. },
                title,
                17.,
                TEXT,
            );
            line(
                ui,
                title_rect.left_center() + vec2(0., 12.),
                title_rect.width() - 4.,
                &label,
                12.5,
                SUB,
            );
            if switch {
                arrow(ui, title_rect.right_center() - vec2(13., 9.), Vec2::Y, MINT);
                if hit(
                    ui,
                    title_rect,
                    "threads",
                    l("切换对话", "Switch conversation"),
                    true,
                )
                .0
                {
                    ctx.data_mut(|d| d.insert_temp(picker_id(), self.target.clone()));
                }
                let new = head.with_min_x(head.right() - 48.);
                let (tap, press) = hit(ui, new, "new", l("新对话", "New conversation"), true);
                paint(ui, Art::Write, new.center() - vec2(0., 8.), 21., press);
                center(
                    ui,
                    new.translate(vec2(0., 14.)),
                    l("新建", "New"),
                    11.5,
                    MINT,
                );
                if tap {
                    if self.composing() {
                        self.commit_edit(None);
                    }
                    self.action(&ctx, "new", "");
                }
            }
            rule(ui, head.left_bottom(), head.width());
        }
        let progress_id = ui.id().with(("queued", txt(&self.view["thread"])));
        let mut receipt = SUB;
        if self.queued {
            let start = ctx.data_mut(|d| *d.get_temp_mut_or_insert_with(progress_id, Instant::now));
            if let Some(left) = Duration::from_millis(2500).checked_sub(start.elapsed()) {
                let fade = Duration::from_secs_f32(ui.style().animation_time);
                if left > fade || fade.is_zero() {
                    ctx.request_repaint_after(left.saturating_sub(fade));
                } else {
                    receipt = SUB.gamma_multiply(left.as_secs_f32() / fade.as_secs_f32());
                    ctx.request_repaint();
                }
            } else {
                self.queued = false;
            }
        } else {
            ctx.data_mut(|d| d.remove::<Instant>(progress_id));
        }
        let available = r.height() - head.height() - card_h;
        let approval = control && !binding && !phone && self.view["approval"].is_string();
        let progress =
            (approval || busy) && !loading && !unavailable && !phone && available >= 134.;
        let tools = control
            && switch
            && !waiting
            && self.view["prefs"].is_object()
            && available >= if progress { 166. } else { 134. };
        let stats = self.view["stats"].is_object()
            && !phone
            && !loading
            && !unavailable
            && available >= options::STATS_HEIGHT + if progress { 180. } else { 141. };
        let settings_h = if tools { 44. } else { 0. };
        let stats_h = if stats { options::STATS_HEIGHT } else { 0. };
        let extra = (self.pending_here() || self.queued) && available >= 246.;
        let reserved = settings_h + stats_h + if progress { 49. } else { 0. };
        let padding = if extra { 36. } else { 13. };
        let primary = self.primary_send();
        let both = primary == SendMode::Steer && self.supports_send(SendMode::Queue);
        let queue_above = both && progress && !approval && r.width() < 350.;
        let send_width = if primary == SendMode::Steer { 82. } else { 62. };
        let buttons_width = send_width + if both && !queue_above { 72. } else { 0. };
        let can_send = control
            && !binding
            && self.supports_send(primary)
            && self.send_pending.is_none()
            && if self.capture.active() {
                uploads && card_h > 0. && self.capture.ready()
            } else {
                !self.inputs[5].trim().is_empty()
            };
        let mut enqueue = false;
        let draft = if control {
            self.composer_height(
                ui,
                (split(r, buttons_width)[0].width() - attach_w).max(1.),
                available - reserved - padding - 20.,
            )
        } else {
            0.
        };
        let foot = if control { draft + padding } else { 33. };
        let bottom = r.with_min_y(r.bottom() - foot);
        let card = r.with_min_y(bottom.top() - card_h).with_max_y(bottom.top());
        let toolbar = r
            .with_min_y(card.top() - settings_h - stats_h)
            .with_max_y(card.top() - stats_h);
        let mut middle = r
            .with_min_y(head.bottom() + 1.)
            .with_max_y(toolbar.top() - 1.);
        if !loaded {
            dismiss(&ctx);
        }
        if let Some(error) = self.mobile_notice()
            && middle.height() > if progress { 145. } else { 95. }
        {
            let banner = middle.with_max_y(middle.top() + 50.);
            middle.min.y = banner.bottom();
            let mut child = area(ui, banner, "errors");
            ScrollArea::vertical().show(&mut child, |ui| notice(ui, en, error));
        }
        if progress {
            let info = middle.with_min_y(middle.bottom() - 49.);
            middle.max.y = info.top();
            if approval {
                let [deny, review] = pair(info);
                if action(
                    ui,
                    deny,
                    ("deny", txt(&self.view["approval"])),
                    l("拒绝", "Deny"),
                    Tone::Danger,
                    true,
                ) {
                    self.action(&ctx, "deny", "");
                }
                if action(
                    ui,
                    review,
                    ("review", txt(&self.view["approval"])),
                    l("审核请求", "Review"),
                    Tone::Solid,
                    true,
                ) {
                    self.action(&ctx, "allow", "");
                }
            } else {
                let stop = if queue_above { 57. } else { 78. };
                let mut end = info.right() - stop;
                if queue_above {
                    let queue = info.with_max_x(end - 6.).with_min_x(end - 70.);
                    end = queue.left();
                    enqueue = action(
                        ui,
                        queue,
                        (
                            "queue",
                            &self.pin,
                            txt(&self.view["turn"]),
                            self.capture.generation(),
                        ),
                        SendMode::Queue.label(en),
                        Tone::Subtle,
                        can_send,
                    );
                }
                let count = self.view["queuedCount"].as_u64().unwrap_or_default();
                let status = if count > 0 {
                    format!("{} {count}", l("排队中", "Queued"))
                } else if control && !self.inputs[5].trim().is_empty() && primary == SendMode::Send
                {
                    l("任务结束后可发送", "Send when done").to_owned()
                } else {
                    l("正在工作", "Working").to_owned()
                };
                dots(ui, info.left_center() + vec2(15., 1.), GOLD);
                line(
                    ui,
                    info.left_center() + vec2(34., 0.),
                    (end - info.left() - 39.).max(1.),
                    &status,
                    14.,
                    GOLD,
                );
                if control
                    && action(
                        ui,
                        info.with_min_x(info.right() - stop),
                        ("stop", txt(&self.view["turn"])),
                        l("停止", "Stop"),
                        Tone::Danger,
                        !binding,
                    )
                {
                    self.action(&ctx, "stop", "");
                }
            }
        }
        let key = (&self.target, txt(&self.view["thread"]));
        let mut list = area(ui, middle, ("history", key));
        ScrollArea::vertical()
            .id_salt("messages")
            .stick_to_bottom(true)
            .auto_shrink([false, false])
            .show(&mut list, |ui| {
                ui.add_space(14.);
                self.inbox(ui, en);
                if !loaded || loading || unavailable {
                    if !self.can_retry_view() {
                        let row = space(ui, 54.);
                        dots(
                            ui,
                            row.center() - vec2(0., 12.),
                            if self.online { MINT } else { GOLD },
                        );
                        center(
                            ui,
                            row.translate(vec2(0., 11.)),
                            self.wait_title(en),
                            15.,
                            TEXT,
                        );
                    } else {
                        body(ui, self.wait_title(en), 16., TEXT);
                        ui.add_space(14.);
                        let row = space(ui, 48.);
                        let [retry, other] = pair(row);
                        if switch
                            && action(
                                ui,
                                other,
                                "switch-wait",
                                l("切换会话", "Switch chat"),
                                Tone::Subtle,
                                true,
                            )
                        {
                            ctx.data_mut(|d| d.insert_temp(picker_id(), self.target.clone()));
                        }
                        if action(
                            ui,
                            if switch { retry } else { row },
                            ("retry", &self.target, &self.pin),
                            l("重新同步", "Retry sync"),
                            Tone::Solid,
                            true,
                        ) {
                            self.retry_view(&ctx);
                        }
                    }
                    return;
                }
                if phone {
                    empty(
                        ui,
                        Art::Phone,
                        if self.online {
                            l("已连接到手机", "Phone connected")
                        } else {
                            l("手机", "Phone")
                        },
                        if control {
                            l("向这台手机发送一条留言", "Send a note to this phone.")
                        } else {
                            l("仅显示在线状态", "Online status only")
                        },
                    );
                    return;
                }
                let rows = array(&self.view["rows"]);
                if rows.is_empty() && !approval {
                    empty(
                        ui,
                        Art::Terminal,
                        l("还没有消息", "No messages yet"),
                        if busy {
                            l("等待电脑回复…", "Waiting for a reply…")
                        } else if control {
                            l("发送消息，开始对话", "Send a message to get started.")
                        } else {
                            l("等待主机更新", "Waiting for the host")
                        },
                    );
                }
                for (index, item) in rows.iter().enumerate() {
                    ui.push_id(("link-message", index, txt(&item["text"])), |ui| {
                        message(ui, en, item)
                    });
                }
                if approval {
                    section(ui, l("需要审批", "Approval required"));
                    transcript::approval(ui, en, true, txt(&self.view["request"]));
                    ui.add_space(10.);
                }
            });
        if !loaded {
            return;
        }
        rule(ui, toolbar.min, toolbar.width());
        if tools {
            self.remote_preferences(&mut area(ui, toolbar, "preferences"), en);
        }
        if stats {
            let stats = r.with_min_y(toolbar.bottom()).with_max_y(card.top());
            self.remote_stats(&mut area(ui, stats, "stats"), en);
        }
        if control {
            if card_h > 0. {
                self.attachment_card(ui, card, en);
            }
            let [mut edit, send] = split(
                bottom
                    .with_min_y(bottom.bottom() - draft - 6.)
                    .with_max_y(bottom.bottom() - 6.),
                buttons_width,
            );
            if uploads {
                let attach = edit
                    .with_max_x(edit.left() + 44.)
                    .with_min_y(edit.bottom() - 50.);
                if waiting || binding {
                    dots(ui, attach.center(), GOLD);
                } else if let Some(percent) = uploading {
                    center(ui, attach, &format!("{percent}%"), 13., MINT);
                } else {
                    self.attachment_button(ui, attach, en);
                }
                edit.min.x += attach_w;
            }
            let hint = if phone {
                l("给手机留言", "Send a note")
            } else {
                l("给 Codex 发消息", "Message Codex")
            };
            if self.capture.active() && !self.capture.ready() {
                // Keep Done and Cancel above the keyboard even on a very short
                // landscape display. Editing resumes as soon as the file is ready.
                let mut field = area(ui, edit, "preparing");
                field.disable();
                self.field(&mut field, 5, hint);
            } else {
                self.composer(ui, edit, hint);
            }
            let send = send.with_min_y(send.bottom() - 50.);
            let send = if both && !queue_above && uploading.is_none() && !waiting {
                let [queue, primary] = split(send, send_width);
                enqueue = action(
                    ui,
                    queue,
                    (
                        "queue",
                        &self.pin,
                        txt(&self.view["turn"]),
                        self.capture.generation(),
                    ),
                    SendMode::Queue.label(en),
                    Tone::Subtle,
                    can_send,
                );
                primary
            } else {
                send
            };
            if binding {
                let retry = self.can_retry_view();
                if action(
                    ui,
                    send,
                    ("retry-pin", &self.pin),
                    if retry {
                        l("重试", "Retry")
                    } else {
                        l("请稍候", "Wait")
                    },
                    Tone::Solid,
                    retry,
                ) {
                    self.retry_view(&ctx);
                }
            } else if uploading.is_some() {
                if action(
                    ui,
                    send,
                    ("cancel-upload", self.capture.generation()),
                    l("取消", "Cancel"),
                    Tone::Danger,
                    true,
                ) {
                    self.cancel_upload();
                    ctx.request_repaint();
                }
            } else if enqueue
                || action(
                    ui,
                    send,
                    (
                        "send",
                        primary,
                        &self.target,
                        &self.pin,
                        txt(&self.view["turn"]),
                        self.capture.generation(),
                    ),
                    if waiting || self.send_pending.is_some() && !self.pending_here() {
                        l("请稍候", "Wait")
                    } else {
                        primary.label(en)
                    },
                    Tone::Solid,
                    can_send,
                )
            {
                let mode = if enqueue { SendMode::Queue } else { primary };
                if self.capture.ready() {
                    self.send_file(&ctx, en, mode);
                } else {
                    self.send_message(&ctx, en, mode);
                }
                if self.send_pending.is_some() && self.composing() {
                    self.commit_edit(None);
                    ctx.request_repaint();
                }
            }
            if extra {
                line(
                    ui,
                    bottom.left_top() + vec2(1., 16.),
                    bottom.width(),
                    if let Some(pending) = &self.text_receipt {
                        pending.label(en)
                    } else if waiting {
                        l(
                            "已上传 · 等待电脑确认接收",
                            "Uploaded · Waiting for PC receipt",
                        )
                    } else if uploading.is_some() {
                        l(
                            "上传中 · 取消会保留附件",
                            "Uploading · Cancel to keep a draft",
                        )
                    } else if self.pending_here() {
                        l("发送中…", "Sending…")
                    } else {
                        l("已提交至设备队列", "Added to device queue")
                    },
                    13.,
                    receipt,
                );
            }
        } else if !loading && !unavailable {
            center(
                ui,
                bottom,
                if !self.online {
                    l(
                        "正在重连 · 上次同步内容只读",
                        "Reconnecting · Read-only snapshot",
                    )
                } else if phone {
                    l("只看状态，不能留言", "Status only · Notes disabled")
                } else {
                    l(
                        "仅可查看，不能发送消息或审批",
                        "View only · No messages or approvals",
                    )
                },
                13.,
                if self.online { SUB } else { GOLD },
            );
        }
        self.attachment_picker(ui, en, uploads && !binding && self.send_pending.is_none());
        let picking = ctx.data(|d| d.get_temp::<String>(picker_id()));
        if let Some(id) = picking {
            if switch && self.target == id {
                if let Some(choice) = picker(ui, en, &self.view) {
                    self.action(&ctx, "open", &choice);
                }
            } else {
                dismiss(&ctx);
            }
        }
    }
}
