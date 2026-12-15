use super::*;

fn icon(ui: &Ui, rect: Rect, key: &str, art: Art, label: &str, enabled: bool) -> bool {
    let (tap, press) = hit(ui, rect, key, label, enabled);
    paint(ui, art, rect.center() - vec2(0., 8.), 22., press);
    center(
        ui,
        rect.translate(vec2(0., 13.)),
        label,
        11.5,
        if enabled {
            palette(ui).mint
        } else {
            palette(ui).sub
        },
    );
    tap
}

impl OnDevice {
    fn header(&mut self, link: &mut Link, ui: &Ui, en: bool, head: Rect, compact: bool) {
        let l = |a, b| tr(en, a, b);
        let back = head.with_max_x(head.left() + 41.);
        if hit(ui, back, "back", l("返回", "Back"), true).0 {
            self.back(link, ui.ctx(), en);
            return;
        }
        arrow(ui, back.center() - vec2(4., 8.), -Vec2::X, palette(ui).mint);
        center(
            ui,
            back.translate(vec2(-4., 13.)),
            l("返回", "Back"),
            11.5,
            palette(ui).mint,
        );
        if self.fatal || link.pin.is_empty() {
            center(
                ui,
                head.shrink2(vec2(42., 0.)),
                "Codex Core",
                17.,
                palette(ui).text,
            );
            rule(ui, head.left_bottom(), head.width());
            return;
        }
        let ready = self.available(link);
        let locked = self.account_locked(link);
        let new = head.with_min_x(head.right() - 44.);
        let menu = new.translate(vec2(-45., 0.));
        let mut title = head.with_min_x(back.right()).with_max_x(menu.left() - 4.);
        if !locked && !self.pending() && link.view["forkSupported"] == true && head.width() > 313. {
            let fork = menu.translate(vec2(-45., 0.));
            if icon(ui, fork, "fork", Art::Fork, l("分支", "Fork"), ready) {
                self.dispatch(link, json!({"op":"fork"}));
            }
            title.max.x = fork.left() - 4.;
        }
        let create = if locked {
            l("登录", "Login")
        } else {
            l("新建", "New")
        };
        if icon(
            ui,
            new,
            "new",
            if locked { Art::Prompt } else { Art::Write },
            create,
            ready,
        ) {
            if locked {
                self.account_action(link, en);
            } else {
                self.choose_project(link);
            }
        }
        if icon(
            ui,
            menu,
            "menu",
            Art::MintFolder,
            l("工具", "Tools"),
            !link.capture.active() || link.capture.ready(),
        ) {
            self.open(link, Page::Menu);
        }
        let text = match txt(&link.view["title"]) {
            "" => l("新对话", "New chat"),
            t => t,
        };
        let detail = if self.switching {
            l("正在打开…", "Opening…")
        } else if self.pending() {
            l("发送中…", "Sending…")
        } else if self.route != CoreRoute::Ready {
            self.route.detail(en)
        } else if self.profile["phone"] == true {
            "Phone Use  •  ON"
        } else if self.recurring.is_some() {
            l("周期任务运行中", "Interval active")
        } else if !txt(&link.view["owner"]).is_empty() {
            if self.profile["key"] == true {
                "ChatGPT · Core"
            } else {
                l("ChatGPT · 请登录", "ChatGPT · Sign in")
            }
        } else if !matches!(txt(&link.view["project"]), "" | "workspace") {
            txt(&link.view["project"])
        } else {
            l("本机  ·  Codex Core", "On device  ·  Core")
        };
        line(
            ui,
            title.left_center() - vec2(0., 10.),
            title.width() - 19.,
            text,
            17.,
            palette(ui).text,
        );
        let abbreviated;
        let detail = if compact
            && !self.switching
            && !self.pending()
            && self.profile["phone"] != true
            && link.view["stats"]["usage"].as_u64().is_some_and(|n| n > 0)
        {
            let count = Tokens {
                used: link.view["stats"]["usage"].as_u64().unwrap_or_default(),
                window: link.view["stats"]["window"].as_u64().unwrap_or_default(),
            };
            abbreviated = format!("{} · {detail}", count.pair(true));
            &abbreviated
        } else {
            detail
        };
        line(
            ui,
            title.left_center() + vec2(0., 12.),
            title.width(),
            detail,
            12.5,
            if self.profile["phone"] == true || self.pending() {
                palette(ui).gold
            } else {
                palette(ui).sub
            },
        );
        arrow(
            ui,
            title.right_center() - vec2(10., 9.),
            Vec2::Y,
            palette(ui).mint,
        );
        if hit(ui, title, "history", l("历史对话", "Chat history"), ready).0 {
            self.open(link, Page::History);
        }
        rule(ui, head.left_bottom(), head.width());
    }

