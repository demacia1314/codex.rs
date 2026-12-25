use super::*;
mod compose;

pub(super) struct Answer {
    pub(super) id: String,
    pub(super) picks: Vec<usize>,
    pub(super) text: String,
}

/// Reserve space immediately above the editor. The question has its own
/// scroll area, including when the keyboard leaves only a short viewport.
pub(super) fn pinned(
    ui: &mut Ui,
    link: &mut Link,
    middle: &mut Rect,
    en: bool,
    enabled: bool,
) -> (Option<usize>, Option<Answer>) {
    let Some((i, row)) = questions::pending(&link.view) else {
        return (None, None);
    };
    if middle.height() < 78. {
        return (None, None);
    }
    let qs = &row["questions"];
    let id = txt(&row["questionId"]);
    let measure = Id::new(("quick-size", middle.width().to_bits(), qs));
    let wanted = ui.data(|d| d.get_temp::<f32>(measure)).unwrap_or(252.);
    let cap = (middle.height() * 0.49)
        .clamp(70., 252.)
        .min(middle.height() - 12.);
    let frame = middle.with_min_y(middle.bottom() - wanted.min(cap));
    middle.max.y = frame.top() - 4.;
    let key = (
        &link.target,
        &link.pin,
        txt(&link.view["scope"]),
        txt(&row["turnId"]),
        id,
    );
    let mut body = area(ui, frame.shrink2(vec2(4., 2.)), ("choice", key));
    if !enabled {
        body.disable()
    }
    let mut panel = questions::Choices::new(true, en, cap - 6., row["multiAnswer"] == true);
    let scrolled = ScrollArea::vertical()
        .auto_shrink([false, true])
        .min_scrolled_height(38.)
        .show(&mut body, |ui| panel.show(ui, key, qs));
    if let Some((key, value)) = panel.search {
        link.choice_filter = Some((ui.ctx().clone(), key));
        link.edit = Some(Editor {
            name: tr(en, "筛选选项", "Filter options").into(),
            value,
            secret: false,
            id: 6,
            destination: None,
        });
    }
    let measured = scrolled.content_size.y.ceil() + 6.;
    if (wanted - measured).abs() > 1. {
        ui.data_mut(|d| d.insert_temp(measure, measured));
        ui.ctx()
            .request_discard("fit answers above the mobile editor");
    }
    let picks = scrolled.inner;
    let answer = picks.and_then(|picks| {
        Some(Answer {
            id: id.to_owned(),
            text: questions::assemble(qs, &picks)?,
            picks,
        })
    });
    (Some(i), answer)
}

#[derive(Clone, Default)]
struct Picker {
    target: String,
    projects: bool,
}
fn show_picker(ctx: &Context, target: &str, projects: bool) {
    ctx.data_mut(|d| {
        d.insert_temp(
            picker_id(),
            Picker {
                target: target.into(),
                projects,
            },
        )
    });
}

fn current_folder(view: &V) -> &str {
    array(&view["projects"])
        .iter()
        .take(64)
        .find(|p| p["id"].is_string() && p["id"] == view["projectId"])
        .map(|p| txt(&p["name"]))
        .unwrap_or_default()
}

fn picker_id() -> Id {
    Id::new("link-mobile-picker")
}

pub(crate) fn dismiss(ctx: &Context) -> bool {
    capture::dismiss(ctx) || ctx.data_mut(|d| d.remove_temp::<Picker>(picker_id()).is_some())
}