    fn welcome(&mut self, link: &mut Link, ui: &mut Ui, en: bool, height: f32) {
        let l = |a, b| tr(en, a, b);
        let keyed = self.profile["key"] == true;
        if height > if keyed { 248. } else { 278. } {
            ui.add_space(((height - 237.) * 0.3).max(0.));
            let r = space(ui, 80.);
            paint(ui, Art::Prompt, r.center(), 50., 0.);
            let c = palette(ui).mint;
            let p = ui.painter();
            for side in [-1., 1.] {
                for i in 0..5 {
                    let x = r.center().x + side * (39. + i as f32 * 10.);
                    let a = (5 - i) as f32 / 6.;
                    block(
                        p,
                        pos2(x - 2., r.center().y - 2.),
                        4.,
                        4.,
                        c.gamma_multiply(a),
                    );
                }
            }
            let title = space(ui, 34.);
            center(ui, title, l("本机对话", "On device"), 22., palette(ui).text);
            let hint = space(ui, 27.);
            center(
                ui,
                hint,
                if keyed {
                    txt(&self.profile["service"])
                } else if !txt(&link.view["owner"]).is_empty() {
                    l("请登录原账号继续", "Sign in to the same account")
                } else {
                    l("连接模型服务后即可开始", "Connect a provider to start")
                },
                14.,
                palette(ui).sub,
            );
            ui.add_space(15.);
        }
        if !keyed {
            let official = !txt(&link.view["owner"]).is_empty();
            if height >= 102. || official {
                let label = if !txt(&self.profile["account"]).is_empty() {
                    l("新建 ChatGPT 对话", "New ChatGPT chat")
                } else {
                    l("登录 ChatGPT", "Sign in to ChatGPT")
                };
                let slot = space(ui, 52.);
                let r = Rect::from_center_size(slot.center(), vec2(slot.width().min(240.), 46.));
                if action(
                    ui,
                    r,
                    "start-chatgpt",
                    label,
                    Tone::Solid,
                    self.available(link),
                ) {
                    self.account_action(link, en);
                }
            }
            if official && height < 102. {
                return;
            }
            let slot = space(ui, 48.);
            let r = Rect::from_center_size(slot.center(), vec2(slot.width().min(240.), 46.));
            if action(
                ui,
                r,
                "add-provider",
                if official {
                    l("新建 API 对话", "New API chat")
                } else {
                    l("添加模型服务", "Add provider")
                },
                Tone::Subtle,
                self.available(link),
            ) {
                self.dispatch(link, json!({"op":if official{"newApi"}else{"key"}}));
            }
        } else {
            let row = space(ui, 72.);
            let w = row.width() / 3.;
            for (index, (art, name)) in [
                (Art::MintFolder, l("项目", "Project")),
                (Art::Plugin, l("扩展", "Extensions")),
                (Art::Phone, "Phone Use"),
            ]
            .into_iter()
            .enumerate()
            {
                let r = Rect::from_min_size(
                    row.min + vec2(w * index as f32 + 3., 0.),
                    vec2(w - 6., 66.),
                );
                let (tap, pressed) = hit(ui, r, ("quick", index), name, true);
                panel(
                    ui.painter(),
                    r.shrink(pressed),
                    palette(ui)
                        .face
                        .lerp_to_gamma(palette(ui).mint, 0.03 + pressed * 0.1),
                    Stroke::NONE,
                );
                paint(ui, art, r.center() - vec2(0., 10.), 24., pressed);
                center(ui, r.translate(vec2(0., 15.)), name, 13., palette(ui).text);
                if tap {
                    link.commit_edit(None);
                    match index {
                        0 => self.load_project(link),
                        1 => self.open(link, Page::Extensions),
                        _ => self.dispatch(link, json!({"op":"phone"})),
                    }
                }
            }
        }
    }

    // Use the same progress marker next to the action buttons or at the
    // transcript tail. A short keyboard viewport only has space for one.
    pub(super) fn task_status(&self, ui: &Ui, row: Rect, en: bool) {
        let label = if self.next_turns.transcribing() {
            tr(en, "正在转写", "Transcribing")
        } else if self.pending() {
            tr(en, "发送中", "Sending")
        } else if self.first.is_some() {
            tr(en, "生成中", "Writing")
        } else {
            tr(en, "思考中", "Thinking")
        };
        let color = palette(ui).gold;
        let base = row.left_center();
        if row.width() < 85. {
            dots(ui, row.center(), color);
            return;
        }
        paint(ui, Art::Prompt, base + vec2(13., 0.), 21., 0.);
        let animate = row.width() >= 133.;
        let mut job =
            text::LayoutJob::simple_singleline(label.to_owned(), FontId::proportional(14.), color);
        job.wrap =
            text::TextWrapping::truncate_at_width(row.width() - if animate { 61. } else { 34. });
        let text = ui.painter().layout_job(job);
        let size = text.size();
        ui.painter()
            .galley(base + vec2(31., -size.y * 0.5), text, color);
        if animate {
            dots(ui, base + vec2(47. + size.x, 0.), color);
        }
    }

    fn transcript(&mut self, link: &mut Link, ui: &mut Ui, en: bool, r: Rect, show_status: bool) {
        if r.height() < 10. {
            return;
        }
        let mut r = r;
        let (pinned, answer) = remote::pinned(ui, link, &mut r, en, self.accepts_steer(link));
        if let Some(choice) = answer {
            self.submit_answer(link, choice);
            ui.ctx().request_repaint();
        }
        let mut list = area(ui, r, ("messages", &link.pin));
        let can_fork = link.view["forkSupported"] == true
            && self.available(link)
            && !self.account_locked(link);
        let mut branch = None;
        let mut picked = None;
        let transcript = ScrollArea::vertical()
            .id_salt("messages")
            .stick_to_bottom(true)
            .auto_shrink([false, false])
            .show(&mut list, |ui| {
                ui.add_space(12.);
                if !link.error.is_empty() {
                    notice(ui, en, &link.error);
                    ui.add_space(10.);
                }
                if array(&link.view["rows"]).is_empty() && !self.pending() {
                    self.welcome(link, ui, en, r.height());
                }
                let rows = array(&link.view["rows"]);
                let mut reply = if !self.pending() && !self.switching && !link.capture.voice {
                    ReplyDraft::new(("phone-core", &link.pin), &link.inputs[5])
                } else {
                    ReplyDraft::default()
                };
                branch = link.messages.paint(
                    ui,
                    rows,
                    en,
                    (can_fork, &mut reply, pinned),
                    link.destination
                        .as_ref()
                        .map(|key| (&mut link.capture, key)),
                    self.echo
                        .as_ref()
                        .and_then(|e| Some((e.turn.as_deref()?, e.start))),
                );
                picked = reply.picked;
                if let Some(echo) = &self.echo
                    && echo.turn.is_none()
                {
                    ui.scope(|ui| {
                        rows::animate(ui, echo.start);
                        remote::message(ui, en, &echo.row, false, &mut ReplyDraft::default(), None);
                    });
                }
                if show_status && (self.pending() || pinned.is_none() && link.view["busy"] == true)
                {
                    let row = space(ui, 40.);
                    self.task_status(ui, row, en);
                }
                ui.add_space(6.);
            });
        if std::mem::take(&mut self.reveal_sent) {
            latest::follow(ui.ctx(), &transcript);
        }
        latest::show(
            &list,
            &transcript,
            tr(en, "回到底部", "Jump to latest"),
            palette(ui).mint,
            true,
            0.,
        );
        if let Some(text) = picked {
            link.commit_edit(None);
            link.inputs[5] = text;
        }
        if let Some(id) = branch {
            self.dispatch(link, json!({"op":"fork","afterTurnId":id}));
        }
    }