enum PickerAction {
    Delete(String),
    Open(String),
    Rewind,
    Update(&'static str),
}
fn picker(ui: &Ui, en: bool, link: &Link, projects: bool) -> Option<PickerAction> {
    let view = &link.view;
    let rewind = link.rewind_text().is_some();
    let mut choice = None;
    let r = ui.available_rect_before_wrap();
    let response = Modal::new(Id::new("mobile-threads"))
        .backdrop_color(Color32::from_black_alpha(185))
        .frame(Frame::NONE)
        .show(ui.ctx(), |ui| {
            ui.set_width((r.width() - 16.).clamp(190., 422.));
            panel_group(ui, |ui| {
                section(
                    ui,
                    if projects {
                        tr(en, "选择项目文件夹", "Choose a project folder")
                    } else {
                        tr(en, "切换对话", "Switch conversation")
                    },
                );
                ScrollArea::vertical()
                    .id_salt(("thread-list", &link.target, projects))
                    .max_height((r.height() - 158.).clamp(58., 466.))
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        if projects {
                            for project in array(&view["projects"]).iter().take(64) {
                                let id = txt(&project["id"]);
                                if id.len() != 32
                                    || !id.bytes().all(|b| b.is_ascii_hexdigit())
                                    || txt(&project["name"]).is_empty()
                                {
                                    continue;
                                }
                                let current = project["id"] == view["projectId"];
                                if folder_item(
                                    ui,
                                    Art::Folder,
                                    txt(&project["name"]),
                                    txt(&project["hint"]),
                                    if current {
                                        tr(en, "当前", "Open")
                                    } else {
                                        ""
                                    },
                                    link.online && !link.waiting_for_view(),
                                ) {
                                    if let Some(pin) = link.project_pin(id) {
                                        choice = Some(PickerAction::Open(pin));
                                    }
                                    dismiss(ui.ctx());
                                }
                            }
                            return;
                        }
                        if !projects
                            && let Some((title, detail, badge, cmd, enabled)) =
                                Link::host_update_summary(view, en)
                            && folder_item(
                                ui,
                                Art::Globe,
                                &title,
                                &detail,
                                &badge,
                                enabled && link.online && !link.waiting_for_view(),
                            )
                        {
                            choice = Some(PickerAction::Update(cmd));
                            if cmd == "install" {
                                dismiss(ui.ctx());
                            }
                        }
                        if !array(&view["projects"]).is_empty()
                            && folder_item(
                                ui,
                                Art::MintFolder,
                                tr(en, "在项目中新建", "New chat in project"),
                                current_folder(view),
                                "+",
                                link.online,
                            )
                        {
                            show_picker(ui.ctx(), &link.target, true);
                        }
                        if rewind {
                            let row = space(ui, 44.);
                            if action(
                                ui,
                                row,
                                ("rewind", txt(&view["rewindTurnId"])),
                                tr(
                                    en,
                                    "撤回上一轮 · 在分支中编辑文字",
                                    "Edit last prompt in a fork",
                                ),
                                Tone::Subtle,
                                true,
                            ) {
                                choice = Some(PickerAction::Rewind);
                                dismiss(ui.ctx());
                            }
                            ui.add_space(6.);
                        }
                        let threads = array(&view["threads"]);
                        for (k, text) in link.drafts.iter().filter(|(k, _)| {
                            k.device == link.target
                                && k.thread.starts_with("draft-")
                                && !k.thread.starts_with("draft-temp-")
                                && !threads.iter().any(|row| row["id"] == k.thread)
                        }) {
                            if folder_item(
                                ui,
                                Art::Write,
                                text.lines().next().unwrap_or(""),
                                tr(en, "未发送", "Unsent"),
                                tr(en, "草稿", "Draft"),
                                true,
                            ) {
                                choice = Some(PickerAction::Open(k.thread.clone()));
                                dismiss(ui.ctx());
                            }
                        }
                        if threads.is_empty() {
                            body(
                                ui,
                                tr(en, "暂无其他会话", "No other conversations"),
                                14.,
                                palette(ui).sub,
                            );
                            ui.add_space(8.);
                        }
                        let mut titles = std::collections::HashMap::new();
                        for thread in threads {
                            *titles.entry(txt(&thread["title"])).or_insert(0usize) += 1;
                        }
                        for thread in threads {
                            let id = txt(&thread["id"]);
                            if id.is_empty() {
                                continue;
                            }
                            let text = display_title(txt(&thread["title"]), en, false);
                            let active = thread["id"] == view["thread"];
                            let drafted = if active {
                                !link.inputs[5].is_empty() || link.capture.ready()
                            } else {
                                link.drafts
                                    .iter()
                                    .any(|(k, _)| k.device == link.target && k.thread == id)
                                    || link.capture.parked(&link.target, id)
                            };
                            let mut detail = String::new();
                            if titles.get(txt(&thread["title"])).copied().unwrap_or(0) > 1 {
                                let at = id.char_indices().rev().nth(5).map_or(0, |(i, _)| i);
                                detail = format!("#{}", &id[at..]);
                            }
                            if drafted {
                                if !detail.is_empty() {
                                    detail.push_str(" · ");
                                }
                                detail.push_str(tr(en, "草稿", "Draft"));
                            }
                            let task = txt(&thread["state"]);
                            let state = task_label(thread, en);
                            if !state.is_empty() {
                                if detail.is_empty() {
                                    detail = state.into();
                                } else {
                                    detail = format!("{state} · {detail}");
                                }
                            }
                            let mut row = space(ui, 54.);
                            let depth = thread["depth"].as_u64().unwrap_or_default().min(5);
                            row.min.x += depth as f32 * 13.;
                            if view["deleteSupported"] == true {
                                if delete_row(
                                    ui,
                                    row,
                                    id,
                                    en,
                                    link.deleting.is_none()
                                        && !matches!(task, "running" | "review" | "queued"),
                                ) {
                                    choice = Some(PickerAction::Delete(id.into()));
                                    dismiss(ui.ctx());
                                    return;
                                }
                                row = row.with_max_x(row.right() - 52.);
                            }
                            if thread["temporary"] == true {
                                detail = format!("{} · {detail}", tr(en, "临时", "Temp"));
                            }
                            if !detail.is_empty() {
                                line(
                                    ui,
                                    row.left_center() + vec2(34., 11.),
                                    row.width() - 53.,
                                    &detail,
                                    11.5,
                                    match task {
                                        "running" | "review" => palette(ui).gold,
                                        "failed" => palette(ui).rose,
                                        "queued" => palette(ui).sky,
                                        "finished" => palette(ui).mint,
                                        _ if drafted => palette(ui).mint,
                                        _ => palette(ui).sub,
                                    },
                                );
                            }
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
                                row.left_center()
                                    + vec2(34., if detail.is_empty() { 0. } else { -9. }),
                                row.width() - 53.,
                                text,
                                15.,
                                if active {
                                    palette(ui).mint
                                } else {
                                    palette(ui).text
                                },
                            );
                            if active {
                                block(
                                    ui.painter(),
                                    row.right_center() - vec2(12., 3.),
                                    6.,
                                    6.,
                                    palette(ui).mint,
                                );
                            }
                            rule(ui, row.left_bottom() - vec2(0., 1.), row.width());
                            if tapped {
                                if !active || view["loading"] == true || view["unavailable"] == true
                                {
                                    choice = Some(PickerAction::Open(id.to_owned()));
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

fn copy_message(ui: &Ui, rect: Rect, text: &str, en: bool) {
    let label = tr(en, "复制消息", "Copy message");
    let (tap, press) = hit(ui, rect, "copy-message", label, true);
    paint(ui, Art::Clipboard, rect.center(), 18., press);
    if tap {
        ui.ctx().copy_text(text.to_owned());
    }
}

fn request_text_selection(ui: &Ui, text: &str) {
    if !text.is_empty() {
        ui.ctx()
            .data_mut(|data| data.insert_temp(Id::new("mobile-text-selection"), text.to_owned()));
    }
}

pub(super) fn message(
    ui: &mut Ui,
    en: bool,
    item: &V,
    fork: bool,
    reply: &mut ReplyDraft<'_>,
    player: Option<(&mut capture::Capture, &DraftKey)>,
) -> bool {
    if transcript::notice(ui, item, en) {
        return false;
    }
    let mut tapped = false;
    let user = item["user"] == true;
    let text = txt(&item["text"]);
    if user {
        if let Some((capture, key)) = player {
            if let Some(name) =
                transcript::files_with_player(ui, item, en, |name| capture.replay_state(key, name))
            {
                capture.replay(key, &name);
                ui.ctx().request_repaint();
            }
        } else {
            transcript::files(ui, item, en);
        }
        if !array(&item["files"]).is_empty() {
            ui.add_space(7.);
        }
    }
    if text.is_empty() {
        return false;
    }
    if user {
        if item["truncated"] == true {
            transcript::partial(ui, en);
        }
        let w = ui.available_width();
        let galley = ui.painter().layout(
            text.to_owned(),
            FontId::proportional(16.),
            palette(ui).text,
            (w * 0.85 - 25.).min(w - 66.).max(1.),
        );
        let r = space(ui, galley.size().y + 22.);
        if ui.is_rect_visible(r) {
            let bubble = r.with_min_x(r.right() - galley.size().x - 24.);
            copy_message(
                ui,
                Rect::from_center_size(bubble.left_bottom() + vec2(-20., -20.), vec2(38., 38.)),
                text,
                en,
            );
            if ui
                .interact(bubble, ui.id().with("hold-user"), Sense::click())
                .long_touched()
            {
                request_text_selection(ui, text);
            }
            surface(
                ui.painter(),
                bubble,
                if ui.visuals().dark_mode {
                    Color32::from_rgb(14, 36, 28)
                } else {
                    Color32::from_rgb(222, 245, 236)
                },
                Stroke::new(
                    1_f32,
                    if ui.visuals().dark_mode {
                        Color32::from_rgb(35, 107, 78)
                    } else {
                        Color32::from_rgb(122, 199, 167)
                    },
                ),
            );
            let origin = bubble.left_top() + vec2(12., 11.);
            transcript::plain_links(
                ui,
                &galley,
                origin,
                ui.next_auto_id().with("bubble"),
                |r, label, url| crate::hyperlink::handle(r, url, label, en, true),
            );
            ui.painter().galley(origin, galley, palette(ui).text);
        }
    } else {
        let header = space(ui, 32.);
        let copy = header.right_center() - vec2(if fork { 65. } else { 21. }, 0.);
        copy_message(ui, Rect::from_center_size(copy, vec2(40., 38.)), text, en);
        let top = ui.cursor().top();
        // Register first so links, code actions and question buttons keep priority.
        let prior = ui.id().with("reply-region");
        let height = ui.ctx().data(|d| d.get_temp::<f32>(prior)).unwrap_or(0.);
        let region = header.with_max_y(top + height).with_min_y(top);
        if ui
            .interact(region, ui.id().with("hold-reply"), Sense::click())
            .long_touched()
        {
            request_text_selection(ui, text);
        }
        if fork {
            let action =
                Rect::from_center_size(header.right_center() - vec2(22., 0.), vec2(44., 40.));
            let (tap, press) = hit(
                ui,
                action,
                "fork-turn",
                tr(en, "从本轮结束处分支", "Fork after this turn"),
                true,
            );
            tapped = tap;
            paint(ui, Art::Fork, action.center(), 19., press);
        }
        rule(
            ui,
            header.left_center() + vec2(105., 0.),
            (header.width() - if fork { 193. } else { 151. }).max(0.),
        );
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
            "codex.rs",
            14.,
            palette(ui).text,
        );
        ui.add_space(5.);
        if item["truncated"] == true
            || !item["kind"].is_null()
            || !reply.show(
                ui,
                (
                    txt(&item["questionId"]),
                    txt(&item["turnId"]),
                    item["questionId"].is_null().then(|| ui.id()),
                ),
                text,
                &item["questions"],
                en,
                true,
            )
        {
            transcript::reply(ui, item, en, true);
        }
        let height = ui.cursor().top() - top;
        ui.ctx().data_mut(|d| d.insert_temp(prior, height));
    }
    ui.add_space(if en { 19. } else { 17. });
    tapped
}

fn text_selection_dialog(link: &mut Link, ctx: &Context, en: bool) {
    if link.selection.is_none()
        && let Some(text) =
            ctx.data_mut(|data| data.remove_temp::<String>(Id::new("mobile-text-selection")))
    {
        link.selection = Some(text);
    }
    let Some(text) = link.selection.as_ref() else {
        return;
    };
    let safe = ctx.available_rect().shrink(16.0);
    let mut copy: Option<String> = None;
    let mut close = false;
    Modal::new(Id::new("mobile-text-selection-dialog"))
        .backdrop_color(Color32::from_black_alpha(185))
        .frame(Frame::NONE)
        .show(ctx, |ui| {
            ui.set_width((safe.width() - 16.0).clamp(240.0, 560.0));
            panel_group(ui, |ui| {
                section(ui, tr(en, "选择文本", "Select text"));
                ui.add_space(6.0);
                let mut view = text.as_str();
                let output = TextEdit::multiline(&mut view)
                    .desired_rows(9)
                    .desired_width(ui.available_width())
                    .show(ui);
                let selected = output
                    .cursor_range
                    .map(|range| range.as_sorted_char_range())
                    .filter(|range| range.start < range.end)
                    .map(|range| {
                        text.chars()
                            .skip(range.start)
                            .take(range.end - range.start)
                            .collect::<String>()
                    });
                let has_selection = selected.is_some();
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    let label = if has_selection {
                        tr(en, "复制选中内容", "Copy selection")
                    } else {
                        tr(en, "复制全部", "Copy all")
                    };
                    if ui.button(label).clicked() {
                        copy = Some(selected.unwrap_or_else(|| text.clone()));
                    }
                    if ui.button(tr(en, "关闭", "Close")).clicked() {
                        close = true;
                    }
                });
            });
        });
    if let Some(value) = copy {
        ctx.copy_text(value);
        link.selection = None;
    } else if close {
        link.selection = None;
    }
}

impl Link {
    pub(super) fn remote(&mut self, ui: &mut Ui, en: bool) {
        let l = |a, b| tr(en, a, b);
        let ctx = ui.ctx().clone();
        let r = ui.available_rect_before_wrap();
        if self
            .deleting
            .as_ref()
            .is_some_and(|(_, _, start)| start.elapsed() > Duration::from_secs(25))
        {
            self.deleting = None;
            self.error(tr(
                en,
                "删除未确认，请刷新列表",
                "Deletion unconfirmed. Refresh the list.",
            ));
        }
        let short = r.height() < 400.;
        // A replacement window starts with an empty roster and a read-only
        // subscription. The first actual roster, including an empty device
        // list, must still invalidate any revoked destination immediately.
        let validating = self.data.is_null() && self.view.is_null() && self.sync_wait.is_some();
        let Some(peer) = array(&self.data["devices"])
            .iter()
            .find(|d| d["id"] == self.target && d["connected"] == true && d["online"] == true)
            .or_else(|| validating.then_some(&V::Null))
            .cloned()
        else {
            dismiss(&ctx);
            self.watch(&ctx, "");
            ctx.request_repaint();
            return;
        };
        if !self.pending_here() {
            self.mobile_echo = None;
        }
        self.confirmed_echoes.retain(|item| {
            let left = Duration::from_secs(32).saturating_sub(item.started.elapsed());
            if !left.is_zero() {
                ctx.request_repaint_after(left);
            }
            !left.is_zero()
        });
        let loaded = self.view.is_object();
        let phone = self.view["mobile"] == true;
        let can_control = self.online && loaded && peer["level"] == 2;
        let loading = self.view["loading"] == true;
        let unavailable = self.view["unavailable"] == true;
        let control = can_control && !loading && !unavailable;
        let busy = self.online && self.view["busy"] == true;
        let independent = self.view["independent"] == true;
        let uploading = self.upload_percent();
        let waiting =
            self.delivery_id().is_some() || self.text_receipt.is_some() || self.branch.is_some();
        let binding = self.binding_pin();
        let awaiting = l("等待电脑接收", "Waiting for PC");
        // Preserve navigation and composer geometry while a single request
        // is in flight. Disable the controls without shifting the transcript.
        let navigation = can_control && !phone && independent;
        let switch = navigation && uploading.is_none() && self.branch.is_none();
        let show_fork = switch
            && self.can_fork()
            && !waiting
            && (!self.capture.active() || self.capture.ready());
        let temp_slot = navigation && self.view["temporarySupported"] == true;
        let fork_slot = show_fork || navigation && self.view["forkSupported"] == true;
        let uploads = control && !phone && self.view["uploads"] == true;
        // A permission change must never leave the microphone running behind
        // a read-only, loading or disconnected screen.
        let pending_sync = (!self.online || loading)
            && peer["level"] == 2
            && !phone
            && !unavailable
            && self
                .destination
                .as_ref()
                .is_some_and(|key| key.device == self.target && key.thread == self.pin)
            && self.capture.can_wait_for_sync();
        if !uploads && self.capture.active() && !pending_sync {
            self.capture.clear();
        }
        if self.capture.take_released_note() {
            if uploads && !binding && !waiting && uploading.is_none() && self.send_pending.is_none()
            {
                let name = self.capture.display_name().map(str::to_owned);
                self.send_file(&ctx, en, self.primary_send());
                if self.pending_here() {
                    self.show_echo(name);
                }
            }
            if self.capture.recorded() {
                self.capture.clear();
                self.error(l(
                    "当前无法发送语音，请检查连接。",
                    "Cannot send voice. Check the connection.",
                ));
            }
        }
        let voice = uploads && self.capture.voice && !binding && !waiting && uploading.is_none();
        let card_h = if uploads && !voice && self.capture.active() && r.height() >= 142. {
            64.
        } else {
            0.
        };
        let toggle = uploads && !binding && (!self.capture.active() || voice);
        let attach_w = if uploads { 46. } else { 0. } + if toggle { 46. } else { 0. };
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
        let progress_id = ui.id().with(("queued", txt(&self.view["thread"])));
        let mut receipt = palette(ui).sub;
        if self.queued {
            let start = ctx.data_mut(|d| *d.get_temp_mut_or_insert_with(progress_id, Instant::now));
            if let Some(left) = Duration::from_millis(2500).checked_sub(start.elapsed()) {
                let fade = Duration::from_secs_f32(ui.style().animation_time);
                if left > fade || fade.is_zero() {
                    ctx.request_repaint_after(left.saturating_sub(fade));
                } else {
                    receipt = palette(ui)
                        .sub
                        .gamma_multiply(left.as_secs_f32() / fade.as_secs_f32());
                    ctx.request_repaint();
                }
            } else {
                self.queued = false;
            }
        } else {
            ctx.data_mut(|d| d.remove::<Instant>(progress_id));
        }
        if !compact {
            let back = head.with_max_x(head.left() + 44.);
            let shared = !validating && peer["user"] != self.session["user"];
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
            arrow(ui, back.center() - vec2(3., 9.), -Vec2::X, palette(ui).mint);
            center(
                ui,
                back.translate(vec2(-3., 11.)),
                back_label,
                11.5,
                palette(ui).mint,
            );
            let title = match txt(&self.view["title"]) {
                _ if validating => l("会话", "Conversation"),
                _ if !loaded || phone => txt(&peer["label"]),
                "" if loading || unavailable => array(&self.view["threads"])
                    .iter()
                    .find(|t| t["id"] == self.pin)
                    .map(|t| display_title(txt(&t["title"]), en, false))
                    .unwrap_or(l("会话", "Conversation")),
                raw => display_title(raw, en, false),
            };
            let label = if self.branch.is_some() {
                l("创建分支…", "Forking…").to_owned()
            } else if binding && self.online {
                self.wait_title(en).to_owned()
            } else if let Some(pending) = &self.text_receipt {
                pending.label(en).to_owned()
            } else if waiting {
                awaiting.to_owned()
            } else if uploading.is_some() {
                l("上传中 · 取消后可切换会话", "Cancel upload to switch chats").to_owned()
            } else if self.pending_here() {
                l("发送中…", "Sending…").to_owned()
            } else if self.queued {
                l("已提交至设备队列", "Added to device queue").to_owned()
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
            } else if self.codex_unsigned() && !phone {
                l(
                    "主机未登录 Codex · 请切换路由",
                    "Host unsigned · switch route",
                )
                .to_owned()
            } else {
                format!(
                    "{}  ·  {}",
                    match current_folder(&self.view) {
                        "" => txt(&peer["label"]),
                        folder => folder,
                    },
                    match options::model_label(txt(&self.view["model"])) {
                        "" => "Codex",
                        model => model,
                    }
                )
            };
            let short = r.height() - head.height() - card_h
                < options::STATS_HEIGHT
                    + if busy || self.view["approval"].is_string() {
                        180.
                    } else {
                        141.
                    };
            let label = if short
                && loaded
                && !phone
                && !loading
                && !unavailable
                && !waiting
                && !binding
                && self.view["stats"]["usage"].as_u64().is_some_and(|n| n > 0)
            {
                let count = Tokens {
                    used: self.view["stats"]["usage"].as_u64().unwrap_or_default(),
                    window: self.view["stats"]["window"].as_u64().unwrap_or_default(),
                };
                format!("{} · {label}", count.pair(true))
            } else {
                label
            };
            let title_rect = head.with_min_x(back.right()).with_max_x(
                head.right()
                    - if temp_slot { 48. } else { 0. }
                    - if fork_slot {
                        97.
                    } else if navigation {
                        49.
                    } else {
                        0.
                    },
            );
            line(
                ui,
                title_rect.left_center() - vec2(0., 10.),
                title_rect.width() - if navigation { 20. } else { 1. },
                title,
                17.,
                palette(ui).text,
            );
            line(
                ui,
                title_rect.left_center() + vec2(0., 12.),
                title_rect.width() - 4.,
                &label,
                12.5,
                if waiting { palette(ui).gold } else { receipt },
            );
            if navigation {
                arrow(
                    ui,
                    title_rect.right_center() - vec2(13., 9.),
                    Vec2::Y,
                    palette(ui).mint,
                );
                if hit(
                    ui,
                    title_rect,
                    "threads",
                    l("切换对话", "Switch conversation"),
                    switch,
                )
                .0
                {
                    show_picker(&ctx, &self.target, false);
                }
                let header_end = if temp_slot {
                    let button = head
                        .with_min_x(head.right() - 96.)
                        .with_max_x(head.right() - 48.);
                    if temporary_button(ui, button, en, switch) {
                        let pin = self.draft_pin().replacen("draft-", "draft-temp-", 1);
                        self.action(&ctx, "open", &pin);
                    }
                    head.with_max_x(button.left())
                } else {
                    head
                };
                if fork_slot {
                    let rect = header_end
                        .with_min_x(header_end.right() - 96.)
                        .with_max_x(header_end.right() - 48.);
                    let (tap, press) = hit(
                        ui,
                        rect,
                        "fork",
                        l("分支对话", "Fork conversation"),
                        show_fork,
                    );
                    if self.branch.is_some() {
                        dots(ui, rect.center() - vec2(0., 8.), palette(ui).gold);
                    } else {
                        paint(ui, Art::Fork, rect.center() - vec2(0., 8.), 21., press);
                    }
                    center(
                        ui,
                        rect.translate(vec2(0., 14.)),
                        l("分支", "Fork"),
                        11.5,
                        if show_fork {
                            palette(ui).mint
                        } else {
                            palette(ui).sub
                        },
                    );
                    if tap {
                        self.request_fork(&ctx, None);
                    }
                }
                let new = head.with_min_x(head.right() - 48.);
                let (tap, press) = hit(ui, new, "new", l("新对话", "New conversation"), switch);
                paint(ui, Art::Write, new.center() - vec2(0., 8.), 21., press);
                center(
                    ui,
                    new.translate(vec2(0., 14.)),
                    l("新建", "New"),
                    11.5,
                    palette(ui).mint,
                );
                if tap {
                    if self.composing() {
                        self.commit_edit(None);
                    }
                    if array(&self.view["projects"]).is_empty() {
                        self.action(&ctx, "new", "");
                    } else {
                        show_picker(&ctx, &self.target, true);
                    }
                }
            }
            rule(ui, head.left_bottom(), head.width());
        }
        let available = r.height() - head.height() - card_h;
        let approval = control && !binding && !phone && self.view["approval"].is_string();
        let prompt = control
            && !binding
            && !phone
            && self.view["messageAckSupported"] == true
            && self.supports_send(SendMode::Steer)
            && questions::pending(&self.view).is_some();
        let progress = (approval || busy && !prompt)
            && !loading
            && !unavailable
            && !phone
            && available >= 134.;
        let tools = control
            && navigation
            && self.view["prefs"].is_object()
            && available >= if progress { 166. } else { 134. };
        let stats = self.view["stats"].is_object()
            && !phone
            && !loading
            && !unavailable
            && available >= options::STATS_HEIGHT + if progress { 180. } else { 141. };
        let settings_h = if tools { 46. } else { 0. };
        let stats_h = if stats { options::STATS_HEIGHT } else { 0. };
        let stats_gap = if stats { 4. } else { 0. };
        let reserved = settings_h + stats_h + stats_gap + if progress { 49. } else { 0. };
        let padding = 13.;
        // A busy turn accepts an immediate, turn-bound follow-up. Never
        // silently turn a tap on Send into an item for a future turn.
        let primary = if self.supports_send(SendMode::Steer) {
            SendMode::Steer
        } else {
            SendMode::Send
        };
        let buttons_width = if voice && !busy { 0. } else { 64. };
        let can_send = control
            && !waiting
            && !binding
            && self.supports_send(primary)
            && self.send_pending.is_none()
            && if self.capture.active() {
                uploads && card_h > 0. && self.capture.ready()
            } else {
                !self.inputs[5].trim().is_empty()
            };
        let echo = self.pending_here();
        let hide_sent = echo
            && self
                .text_receipt
                .as_ref()
                .is_none_or(|p| p.choice.is_none())
            && self
                .send_pending
                .as_ref()
                .is_some_and(|(_, text)| *text == self.inputs[5])
            && !self.composing();
        let draft = if control && (voice || hide_sent) {
            50.
        } else if control {
            self.composer_height(
                ui,
                (split(r, buttons_width)[0].width()
                    - attach_w
                    - if r.width() >= 295. { 12. } else { 6. })
                .max(1.),
                available - reserved - padding - 20.,
            )
        } else {
            0.
        };
        let foot = if control {
            draft + padding
        } else if !self.online {
            48.
        } else {
            33.
        };
        let stats_rect = r.with_min_y(r.bottom() - stats_h);
        // Keep the cut corners inside the page clip, including on narrow phones.
        let inner = r.shrink2(vec2(if r.width() >= 295. { 6. } else { 3. }, 0.));
        let toolbar = inner
            .with_min_y(stats_rect.top() - stats_gap - settings_h)
            .with_max_y(stats_rect.top() - stats_gap);
        let bottom = inner
            .with_min_y(toolbar.top() - foot)
            .with_max_y(toolbar.top());
        let card = inner
            .with_min_y(bottom.top() - card_h)
            .with_max_y(bottom.top());
        let mut middle = r.with_min_y(head.bottom() + 1.).with_max_y(card.top() - 5.);
        if control {
            let tone = self
                .composer_color(ui.visuals().dark_mode)
                .unwrap_or(palette(ui).mint);
            let frame = r
                .with_min_y(card.top())
                .with_max_y(toolbar.bottom())
                .shrink2(vec2(0.75, 0.75));
            surface(
                ui.painter(),
                frame,
                if ui.visuals().dark_mode {
                    Color32::from_rgb(15, 19, 25)
                } else {
                    Color32::WHITE
                },
                Stroke::new(1_f32, tone.gamma_multiply(0.9)),
            );
            if tools {
                let bar_fill = Rect::from_min_max(
                    pos2(frame.left() + 1., toolbar.top()),
                    pos2(frame.right() - 1., frame.bottom() - 1.),
                );
                ui.painter().rect_filled(
                    bar_fill,
                    0,
                    (if ui.visuals().dark_mode {
                        Color32::from_rgb(20, 25, 34)
                    } else {
                        Color32::from_rgb(238, 242, 248)
                    })
                    .lerp_to_gamma(tone, 0.04),
                );
                rule(
                    ui,
                    pos2(frame.left() + 1., toolbar.top()),
                    (frame.width() - 2.).max(0.),
                );
            }
        }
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
                let end = info.right();
                let count = self.view["queuedCount"].as_u64().unwrap_or_default();
                let phase = txt(&self.view["stats"]["phase"]);
                let (status, color) = if count > 0 {
                    (
                        format!("{} {count}", l("排队中", "Queued")),
                        palette(ui).gold,
                    )
                } else if control && !self.inputs[5].trim().is_empty() && primary == SendMode::Send
                {
                    (
                        l("任务结束后可发送", "Send when done").to_owned(),
                        palette(ui).gold,
                    )
                } else {
                    let label = match phase_label(phase, en) {
                        "" => l("思考中", "Thinking"),
                        text => text,
                    };
                    let color = match phase {
                        "" | "Thinking" | "Waiting" | "Writing" | "Answer" => palette(ui).mint,
                        "Stopping" => palette(ui).rose,
                        _ => palette(ui).gold,
                    };
                    (label.to_owned(), color)
                };
                dots(ui, info.left_center() + vec2(15., 1.), color);
                line(
                    ui,
                    info.left_center() + vec2(34., 0.),
                    (end - info.left() - 39.).max(1.),
                    &status,
                    14.,
                    color,
                );
            }
        }
        let (pinned, answer) = if prompt {
            pinned(
                ui,
                self,
                &mut middle,
                en,
                !waiting && !voice && self.send_pending.is_none() && uploading.is_none(),
            )
        } else {
            (None, None)
        };
        let key = (&self.target, txt(&self.view["thread"]));
        let mut list = area(ui, middle, ("history", key));
        let mut from_turn = None;
        let mut picked = None;
        let transcript = ScrollArea::vertical()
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
                            if self.online {
                                palette(ui).mint
                            } else {
                                palette(ui).gold
                            },
                        );
                        center(
                            ui,
                            row.translate(vec2(0., 11.)),
                            self.wait_title(en),
                            15.,
                            palette(ui).text,
                        );
                    } else {
                        body(ui, self.wait_title(en), 16., palette(ui).text);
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
                            show_picker(&ctx, &self.target, false);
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
                if rows.is_empty() && !approval && !echo && self.confirmed_echoes.is_empty() {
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
                let mut reply =
                    if control && !waiting && !binding && !voice && self.send_pending.is_none() {
                        ReplyDraft::new(
                            (
                                "link-mobile",
                                &self.target,
                                &self.pin,
                                txt(&self.view["thread"]),
                            ),
                            &self.inputs[5],
                        )
                    } else {
                        ReplyDraft::default()
                    };
                from_turn = self.messages.paint(
                    ui,
                    rows,
                    en,
                    (show_fork, &mut reply, pinned),
                    self.destination
                        .as_ref()
                        .filter(|_| control)
                        .map(|key| (&mut self.capture, key)),
                    None,
                );
                picked = reply.picked;
                for (local, accepted) in self
                    .confirmed_echoes
                    .iter()
                    .map(|e| (e, true))
                    .chain(self.mobile_echo.iter().filter(|_| echo).map(|e| (e, false)))
                {
                    if accepted || !local.seen(rows) {
                        let t = if ui.style().animation_time > 0. {
                            (local.started.elapsed().as_secs_f32() / 0.18).min(1.)
                        } else {
                            1.
                        };
                        let fade = 1. - (1. - t).powi(3);
                        if t < 1. {
                            ui.ctx().request_repaint();
                        }
                        ui.scope(|ui| {
                            ui.multiply_opacity(0.45 + 0.55 * fade);
                            ui.add_space((1. - fade) * 10.);
                            message(ui, en, &local.row, false, &mut ReplyDraft::default(), None);
                            ui.add_space((1. - fade) * 6.);
                            let line = space(ui, 17.);
                            center(
                                ui,
                                line.with_min_x(line.right() - 122.),
                                if accepted {
                                    l("电脑已接收", "Received")
                                } else {
                                    l("正在发送…", "Sending…")
                                },
                                12.,
                                palette(ui).sub,
                            );
                        });
                    }
                }
                if approval {
                    section(ui, l("需要审批", "Approval required"));
                    transcript::approval(ui, en, true, txt(&self.view["request"]));
                    ui.add_space(10.);
                }
            });
        latest::show(
            &list,
            &transcript,
            tr(en, "回到底部", "Jump to latest"),
            palette(ui).mint,
            true,
            0.,
        );
        text_selection_dialog(self, &ctx, en);
        if let Some(choice) = answer {
            self.submit_bound(
                &ctx,
                &choice.text,
                SendMode::Steer,
                Some((&choice.id, &choice.picks)),
            );
            if self.pending_here()
                && self
                    .text_receipt
                    .as_ref()
                    .is_some_and(|r| r.choice.is_some())
            {
                self.show_echo(None);
                latest::follow(&ctx, &transcript);
            }
        }
        if let Some(text) = picked {
            self.commit_edit(None);
            self.queued = false;
            self.inputs[5] = text;
        }
        if let Some(turn) = from_turn {
            self.request_fork(&ctx, Some(&turn));
        }
        if !self.online {
            let retry = bottom.with_min_x(bottom.right() - if en { 92. } else { 80. });
            if loaded && !loading && !unavailable {
                center(
                    ui,
                    bottom.with_max_x(retry.left() - 4.),
                    l("重连中 · 只读", "Reconnecting · Read only"),
                    13.,
                    palette(ui).gold,
                );
            }
            if action(
                ui,
                if loaded && !loading && !unavailable {
                    retry
                } else {
                    bottom
                },
                "wake-sync",
                l("立即重试", "Retry now"),
                Tone::Subtle,
                true,
            ) {
                self.refresh(&ctx);
            }
        }
        if !loaded {
            return;
        }
        if tools {
            let mut preferences = area(ui, toolbar.shrink2(vec2(0., 2.)), "preferences");
            if !switch || waiting {
                preferences.disable();
            }
            self.remote_preferences(&mut preferences, en);
        }
        if stats {
            let stats = stats_rect;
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
            if toggle {
                let toggle_rect = edit
                    .with_max_x(edit.left() + 43.)
                    .with_min_y(edit.bottom() - 50.);
                self.voice_toggle(ui, toggle_rect, en);
                edit.min.x += 46.;
            }
            if uploads {
                let attach = edit
                    .with_min_x(edit.right() - 43.)
                    .with_min_y(edit.bottom() - 50.);
                if waiting || binding {
                    dots(ui, attach.center(), palette(ui).gold);
                } else if let Some(percent) = uploading {
                    center(ui, attach, &format!("{percent}%"), 13., palette(ui).mint);
                } else {
                    self.attachment_button(ui, attach, en);
                }
                edit.max.x -= 46.;
            }
            let hint = if phone {
                l("给手机留言", "Send a note")
            } else {
                l("给 Codex 发消息", "Message Codex")
            };
            if voice {
                self.hold_voice(ui, edit, en);
            } else if hide_sent {
                let old = std::mem::take(&mut self.inputs[5]);
                self.composer(ui, edit, hint);
                if !self.composing() {
                    self.inputs[5] = old;
                }
            } else if self.capture.active() && !self.capture.ready() {
                // Keep Done and Cancel above the keyboard even on a very short
                // landscape display. Editing resumes as soon as the file is ready.
                let mut field = area(ui, edit, "preparing");
                field.disable();
                self.field(&mut field, 5, hint);
            } else {
                self.composer(ui, edit, hint);
            }
            if !voice || busy {
                let send = send.with_min_y(send.bottom() - 50.);
                let stop = busy
                    && !phone
                    && (voice
                        || hide_sent
                        || self.inputs[5].trim().is_empty() && !self.capture.ready());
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
                } else if stop {
                    let guarded = self
                        .last_mobile_send
                        .is_some_and(|start| recent_send(ui, start));
                    if compose_action(
                        ui,
                        send,
                        ("stop", &self.target, &self.pin, txt(&self.view["turn"])),
                        en,
                        true,
                        !binding && !guarded,
                    ) {
                        self.action(&ctx, "stop", "");
                    }
                } else if waiting || self.send_pending.is_some() && !self.pending_here() {
                    action(
                        ui,
                        send,
                        "await-send",
                        l("请稍候", "Wait"),
                        Tone::Subtle,
                        false,
                    );
                } else if compose_action(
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
                    en,
                    false,
                    can_send,
                ) {
                    let mode = primary;
                    let name = self.capture.display_name().map(str::to_owned);
                    if self.capture.ready() {
                        self.send_file(&ctx, en, mode);
                    } else {
                        self.send_message(&ctx, en, mode);
                    }
                    if self.pending_here() {
                        self.show_echo(name);
                        latest::follow(&ctx, &transcript);
                        ctx.request_repaint();
                    }
                    if self.send_pending.is_some() && self.composing() {
                        self.commit_edit(None);
                        ctx.request_repaint();
                    }
                }
            }
        } else if self.online && !loading && !unavailable {
            center(
                ui,
                bottom,
                if phone {
                    l("只看状态，不能留言", "Status only · Notes disabled")
                } else {
                    l(
                        "仅可查看，不能发送消息或审批",
                        "View only · No messages or approvals",
                    )
                },
                13.,
                palette(ui).sub,
            );
        }
        self.attachment_picker(
            ui,
            en,
            uploads && !binding && !waiting && self.send_pending.is_none(),
        );
        let picking = ctx.data(|d| d.get_temp::<Picker>(picker_id()));
        if let Some(picking) = picking {
            if switch
                && self.target == picking.target
                && (!picking.projects || !array(&self.view["projects"]).is_empty())
            {
                match picker(ui, en, self, picking.projects) {
                    Some(PickerAction::Open(id)) => self.action(&ctx, "open", &id),
                    Some(PickerAction::Delete(id)) => {
                        let mut body = self.envelope("delete", "");
                        body["action"]["targetId"] = json!(id);
                        if self.send(&ctx, body) {
                            self.deleting = Some((self.target.clone(), id, Instant::now()));
                        }
                    }
                    Some(PickerAction::Rewind) => self.request_rewind(&ctx),
                    Some(PickerAction::Update(cmd)) => self.remote_update(&ctx, cmd),
                    None => {}
                }
            } else {
                dismiss(&ctx);
            }
        }
    }
}

impl Link {
    fn show_echo(&mut self, name: Option<String>) {
        if let Some((_, text)) = &self.send_pending {
            let mut row = json!({"user":true,"text":text});
            if let Some(file) = &name {
                row["files"] = json!([file]);
            }
            let mut local = super::LocalEcho {
                row,
                file: name,
                previous: 0,
                started: Instant::now(),
            };
            local.previous = array(&self.view["rows"])
                .iter()
                .filter(|r| local.matches(r))
                .count()
                + self
                    .confirmed_echoes
                    .iter()
                    .filter(|e| local.matches(&e.row))
                    .count();
            self.last_mobile_send = Some(local.started);
            self.mobile_echo = Some(local);
        }
    }
}