    pub(super) fn chat(&mut self, link: &mut Link, ui: &mut Ui, en: bool) {
        let l = |a, b| tr(en, a, b);
        let r = ui.available_rect_before_wrap();
        let pending = self.pending();
        // An automatic queue submission owns its own snapshot. Keep the
        // separate draft and the Android composing span mounted throughout.
        let lock_draft = pending
            && self.next_turns.sending.is_none()
            && self.echo.as_ref().is_none_or(|e| !e.choice);
        let recording = link.capture.voice && !pending;
        let ready = link.capture.ready();
        let busy = link.view["busy"] == true;
        let steer = self.can_steer(link);
        let queued = self.next_turns.count(link) > 0;
        let bar_h = if queued && r.height() >= 170. {
            48.
        } else {
            0.
        };
        let card_h =
            if !lock_draft && !recording && link.capture.active() && r.height() >= 132. + bar_h {
                63.
            } else {
                0.
            };
        let head_h = if r.height() < 146. + card_h + bar_h && !self.fatal && !link.pin.is_empty() {
            0.
        } else if r.height() < 420. {
            54.
        } else {
            68.
        };
        let head = r.with_max_y(r.top() + head_h);
        if head_h > 0. {
            self.header(
                link,
                ui,
                en,
                head,
                r.height() - head_h - card_h - bar_h <= 209.,
            );
        }
        if self.fatal || link.pin.is_empty() {
            let region = r.with_min_y(head.bottom() + 1.);
            let body = area(ui, region, "boot");
            if self.fatal {
                let c = palette(ui);
                let msg = body.painter().layout(
                    link.error.clone(),
                    FontId::proportional(15.),
                    c.text,
                    region.width().min(310.),
                );
                let tall = region.height() > msg.size().y + 132.;
                let y = region.center().y - (msg.size().y + if tall { 22. } else { 60. }) * 0.5;
                if tall {
                    paint(
                        &body,
                        Art::Prompt,
                        pos2(region.center().x, y - 33.),
                        36.,
                        0.,
                    );
                }
                let at = pos2(region.center().x - msg.size().x * 0.5, y);
                let retry = Rect::from_center_size(
                    pos2(region.center().x, y + msg.size().y + 40.),
                    vec2(region.width().min(144.), 48.),
                );
                body.painter().galley(at, msg, c.text);
                if action(&body, retry, "retry", l("重试", "Retry"), Tone::Solid, true) {
                    self.dispatch(link, json!({"op":"start"}));
                }
            } else {
                // Advance only on Core events. An indefinite 60 Hz spinner
                // competes with cold starts on lower-end phones.
                let (step, label) = match self.boot {
                    Boot::Launch => (1, l("启动本机核心…", "Starting Core…")),
                    Boot::Initialize => (2, l("初始化本机核心…", "Initializing Core…")),
                    Boot::Models => (3, l("读取模型列表…", "Loading models…")),
                    Boot::Chat => (4, l("打开本机对话…", "Opening chat…")),
                };
                let c = palette(ui);
                let at = region.center();
                paint(&body, Art::Prompt, at - vec2(0., 26.), 32., 0.);
                for i in 0..4 {
                    let fill = body.ctx().animate_bool_with_time(
                        body.id().with(("core-stage", i)),
                        step > i,
                        body.style().animation_time.min(0.16),
                    );
                    block(
                        body.painter(),
                        at + vec2(22. * i as f32 - 42., 6.),
                        18.,
                        4.,
                        c.edge.lerp_to_gamma(c.mint, fill),
                    );
                }
                center(&body, region.translate(vec2(0., 31.)), label, 14., c.sub);
            }
            return;
        }
        let available = r.height() - head_h - card_h - bar_h;
        let settings = if available >= 139. { 46. } else { 0. };
        let stats = if available > 209. {
            options::STATS_HEIGHT
        } else {
            0.
        };
        let inner = r.shrink2(vec2(if r.width() >= 295. { 6. } else { 3. }, 0.));
        let toolbar = inner
            .with_min_y(r.bottom() - stats - settings)
            .with_max_y(r.bottom() - stats);
        let send_w = if recording && !busy { 0. } else { 64. };
        let controls = if ready || lock_draft { 46. } else { 92. };
        let width = (inner.width() - send_w - controls - 8.).max(20.);
        let height = if lock_draft || recording {
            50.
        } else {
            link.composer_height(ui, width, available - settings - stats - 30.)
        };
        let compose = inner
            .with_min_y(toolbar.top() - height - 7.)
            .with_max_y(toolbar.top() - 7.);
        let card = inner
            .with_min_y(compose.top() - 6. - card_h)
            .with_max_y(compose.top() - 6.);
        let frame = r
            .with_min_y(card.top())
            .with_max_y(toolbar.bottom())
            .shrink(0.75);
        let tone = link
            .composer_color(ui.visuals().dark_mode)
            .unwrap_or(palette(ui).mint);
        panel(
            ui.painter(),
            frame,
            if ui.visuals().dark_mode {
                Color32::from_gray(24)
            } else {
                Color32::WHITE
            },
            Stroke::new(1_f32, tone.gamma_multiply(0.9)),
        );
        if settings > 0. {
            ui.painter().rect_filled(
                toolbar.shrink2(vec2(0., 2.)),
                0,
                palette(ui).raised.lerp_to_gamma(tone, 0.04),
            );
            let mut prefs = area(ui, toolbar, "preferences");
            if self.switching || pending {
                prefs.disable();
            }
            link.preferences(&mut prefs, en, false);
        }
        if stats > 0. {
            if let Some(start) = self.start {
                link.view["stats"]["elapsed"] = json!(start.elapsed().as_secs());
                link.view["stats"]["phase"] = json!(if pending {
                    "Sending"
                } else if questions::pending(&link.view).is_some() {
                    "Answer"
                } else if self.first.is_some() {
                    "Writing"
                } else {
                    "Thinking"
                });
                ui.ctx().request_repaint_after(Duration::from_secs(1));
            } else if let Some(m) = link.view["stats"].as_object_mut() {
                m.remove("elapsed");
                m.remove("phase");
            }
            link.remote_stats(&mut area(ui, r.with_min_y(toolbar.bottom()), "stats"), en);
        }
        let middle = r
            .with_min_y(head.bottom() + 1.)
            .with_max_y(card.top() - bar_h - 4.);
        self.transcript(link, ui, en, middle, true);
        if bar_h > 4. {
            let slot = inner
                .with_min_y(card.top() - bar_h)
                .with_max_y(card.top() - 4.);
            self.queue_bar(link, ui, slot, en);
        }
        if card_h > 0. {
            link.attachment_card(ui, card, en);
        }
        let [mut edit, send] = split(compose, send_w);
        if !ready && !lock_draft {
            let toggle = edit
                .with_max_x(edit.left() + 43.)
                .with_min_y(edit.bottom() - 50.);
            if !self.switching && !pending {
                link.voice_toggle(ui, toggle, en);
            } else {
                capture::tool_icon(ui, toggle.center(), "voice", palette(ui).sub);
            }
            edit.min.x += 46.;
        }
        let add = edit
            .with_min_x(edit.right() - 43.)
            .with_min_y(edit.bottom() - 50.);
        if pending || self.switching {
            dots(ui, add.center(), palette(ui).gold);
        } else {
            link.attachment_button(ui, add, en);
        }
        edit.max.x -= 46.;
        let preparing = self
            .echo
            .as_ref()
            .filter(|_| pending)
            .and_then(|echo| echo.preparing.as_deref());
        let hint = if lock_draft && preparing.is_some() {
            if link.capture.recorded() {
                l("正在转写…", "Transcribing…")
            } else {
                l("处理附件…", "Processing…")
            }
        } else {
            l("给 Codex 发消息", "Message Codex")
        };
        if recording {
            link.hold_voice(ui, edit, en);
        } else if lock_draft || self.switching {
            line(
                ui,
                edit.left_center() + vec2(8., 0.),
                edit.width() - 12.,
                hint,
                15.,
                palette(ui).sub,
            );
        } else {
            link.composer(ui, edit, hint);
        }
        let send = send.with_min_y(send.bottom() - 50.);
        if let Some(id) = preparing {
            if action(
                ui,
                send,
                ("cancel-media", id),
                l("停止", "Stop"),
                Tone::Danger,
                true,
            ) {
                self.dispatch(link, json!({"op":"stop","attachment":id}));
            }
        } else if busy {
            let turn = txt(&link.view["turn"]).to_owned();
            let stop = recording || lock_draft || (link.inputs[5].trim().is_empty() && !ready);
            if stop {
                let guarded = self.echo.as_ref().is_some_and(|e| recent_send(ui, e.start));
                if compose_action(
                    ui,
                    send,
                    ("stop", &link.pin, &turn),
                    en,
                    true,
                    !self.switching && !guarded,
                ) {
                    self.dispatch(link, json!({"op":"stop","turn":turn}));
                }
            } else if compose_action(
                ui,
                send,
                ("steer", &link.pin, &turn, link.capture.generation()),
                en,
                false,
                steer && (!ready || card_h > 0.),
            ) {
                if link.capture.recorded() {
                    self.ask_voice(link, en);
                } else {
                    self.submit(link);
                }
            }
        } else if !recording {
            let enabled = self.available(link)
                && (if ready {
                    card_h > 0.
                } else {
                    !link.inputs[5].trim().is_empty()
                });
            let trigger = if !pending
                && self.profile["key"] == true
                && (!link.capture.recorded() || !txt(&self.profile["speechId"]).is_empty())
            {
                compose_action(
                    ui,
                    send,
                    ("send", link.capture.generation(), &link.pin),
                    en,
                    false,
                    enabled,
                )
            } else {
                action(
                    ui,
                    send,
                    ("setup-send", link.capture.generation(), &link.pin),
                    if pending {
                        l("发送中", "Wait")
                    } else if self.profile["key"] != true {
                        if txt(&link.view["owner"]).is_empty() {
                            l("连接", "Setup")
                        } else {
                            l("登录", "Login")
                        }
                    } else if link.capture.recorded() && txt(&self.profile["speechId"]).is_empty() {
                        l("转写", "Setup")
                    } else {
                        l("发送", "Send")
                    },
                    Tone::Solid,
                    enabled,
                )
            };
            if trigger {
                if self.profile["key"] != true {
                    link.commit_edit(None);
                    if txt(&link.view["owner"]).is_empty() {
                        self.dispatch(link, json!({"op":"key"}));
                    } else {
                        self.account_action(link, en);
                    }
                } else if link.capture.recorded() {
                    self.ask_voice(link, en);
                } else {
                    self.submit(link);
                }
            }
        }
        link.attachment_picker(ui, en, !self.switching && !pending);
    }
}
