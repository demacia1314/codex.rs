use super::*;
use crate::chat::{Entry, FailureReason, Phase, TurnEnd};
use codex_link::questions;

mod activity;
mod approval;
mod children;
mod find;
mod heights;
mod metrics;
#[cfg(test)]
mod recovery_tests;
mod reference;
pub(super) use children::AgentPane;
pub(super) use find::Find;
pub(super) use heights::Heights;

// consume_key permits extra Alt and Shift modifiers. Draft commands must
// leave Shift+Enter for TextEdit and Shift+Tab for focus traversal.
pub(super) fn take_draft_key(input: &mut InputState, key: Key) -> bool {
    if input
        .events
        .iter()
        .any(|event| matches!(event, Event::Ime(_)))
    {
        return false;
    }
    let mut pressed = false;
    input.events.retain(|e| {
        if let Event::Key {
            key: k,
            pressed: true,
            repeat,
            modifiers,
            ..
        } = e
            && *k == key
            && modifiers.is_none()
        {
            pressed |= !repeat;
            return false;
        }
        true
    });
    pressed
}

fn elapsed_label(s: u64) -> String {
    let (major, unit, minor, subunit) = match s {
        0..60 => return format!("{s}s"),
        60..3600 => (s / 60, "m", s % 60, "s"),
        3600..86400 => (s / 3600, "h", s / 60 % 60, "m"),
        _ => (s / 86400, "d", s / 3600 % 24, "h"),
    };
    if minor == 0 {
        format!("{major}{unit}")
    } else {
        format!("{major}{unit} {minor:02}{subunit}")
    }
}

#[test]
fn compact_elapsed_time_rolls_over() {
    for (s, label) in [
        (0, "0s"),
        (59, "59s"),
        (60, "1m"),
        (770, "12m 50s"),
        (3600, "1h"),
        (3660, "1h 01m"),
        (86400, "1d"),
        (90000, "1d 01h"),
    ] {
        assert_eq!(elapsed_label(s), label);
    }
}

fn phase_badge(ui: &mut Ui, phase: Phase, age: u64) {
    let (label, art) = match phase {
        Phase::Preparing => (tr("准备会话", "Preparing chat"), Art::Prompt),
        Phase::Sending => (tr("正在发送", "Sending"), Art::Prompt),
        Phase::Waiting | Phase::Thinking => (tr("思考中", "Thinking"), Art::Prompt),
        Phase::Answer => (tr("等待你回复", "Waiting for your reply"), Art::Prompt),
        Phase::Writing => (tr("正在回复", "Writing"), Art::Prompt),
        Phase::Tool => (tr("正在使用工具", "Using tools"), Art::Terminal),
        Phase::Approval => (tr("等待确认", "Needs input"), Art::Shield),
        Phase::Retry => (tr("正在重试", "Retrying"), Art::Network),
        Phase::Stopping => (tr("正在停止", "Stopping"), Art::Clock),
    };
    let tint = super::shell::phase_color(ui, phase);
    let (r, _) = ui.allocate_exact_size(Vec2::splat(26.), Sense::hover());
    let motion = ui.style().animation_time > 0. && ui.is_rect_visible(r);
    let t = if motion {
        ui.ctx().request_repaint_after(Duration::from_millis(24));
        ui.input(|i| (i.time % 60.) as f32) * 5.
    } else {
        0.
    };
    pixel::paint(
        ui,
        art,
        r.center(),
        26.,
        if motion { 0.55 * t.sin() } else { 0. },
    );
    ui.label(RichText::new(label).size(14.).strong().color(tint));
    let (dots, _) = ui.allocate_exact_size(vec2(25., 20.), Sense::hover());
    for i in 0..3 {
        let a = if motion {
            (t - i as f32 * 0.92).sin()
        } else {
            0.
        };
        ui.painter().rect_filled(
            Rect::from_center_size(
                dots.center() + vec2((i as f32 - 1.) * 7., -2. * a),
                Vec2::splat(4.),
            ),
            0,
            tint.gamma_multiply(0.7 + 0.3 * a),
        );
    }
    if age >= 20
        && !matches!(phase, Phase::Approval | Phase::Answer | Phase::Stopping)
        && ui.available_width() > 150.
    {
        ui.small(if crate::i18n::english() {
            format!("No new events for {}", elapsed_label(age))
        } else {
            format!("已 {} 无新事件", elapsed_label(age))
        });
    }
}

pub(super) fn turn_title(end: TurnEnd) -> &'static str {
    match end {
        TurnEnd::Interrupted => tr("本轮已中断", "Turn interrupted"),
        TurnEnd::Failed => tr("本轮执行失败", "Turn failed"),
        TurnEnd::MissingReply => tr(
            "本轮已结束，未收到最终回复",
            "Turn ended without a final reply",
        ),
    }
}

fn turn_end(ui: &mut Ui, entry: &Entry, end: TurnEnd) {
    let title = turn_title(end);
    let tone = if end == TurnEnd::Failed {
        ui.visuals().error_fg_color
    } else {
        ui.visuals().warn_fg_color
    };
    ui.add_space(5.);
    crate::widgets::card(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::splat(22.), Sense::hover());
            let center = r.center().round();
            if end == TurnEnd::Failed {
                for x in -2..=2 {
                    for y in [x, -x] {
                        ui.painter().rect_filled(
                            Rect::from_center_size(
                                center + vec2(x as f32 * 3., y as f32 * 3.),
                                Vec2::splat(3.),
                            ),
                            0,
                            tone,
                        );
                    }
                }
            } else if end == TurnEnd::MissingReply {
                for (offset, height) in [(-3., 10.), (6., 4.)] {
                    ui.painter().rect_filled(
                        Rect::from_center_size(center + vec2(0., offset), vec2(4., height)),
                        0,
                        tone,
                    );
                }
            } else {
                for dx in [-4., 4.] {
                    ui.painter().rect_filled(
                        Rect::from_center_size(center + vec2(dx, 0.), vec2(4., 14.)),
                        0,
                        tone,
                    );
                }
            }
            ui.label(RichText::new(title).size(15.).strong().color(tone));
            if end == TurnEnd::Failed
                && let Some(reason) = entry.failure
            {
                ui.label(
                    RichText::new(format!("[{}]", reason.code()))
                        .monospace()
                        .size(12.5)
                        .color(tone),
                );
            }
            if let Some(seconds) = entry.elapsed {
                ui.label(
                    RichText::new(elapsed_label(seconds))
                        .monospace()
                        .size(13.)
                        .color(muted(ui)),
                );
            }
        });
        if !entry.label.is_empty() {
            let text = short(&entry.label, 240);
            ui.add(
                Label::new(RichText::new(&text).size(14.))
                    .wrap()
                    .selectable(true),
            );
            if text.len() < entry.label.len() {
                ui.collapsing(tr("完整详情", "Full details"), |ui| {
                    ui.add(Label::new(&entry.label).wrap().selectable(true));
                });
            }
        }
        if end == TurnEnd::Failed
            && let Some(hint) = match entry.failure {
                Some(FailureReason::Auth) => Some(tr(
                    "提示：请检查 ChatGPT 账号登录状态或供应商密钥，或切换到已配置的服务商模型后重试。",
                    "Tip: Check your ChatGPT sign-in or provider API key, or switch to a configured provider model and retry.",
                )),
                Some(FailureReason::Link) => Some(tr(
                    "提示：请检查网络连接和「通用」中的代理设置后重试。",
                    "Tip: Check your network connection and proxy route in General, then retry.",
                )),
                _ => None,
            }
        {
            ui.add_space(3.);
            ui.add(Label::new(RichText::new(hint).size(13.).color(muted(ui))).wrap());
        }
    });
}

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
enum ComposerAction {
    Send,
    Steer,
    Stop,
}

// A pointer release must still target the same action, chat and turn as
// its press. These controls share a position while the engine changes state.
fn composer_action(ui: &mut Ui, chat: &Chat, action: ComposerAction) -> Response {
    let (enabled, tip) = match action {
        ComposerAction::Send => (
            chat.ready && !chat.busy && chat.has_input(),
            crate::i18n::text("发送"),
        ),
        ComposerAction::Steer => (
            chat.busy && !chat.turn.is_empty() && !chat.stopping() && chat.has_input(),
            tr("追加指令", "Steer turn"),
        ),
        ComposerAction::Stop => (
            chat.busy && !chat.turn.is_empty() && !chat.stopping(),
            crate::i18n::text("停止"),
        ),
    };
    let id = Id::new((
        "composer-action",
        action,
        &chat.active.id,
        &chat.active.cwd,
        &chat.turn,
        chat.since,
        enabled,
    ));
    let (_, space) = ui.allocate_space(Vec2::splat(28.));
    let rect = Rect::from_center_size(space.center(), Vec2::splat(28.));
    let response = ui.interact(
        rect,
        id,
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, tip));
    let amount = ease(
        ui.ctx()
            .animate_bool(id.with("hover"), response.hovered() && enabled),
    );
    let pressed = ui.ctx().animate_bool_with_time(
        id.with("press"),
        response.is_pointer_button_down_on(),
        ui.style().animation_time * 0.35,
    );
    let stop = action == ComposerAction::Stop;
    let tone = if !enabled {
        muted(ui)
    } else if stop {
        ui.visuals().error_fg_color
    } else {
        accent(ui)
    };
    let steer = action == ComposerAction::Steer;
    crate::widgets::panel(
        ui.painter(),
        rect.shrink(pressed.round()),
        tone.gamma_multiply(if steer {
            0.1 + amount * 0.11
        } else if enabled {
            1.
        } else {
            0.45
        }),
        Stroke::new(
            1_f32,
            tone.gamma_multiply(if response.has_focus() { 1. } else { amount }),
        ),
    );
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        char::from(if stop { Icon::Square } else { Icon::ArrowUp }),
        FontId::new(17., FontFamily::Name("icons".into())),
        if steer { tone } else { ui.visuals().panel_fill },
    );
    if enabled {
        response
            .on_hover_text(tip)
            .on_hover_cursor(CursorIcon::PointingHand)
    } else {
        response
    }
}

fn continuation_button(ui: &mut Ui, chat: &Chat) -> Option<Response> {
    if !chat.can_continue() {
        return None;
    }
    let last = chat.entries.last()?;
    Some(
        ui.push_id(("continue", &chat.active.id, &last.turn_id), |ui| {
            ui.pixel_button(tr("继续", "Continue"))
        })
        .inner,
    )
}

fn draft_limits(
    available: f32,
    line: f32,
    rows: u8,
    expanded: bool,
    in_thread: bool,
) -> (usize, f32) {
    let budget = (available - if in_thread { 205.0 } else { 257.0 }).max(line * 2.0 + 12.0);
    let fraction = if expanded { 0.65 } else { 0.40 };
    let height = (available * fraction).min(budget).max(line * 2.0 + 12.0);
    let limit = ((height - 12.0) / line).floor().max(2.0) as usize;
    // The initial number of rows is a floor. Grow with visual lines (including
    // wrapping), then let the inner scroll view handle a longer draft.
    let limit = if expanded {
        limit
    } else {
        limit.min(usize::from(rows).max(6))
    };
    let minimum = if expanded {
        limit
    } else {
        usize::from(rows).min(limit)
    };
    (minimum, limit as f32 * line)
}

fn centered(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    centered_clear_of_dock(ui, 0., content);
}

fn centered_clear_of_dock(ui: &mut Ui, clearance: f32, content: impl FnOnce(&mut Ui)) {
    let margin =
        ((ui.available_width() - 860.0) / 2.0).max((ui.available_width() * 0.064).min(58.0));
    ui.horizontal_top(|ui| {
        ui.add_space(margin - 6.0);
        ui.allocate_ui_with_layout(
            vec2(ui.available_width() - margin.max(clearance), 0.0),
            Layout::top_down(Align::Min),
            content,
        );
    });
}

// The centered layout allocates zero initial height. A vertical ScrollArea
// there otherwise falls back to its minimum (one option), regardless of the
// free space above the composer. Bound it by the actual remaining transcript.
fn question_panel(
    ctx: &Context,
    name: &'static str,
    controls: f32,
    draw: impl FnOnce(&mut Ui, f32),
) {
    let remaining = ctx.available_rect().height();
    let limit = (remaining * 0.60)
        .clamp(120., 310.)
        .min((remaining - 66.).max(52.));
    let scroll = (limit - controls).max(38.);
    TopBottomPanel::bottom(name)
        .show_separator_line(false)
        .default_height(limit)
        .frame(Frame::NONE)
        .show(ctx, |ui| {
            let prior = ui.available_height();
            centered(ui, |ui| {
                ui.set_max_height(limit);
                draw(ui, scroll);
            });
            if (ui.min_rect().height() - prior).abs() > 1. {
                ctx.request_discard("fit pinned answers above the editor");
            }
        });
}

impl App {
    pub(super) fn rewind_dialog(&mut self, ctx: &Context) {
        let Some((thread, turn, len)) = &self.rewind else {
            return;
        };
        if self.chat.active.id != *thread || *len != self.chat.entries.len() {
            self.rewind = None;
            return;
        }
        let Some(start) = self.chat.entries.iter().position(|e| e.turn_id == *turn) else {
            self.rewind = None;
            return;
        };
        let tail = &self.chat.entries[start..];
        let count = tail.iter().filter(|e| e.user).count();
        let mut cancel = false;
        let mut confirm = false;
        let modal=crate::app::overlay(ctx,Id::new("rewind-thread")).show(ctx,|ui|{
            ui.set_width(406.);
            ui.horizontal(|ui|{
                ui.label(icon(Icon::Undo2,20.).color(ui.visuals().warn_fg_color));
                ui.heading(tr("从这轮撤回？","Rewind from this turn?"));
            });
            ui.separator();
            if let Some(msg)=tail.iter().find(|e|e.user) {
                ui.label(RichText::new(if msg.body.is_empty(){tr("附件","Attachment").to_owned()}else{short(&msg.body,84)}).strong());
            }
            ui.colored_label(ui.visuals().warn_fg_color,if crate::i18n::english(){
                format!("{count} user message(s) and all replies from this turn will leave the conversation.")
            }else{format!("将移除从本轮起的 {count} 条用户消息及其后的所有内容。")});
            ui.label(tr("原对话将归档。本轮消息回到输入框，保留当前权限。已修改的文件和执行过的命令不受影响。","The original goes to the archive. Restore this message to the composer and keep current permissions. Files and commands are unaffected."));
            if !self.chat.can_rewind() {
                ui.weak(tr("请等待任务和队列结束，再撤回普通对话。","Available for saved chats after tasks and queued messages finish."));
            }
            ui.add_space(8.);
            ui.horizontal(|ui|{
                cancel=ui.pixel_button(tr("取消","Cancel")).clicked();
                ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                    ui.add_enabled_ui(self.chat.can_rewind(),|ui|{
                        confirm=primary(ui,tr("撤回并继续","Rewind chat")).clicked();
                    });
                });
            });
        });
        if confirm {
            self.chat.rewind(turn);
        }
        if confirm || cancel || modal.should_close() {
            self.rewind = None;
        }
    }

    pub(super) fn permission_dialog(&mut self, ctx: &Context) {
        if !self.chat.confirm_full_access {
            return;
        }
        crate::app::overlay(ctx,Id::new("full-access-confirmation")).show(ctx, |ui| {
            ui.set_width(440.0);
            ui.heading(crate::i18n::text("启用完全访问？"));
            ui.add_space(10.0);
            ui.label(crate::i18n::text("代理将能够访问工作区之外的文件、执行命令和联网，并跳过操作审批。仅对可信项目启用。"));
            ui.add_space(8.0);
            if self.chat.active.cwd.is_empty() {
                ui.small(tr("请先选择工作区，才能记住权限。", "Choose a workspace to remember this permission."));
            } else {
                ui.label(&self.chat.active.cwd);
                ui.pixel_checkbox(&mut self.remember_full, tr("为此工作区记住完全访问，重启后仍生效", "Remember full access for this workspace after restart"));
            }
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                if ui.pixel_button(crate::i18n::text("取消")).clicked() { self.chat.confirm_full_access = false; }
                if primary(ui, crate::i18n::text("启用完全访问")).clicked() {
                    self.set_access(crate::engine::Access::Full, self.remember_full);
                }
            });
        });
        if ctx.input(|input| input.key_pressed(Key::Escape)) {
            self.chat.confirm_full_access = false;
        }
    }

    fn status_strip(&mut self, ctx: &Context) {
        let usage = !self.settings.hide_usage;
        let show_quota = usage && !self.chat.pool && self.chat.quota.active;
        if show_quota {
            self.chat.sync_quota(false, false);
        }
        let sample = usage.then(|| metrics::Sample::from_chat(&self.chat));
        TopBottomPanel::bottom("link-strip")
            .show_separator_line(false)
            .frame(Frame::NONE.inner_margin(Margin::symmetric(12, 5)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.;
                    let (width, open) =
                        metrics::show(ui, sample, show_quota.then_some(&self.chat.quota));
                    if open {
                        self.page = Page::Account;
                    }
                    self.friend_button(ui, width);
                });
            });
    }
    pub fn conversation(&mut self, ctx: &Context) {
        self.details(ctx);
        self.find_bar(ctx);
        // Keep the welcome block centered when the footer appears or wraps.
        let main_height = ctx.available_rect().height();
        self.status_strip(ctx);
        let available = ctx.available_rect().height();
        let empty =
            self.chat.active.id.is_empty() && self.chat.entries.is_empty() && !self.chat.busy;
        if !empty {
            TopBottomPanel::bottom("compose")
                .show_separator_line(false)
                .frame(Frame::NONE.inner_margin(Margin::symmetric(0, 10)))
                .show(ctx, |ui| centered(ui, |ui| self.composer(ui, available)));
        }
        if let Some(request) = self
            .chat
            .approvals
            .front()
            .filter(|r| r["method"] == "item/tool/requestUserInput")
            .cloned()
        {
            question_panel(ctx, "requested-answer", 40., |ui, height| {
                self.questions(ui, &request, height)
            });
        } else if let Some((index, entry)) = self.chat.quick_question()
            && let Some(qs) = entry.questions.as_deref()
        {
            let enabled = self.chat.link_can_follow_up() && !self.chat.sending_input();
            let identity = (&self.chat.active.id, &entry.turn_id, &entry.id);
            let mut picks = None;
            question_panel(ctx, "live-choices", 0., |ui, height| {
                ui.add_enabled_ui(enabled, |ui| {
                    ScrollArea::vertical()
                        .id_salt(("choice-scroll", identity))
                        .max_height(height)
                        .min_scrolled_height(38.)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            picks = questions::Choices::new(
                                false,
                                crate::i18n::english(),
                                height,
                                true,
                            )
                            .show(ui, identity, qs);
                        });
                });
            });
            if let Some(picks) = picks
                && self.chat.choose_answer(index, &picks)
            {
                self.find.after_send();
                ctx.request_repaint();
            }
        }
        // Anchor the floating controls to the visible transcript, never the
        // whole window. The composer, scrollbar and footer keep their width.
        let clearance = if empty { 0. } else { self.agent_dock(ctx) };
        CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
            if empty {
                // Center the heading and composer as one block. Exclude the
                // optional suggestion row so typing the first letter won't move it.
                let size_id = Id::new("new-conversation-height");
                let measured = ctx.data(|data| data.get_temp::<f32>(size_id));
                let height = measured.unwrap_or(326.);
                let offset = ((main_height - height) * 0.5)
                    .min(available - height - 6.)
                    .max(6.)
                    .round();
                ScrollArea::vertical().id_salt("start").show(ui, |ui| {
                    ui.add_space(offset);
                    centered(ui, |ui| {
                        let top = ui.next_widget_position().y;
                        ui.vertical_centered(|ui| {
                            if available < 340.0 {
                                return;
                            }
                            let _welcome = ui.label(
                                RichText::new(crate::i18n::text("今天想做点什么？"))
                                    .size(f32::from(self.settings.typography.interface) + 12.0)
                                    .strong(),
                            );
                            #[cfg(test)]
                            ui.ctx().data_mut(|data| {
                                data.insert_temp(
                                    Id::new("welcome-geometry"),
                                    _welcome.rect.height(),
                                )
                            });
                            let project = if self.chat.active.cwd.is_empty() {
                                crate::i18n::text("选择项目")
                            } else {
                                file_name(&self.chat.active.cwd)
                            };
                            let label = format!(
                                "{}  {}  {}",
                                char::from(Icon::FolderOpen),
                                short(project, 28),
                                char::from(Icon::ChevronDown)
                            );
                            let response = ui.add(
                                crate::widgets::Button::new(
                                    RichText::new(label)
                                        .size(f32::from(self.settings.typography.interface) + 1.)
                                        .color(muted(ui)),
                                )
                                .frame_when_inactive(false),
                            );
                            self.workspace_dropdown(ui, response, true);
                        });
                        if available >= 340.0 {
                            ui.add_space(20.0);
                        }
                        self.composer(ui, available);
                        let height = (ui.min_rect().bottom() - top).round();
                        if measured != Some(height) {
                            ctx.data_mut(|data| data.insert_temp(size_id, height));
                            if measured.is_none() {
                                ctx.request_discard("Measure the new conversation composer");
                            } else {
                                ctx.request_repaint();
                            }
                        }
                        #[cfg(test)]
                        ctx.data_mut(|data| {
                            data.insert_temp(Id::new("composer-center"), top + height * 0.5)
                        });
                        if self.expanded_draft
                            || available < 420.0
                            || !self.chat.draft.is_empty()
                            || !self.chat.images.is_empty()
                        {
                            return;
                        }
                        ui.add_space(10.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.add_space(((ui.available_width() - 550.0) / 2.0).max(0.0));
                            for (symbol, label, text) in [
                                (
                                    Icon::FileCode,
                                    crate::i18n::text("理解代码"),
                                    crate::i18n::text("请梳理这个项目的结构、关键入口和运行方式。"),
                                ),
                                (
                                    Icon::Hammer,
                                    crate::i18n::text("修复问题"),
                                    crate::i18n::text("请定位并修复这个问题："),
                                ),
                                (
                                    Icon::TestTube,
                                    crate::i18n::text("补测试"),
                                    crate::i18n::text("请为当前修改补充回归测试。"),
                                ),
                                (
                                    Icon::GitCompare,
                                    crate::i18n::text("查看改动"),
                                    crate::i18n::text(
                                        "请审查工作区尚未提交的改动，重点指出可能的回归。",
                                    ),
                                ),
                            ] {
                                if ui
                                    .add(
                                        crate::widgets::Button::new(
                                            RichText::new(format!(
                                                "{}  {label}",
                                                char::from(symbol)
                                            ))
                                            .color(muted(ui)),
                                        )
                                        .frame_when_inactive(false),
                                    )
                                    .clicked()
                                {
                                    self.chat.draft.push_str(text);
                                    self.focus_draft = true;
                                }
                            }
                        });
                    });
                });
                return;
            }
            let typography = &self.settings.typography;
            self.heights.set_key(Id::new((
                &self.chat.active.id,
                self.slash.raw,
                typography.interface,
                typography.chat,
                typography.code,
            )));
            // egui smooths one detent over several frames. Preserve the source
            // across those frames, but reset it as soon as a touchpad event arrives.
            let unit = ui.input(|i| {
                i.events.iter().rev().find_map(|e| match e {
                    Event::MouseWheel { unit, delta, .. } if delta.y != 0. => Some(*unit),
                    _ => None,
                })
            });
            let key = Id::new("chat-wheel-lines");
            let detent = ui.ctx().data_mut(|d| {
                if let Some(unit) = unit {
                    d.insert_temp(key, unit == MouseWheelUnit::Line);
                }
                d.get_temp::<bool>(key).unwrap_or(false)
            });
            let more = self.chat.pages.more();
            let inserted = self.chat.pages.inserted;
            let restore = self
                .heights
                .restore_page(&self.chat.entries, inserted, more);
            let following = self.find.following();
            let timeline = ScrollArea::vertical()
                .wheel_scroll_multiplier(vec2(1., if detent { 1.75 } else { 1. }))
                .id_salt(("conversation", &self.chat.active.id))
                .stick_to_bottom(following)
                .animated(false)
                .auto_shrink([false, false]);
            let timeline = if let Some(offset) = restore {
                timeline
                    .stick_to_bottom(false)
                    .vertical_scroll_offset(offset)
            } else {
                timeline
            };
            #[cfg(feature = "ui-smoke")]
            let timeline = if let Some(probe) = &self.scroll_probe {
                timeline
                    .stick_to_bottom(false)
                    .vertical_scroll_offset(probe.offset())
            } else if ui
                .data_mut(|d| d.remove_temp::<bool>(Id::new("preview-scroll")))
                .is_some()
            {
                timeline.stick_to_bottom(false).vertical_scroll_offset(15.)
            } else {
                timeline
            };
            let output = timeline.show(ui, |ui| {
                let start = ui.next_widget_position();
                centered_clear_of_dock(ui, clearance, |ui| {
                    ui.style_mut().text_styles.insert(
                        TextStyle::Body,
                        FontId::proportional(self.settings.typography.chat.into()),
                    );
                    let stage = self.chat.phase();
                    let writing = stage.is_some_and(|(p, _)| p == Phase::Writing)
                        && self.chat.entries.last().is_some_and(|e| {
                            !e.user
                                && e.label.is_empty()
                                && !e.body.is_empty()
                                && e.activity.is_none()
                        });
                    self.heights.writing = if writing {
                        stage.map(|(_, age)| age)
                    } else {
                        None
                    };
                    if more {
                        let busy = self.chat.pages.loading();
                        let label = if self.chat.pages.failed {
                            tr("读取失败，点击重试", "Retry earlier messages")
                        } else if busy {
                            tr("正在读取…", "Loading…")
                        } else {
                            tr("查看更早的消息", "Earlier messages")
                        };
                        let r = ui.allocate_ui_with_layout(
                            vec2(ui.available_width(), 32.),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                if busy {
                                    ui.add(Spinner::new().size(14.));
                                }
                                ui.add_enabled(
                                    !busy && self.chat.ready,
                                    crate::widgets::Button::new(
                                        RichText::new(label)
                                            .color(if self.chat.pages.failed {
                                                ui.visuals().warn_fg_color
                                            } else {
                                                accent(ui)
                                            })
                                            .size(13.),
                                    )
                                    .frame_when_inactive(false),
                                )
                                .clicked()
                            },
                        );
                        if r.inner {
                            self.chat.load_older();
                        }
                    }
                    let pinned_question = self.chat.quick_question().map(|(i, _)| i);
                    let action = transcript(
                        ui,
                        &mut self.chat.entries,
                        &mut self.cache,
                        self.slash.raw,
                        &self.find,
                        &mut self.heights,
                        (&mut self.chat.media, pinned_question),
                    );
                    if let Some((index, action)) = action {
                        if action == MessageAction::Fork {
                            let turn = self.chat.entries[index].turn_id.clone();
                            self.fork_current(Some(&turn));
                        } else if action == MessageAction::Rewind {
                            self.rewind = Some((
                                self.chat.active.id.clone(),
                                self.chat.entries[index].turn_id.clone(),
                                self.chat.entries.len(),
                            ));
                        } else {
                            let message = &self.chat.entries[index];
                            if !message.body.is_empty() {
                                append_to_draft(&mut self.chat.draft, &message.body);
                            }
                            if message.user && !message.media.is_empty() {
                                let paths = message
                                    .media
                                    .iter()
                                    .filter(|p| crate::media::local_path(p))
                                    .map(std::path::PathBuf::from)
                                    .collect();
                                self.add_files(paths);
                            }
                            self.focus_draft = true;
                        }
                        ui.ctx().request_repaint();
                    }
                    if let Some((phase, age)) = stage
                        && !writing
                        && phase != Phase::Answer
                    {
                        ui.add_space(8.);
                        ui.horizontal(|ui| {
                            phase_badge(ui, phase, age);
                        });
                    }
                    if continuation_button(ui, &self.chat).is_some_and(|button| button.clicked()) {
                        self.chat.send_continuation();
                        ui.ctx().request_repaint();
                    }
                    if !self.chat.retry_status.is_empty() {
                        ui.horizontal_wrapped(|ui| {
                            ui.spinner();
                            ui.colored_label(
                                ui.visuals().warn_fg_color,
                                tr("连接中断，正在重试", "Connection interrupted, retrying"),
                            );
                            ui.weak(short(&self.chat.retry_status, 130));
                        });
                    }
                    if !self.chat.diff.is_empty() {
                        let (files, added, removed) = self.chat.diff_stats;
                        ui.horizontal(|ui| {
                            let (rect, _) =
                                ui.allocate_exact_size(Vec2::splat(26.0), Sense::hover());
                            pixel::paint(ui, Art::Files, rect.center(), 25.0, 0.0);
                            if ui
                                .add(
                                    crate::widgets::Button::new(if crate::i18n::english() {
                                        format!("Changed {} files", files.max(1))
                                    } else {
                                        format!("已更改 {} 个文件", files.max(1))
                                    })
                                    .frame_when_inactive(false),
                                )
                                .clicked()
                            {
                                self.reader = Default::default();
                                self.details = true;
                                self.agent_pane.open = false;
                                self.nav.git = false;
                            }
                            ui.colored_label(accent(ui), format!("+{added}"));
                            ui.colored_label(ui.visuals().error_fg_color, format!("−{removed}"));
                            if tool(ui, Icon::ChevronRight, crate::i18n::text("查看更改")).clicked()
                            {
                                self.reader = Default::default();
                                self.details = true;
                                self.agent_pane.open = false;
                                self.nav.git = false;
                            }
                        });
                    }
                    ui.add_space(16.0);
                });
                self.find.finish_scroll(ui, start);
            });
            let upwards = self
                .heights
                .track_viewport(inserted, output.state.offset.y, more);
            if more && !self.chat.pages.failed && (upwards || self.find.needs_history()) {
                self.chat.load_older();
            }
            if !following {
                codex_link::latest::stop_following(ui.ctx(), output.id);
            }
            if codex_link::latest::show(
                ui,
                &output,
                tr("回到底部", "Jump to latest"),
                accent(ui),
                false,
                clearance,
            ) {
                self.find = Default::default();
            }
        });
    }

    fn details(&mut self, ctx: &Context) {
        let amount = ease(ctx.animate_bool(Id::new("detail_motion"), self.details));
        if amount <= 0.0 {
            if !self.details && self.reader.visible() {
                self.reader = Default::default();
            }
            if !self.details && self.agent_pane.open {
                self.chat.clear_agent_preview();
                self.agent_pane = Default::default();
            }
            return;
        }
        let full = ctx.available_rect().width();
        let width = if self.reader.visible() {
            split::reader_width(ctx, full)
        } else {
            split::panel_width(self.settings.panel_widths[1], full, true, false)
        };
        SidePanel::right("details")
            .show_separator_line(false)
            .exact_width(width * amount)
            .resizable(false)
            .frame(Frame::NONE.fill(ctx.style().visuals.faint_bg_color))
            .show(ctx, |outer| {
                let bounds = outer.max_rect();
                if self.reader.visible() {
                    split::reader_edge(outer, amount, full);
                } else {
                    self.panel_edge(outer, true, width, amount, full, false);
                }
                let mut child = outer.new_child(UiBuilder::new().max_rect(Rect::from_min_size(
                    bounds.min + vec2(14.0, 12.0),
                    vec2(width - 28.0, bounds.height() - 24.0),
                )));
                child.set_clip_rect(bounds);
                child.multiply_opacity(amount);
                let ui = &mut child;
                if self.reader.visible() {
                    self.reader_panel(ui);
                    return;
                }
                if self.agent_pane.open {
                    self.agent_sidebar(ui);
                    return;
                }
                if self.nav.git {
                    self.git_panel(ui);
                    return;
                }
                ui.horizontal(|ui| {
                    ui.heading(crate::i18n::text("工作详情"));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if tool(ui, Icon::X, crate::i18n::text("关闭")).clicked() {
                            self.details = false;
                        }
                    });
                });
                ui.separator();
                if self.chat.plan.is_empty() && self.chat.diff.is_empty() {
                    ui.centered_and_justified(|ui| {
                        ui.label(
                            RichText::new(crate::i18n::text("暂无计划或变更")).color(muted(ui)),
                        )
                    });
                } else {
                    if !self.chat.plan.is_empty() {
                        ui.collapsing(crate::i18n::text("计划"), |ui| {
                            for (step, status) in &self.chat.plan {
                                ui.horizontal(|ui| {
                                    let symbol = if status == "completed" {
                                        Icon::CircleCheck
                                    } else {
                                        Icon::CircleDot
                                    };
                                    ui.label(icon(symbol, 13.0));
                                    ui.small(step);
                                });
                            }
                        });
                    }
                    if !self.chat.diff.is_empty() {
                        let body = (ui.available_height() - 39.).max(70.);
                        blocks::limited(ui, &self.chat.diff, BlockKind::Diff, body);
                    }
                }
            });
    }

    pub fn approval(&mut self, ctx: &Context) {
        let request = self.chat.approvals.front().cloned().unwrap_or_default();
        if request["method"] == "mcpServer/elicitation/request" {
            let params = &request["params"];
            crate::app::overlay(ctx, Id::new(("mcp-form", request["id"].to_string()))).show(
                ctx,
                |ui| {
                    ui.set_width(440.0_f32.min(ctx.content_rect().width() * 0.8));
                    ui.heading(format!(
                        "MCP · {}",
                        params["serverName"].as_str().unwrap_or_default()
                    ));
                    let valid = ScrollArea::vertical()
                        .max_height(ctx.content_rect().height() * 0.55)
                        .show(ui, |ui| {
                            ui.label(
                                params["message"]
                                    .as_str()
                                    .or(params["description"].as_str())
                                    .unwrap_or_default(),
                            );
                            if params["mode"] != "url" {
                                return interactions::mcp_form(
                                    ui,
                                    &mut self.chat.mcp_reply,
                                    params,
                                );
                            }
                            extensions::web_link(
                                ui,
                                params["url"].as_str().unwrap_or_default(),
                                tr("打开链接", "Open link"),
                            );
                            reqwest::Url::parse(params["url"].as_str().unwrap_or_default())
                                .is_ok_and(|url| {
                                    url.scheme() == "https" && url.host_str().is_some()
                                })
                        })
                        .inner;
                    ui.horizontal(|ui| {
                        if ui.pixel_button(tr("拒绝", "Decline")).clicked() {
                            self.chat.answer_mcp(false);
                        }
                        if ui
                            .add_enabled(
                                valid,
                                crate::widgets::Button::new(tr("确认发送", "Send response")),
                            )
                            .clicked()
                        {
                            self.chat.answer_mcp(true);
                        }
                    });
                },
            );
            return;
        }
        if request["method"] == "item/tool/requestUserInput" {
            if self.page != Page::Chat {
                crate::app::overlay(ctx, Id::new("agent-questions")).show(ctx, |ui| {
                    ui.set_width(500f32.min(ctx.content_rect().width() * 0.8));
                    self.questions(ui, &request, ctx.content_rect().height() * 0.55);
                });
            }
            return;
        }
        self.approval_card(ctx, &request);
    }
}

fn append_to_draft(draft: &mut String, message: &str) {
    if !draft.is_empty() && !draft.ends_with('\n') {
        draft.push('\n');
    }
    draft.push_str(message);
}

#[derive(Clone, Copy, PartialEq)]
enum MessageAction {
    Append,
    Rewind,
    Fork,
}

fn fork_turn_button(ui: &mut Ui, hint: &str) -> Response {
    let (r, response) = ui.allocate_exact_size(Vec2::splat(28.), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, hint));
    if ui.is_rect_visible(r) {
        let heat = ui.ctx().animate_bool(
            response.id.with("fork-turn"),
            response.hovered() || response.has_focus(),
        );
        pixel::paint(ui, Art::Fork, r.center(), 17., heat);
    }
    response
        .on_hover_text(hint)
        .on_hover_cursor(CursorIcon::PointingHand)
}

fn transcript(
    ui: &mut Ui,
    entries: &mut [Entry],
    cache: &mut CommonMarkCache,
    raw: bool,
    find: &Find,
    heights: &mut Heights,
    (media, pinned): (&mut crate::media::Media, Option<usize>),
) -> Option<(usize, MessageAction)> {
    let selected = find.selected();
    let mut reuse = None;
    let width = ui.available_width();
    let clip = ui.clip_rect().expand(120.0);
    let spacing = ui.spacing().item_spacing.y;
    heights.sync(entries, width, spacing);
    let pinned = pinned.filter(|i| !raw && !selected.is_some_and(|hit| hit.row == *i));
    heights.pin(pinned);
    let origin = ui.next_widget_position().y;
    let start = heights.first_visible(clip.top() - origin);
    let gap = heights.before(start);
    if gap > 0.0 {
        ui.allocate_space(vec2(width, (gap - spacing).max(0.0)));
    }
    let mut end = start;
    while end < entries.len() && ui.next_widget_position().y <= clip.bottom() {
        let index = end;
        if Some(index) == pinned {
            end += 1;
            continue;
        }
        let mut title_height = 0.;
        if let Some(after) = heights.group_end(index) {
            let before = ui.next_widget_position().y;
            if activity::header(ui, &entries[index..after]) {
                heights.toggle(entries, index);
                ui.ctx().request_repaint();
            }
            if !entries[index].expanded {
                if let Some(hit) = selected.filter(|hit| (index..after).contains(&hit.row)) {
                    let rect = hit.highlight(ui, &entries[hit.row], true);
                    find.target(ui, rect);
                }
                heights.measure(index, ui.next_widget_position().y - before - spacing);
                end = after;
                continue;
            }
            title_height = ui.next_widget_position().y - before;
        }
        let hit = selected.filter(|hit| hit.row == index);
        let nested = title_height > 0.
            || (entries[index].activity.is_some() && heights.head(index) != index);
        let writing = heights.writing.filter(|_| index + 1 == entries.len());
        let entry = &mut entries[index];
        let (action, anchor) = message(
            ui,
            entry,
            cache,
            raw,
            hit,
            media,
            (nested, writing, heights.read_only),
        );
        if let Some((_, height)) = entry.size {
            heights.measure(index, height + title_height);
        }
        if let Some(action) = action {
            reuse = Some((index, action));
        }
        if let Some(rect) = anchor {
            find.target(ui, rect);
        }
        end += 1;
    }
    if let Some(hit) = selected
        && hit.row < entries.len()
        && !(start..end).contains(&hit.row)
    {
        let head = heights.head(hit.row);
        let row = if entries[head].expanded {
            hit.row
        } else {
            head
        };
        let y = origin + heights.before(row);
        find.target(
            ui,
            Rect::from_min_size(
                pos2(ui.min_rect().left(), y),
                vec2(width, heights.height(row).min(84.0)),
            ),
        );
    }
    if end < entries.len() {
        let remaining = heights.before(entries.len()) - heights.before(end);
        ui.allocate_space(vec2(width, (remaining - spacing).max(0.0)));
    }
    reuse
}

// Draw the visible width only. Stepped corners and the two-pixel lower edge
// do not change text layout or the transcript's hit rectangles.
fn bubble(ui: &Ui, slot: layers::ShapeIdx, rect: Rect, tint: Color32, heat: f32) {
    let base = current(ui.ctx()).bubble.color();
    let fill = base.lerp_to_gamma(tint, if ui.visuals().dark_mode { 0.067 } else { 0.09 });
    let edge = fill.lerp_to_gamma(tint, 0.26 + 0.29 * heat);
    let mut shapes = Vec::with_capacity(12);
    for (r, c) in [
        (rect.translate(vec2(0., 2.)), edge.gamma_multiply(0.46)),
        (rect, edge),
        (rect.shrink(1.), fill),
    ] {
        for (x, y) in [(0., 6.), (3., 3.), (6., 0.)] {
            shapes.push(Shape::rect_filled(r.shrink2(vec2(x, y)), 0, c));
        }
    }
    let at = pos2(rect.right(), rect.top() + 15.);
    shapes.push(Shape::rect_filled(
        Rect::from_min_size(at, vec2(4., 7.)),
        0,
        edge,
    ));
    shapes.push(Shape::rect_filled(
        Rect::from_min_size(at + vec2(4., 0.), vec2(3., 4.)),
        0,
        edge,
    ));
    shapes.push(Shape::rect_filled(
        Rect::from_min_size(at + vec2(-2., 1.), vec2(5., 4.)),
        0,
        fill,
    ));
    ui.painter().set(slot, Shape::Vec(shapes));
}

fn message(
    ui: &mut Ui,
    entry: &mut Entry,
    cache: &mut CommonMarkCache,
    raw: bool,
    hit: Option<find::Hit>,
    media: &mut crate::media::Media,
    (nested, writing, read_only): (bool, Option<u64>, bool),
) -> (Option<MessageAction>, Option<Rect>) {
    let mut selected = None;
    let fork_hint = tr(
        "从本轮结束处创建分支，保留原对话",
        "Fork through this turn and keep the original",
    );
    let mut anchor = None;
    let width = ui.available_width();
    let response = ui.push_id(Id::new((&entry.turn_id, &entry.id)), |ui| {
        ui.set_width(width);
        let amount = entry.born.map_or(1.0, |instant| reveal(ui.ctx(), instant));
        ui.multiply_opacity(amount);
        if amount >= 1.0 {
            entry.born = None;
        }
        if let Some(hit) = hit
            && !entry.label.is_empty()
        {
            anchor = Some(hit.highlight(ui, entry, !entry.summary));
        }
        if let Some(end) = entry.end {
            turn_end(ui, entry, end);
            return;
        }
        if entry.user {
            ui.add_space(24.0 + 6. * (1. - amount));
        }
        if entry.user && !entry.body.is_empty() {
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                let (portrait, _) = ui.allocate_exact_size(vec2(34., 38.), Sense::hover());
                ui.add_space(4.);
                let slot = ui.painter().add(Shape::Noop);
                let r = Frame::NONE
                    .inner_margin(Margin::symmetric(15, 10))
                    .show(ui, |ui| {
                        ui.set_max_width((width * 0.78).min((width - 203.).max(42.)));
                        if let Some(hit) = hit {
                            anchor = Some(hit.highlight(ui, entry, false));
                        } else {
                            reference::show(ui, &entry.body);
                        }
                    })
                    .response
                    .rect;
                let actions = r
                    .union(portrait)
                    .union(Rect::from_min_size(
                        r.left_top() - vec2(132., 0.),
                        vec2(132., 40.),
                    ))
                    .expand(5.);
                let hot = ui.rect_contains_pointer(actions);
                let heat = ease(ui.ctx().animate_bool(ui.id().with("message-actions"), hot));
                pixel::paint(ui, Art::Avatar, portrait.center(), 29., heat * 0.5);
                bubble(ui, slot, r, accent(ui), heat);
                ui.add_space(4.);
                ui.scope(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.;
                    let key = ui.id().with("action-focus");
                    let had_focus = ui.data(|d| d.get_temp::<bool>(key)).unwrap_or(false);
                    if !had_focus {
                        ui.multiply_opacity(heat);
                    }
                    let mut focused = false;
                    let mut action = |ui: &mut Ui, symbol, label| {
                        let res = tool(ui, symbol, label);
                        focused |= res.has_focus();
                        res.clicked()
                    };
                    if action(ui, Icon::Copy, tr("复制消息", "Copy message")) {
                        ui.ctx().copy_text(entry.body.clone());
                    }
                    if !read_only && action(ui, Icon::Plus, tr("追加到草稿", "Append to draft"))
                    {
                        selected = Some(MessageAction::Append);
                    }
                    if !read_only && !entry.turn_id.is_empty() {
                        if action(ui, Icon::Undo2, tr("从本轮撤回", "Rewind from this turn")) {
                            selected = Some(MessageAction::Rewind);
                        }
                        let branch = fork_turn_button(ui, fork_hint);
                        focused |= branch.has_focus();
                        if branch.clicked() {
                            selected = Some(MessageAction::Fork);
                        }
                    }
                    if focused != had_focus {
                        ui.data_mut(|d| d.insert_temp(key, focused));
                        ui.ctx().request_repaint();
                    }
                });
            });
        } else if !entry.media.is_empty() && entry.activity.is_none() && entry.body.is_empty() {
            // The preview is the message. Omit empty bubbles and captions.
        } else if entry.summary {
            let preview = entry
                .body
                .lines()
                .find(|line| !line.trim().is_empty())
                .unwrap_or("");
            let title = if preview.is_empty() {
                entry.label.clone()
            } else {
                format!(
                    "{}  ·  {}",
                    entry.label,
                    short(preview.trim_matches('*'), (width / 17.0).max(10.0) as usize)
                )
            };
            CollapsingHeader::new(RichText::new(title).color(muted(ui)))
                .id_salt("summary")
                .show(ui, |ui| {
                    reference::show(ui, &entry.body);
                });
        } else if !entry.label.is_empty() || entry.activity.is_some() {
            ui.horizontal_top(|ui| {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::hover());
                if nested {
                    let joint = rect.center();
                    ui.painter().vline(
                        joint.x,
                        rect.y_range().expand(ui.spacing().item_spacing.y * 0.5),
                        line(ui),
                    );
                    ui.painter()
                        .hline(joint.x..=rect.right(), joint.y, line(ui));
                } else {
                    pixel::paint(ui, activity::art(entry), rect.center(), 24., 1. - amount);
                }
                let output = CollapsingHeader::new(activity::caption(ui, entry));
                #[cfg(feature = "ui-smoke")]
                let output = output.default_open(entry.id == "preview-cli");
                output
                    .icon(|ui, openness, response| {
                        ui.painter().text(
                            response.rect.center(),
                            Align2::CENTER_CENTER,
                            char::from(if openness > 0.5 {
                                Icon::ChevronDown
                            } else {
                                Icon::ChevronRight
                            }),
                            FontId::new(16.0, FontFamily::Name("icons".into())),
                            muted(ui),
                        );
                    })
                    .id_salt("output")
                    .show(ui, |ui| {
                        blocks::tool_label(ui, entry);
                        for path in &entry.media {
                            super::attachments::inline(ui, media, path);
                        }
                        blocks::tool_output(ui, entry);
                    });
            });
        } else if !entry.body.is_empty() {
            ui.add_space(9.0);
            ui.horizontal(|ui| {
                let y = ui.next_widget_position().y + 13.;
                if let Some(age) = writing {
                    phase_badge(ui, Phase::Writing, age);
                } else {
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(26.), Sense::hover());
                    pixel::paint(ui, Art::Prompt, rect.center(), 26., 1. - amount);
                    ui.label(
                        RichText::new("codex.rs")
                            .monospace()
                            .strong()
                            .size(14.)
                            .color(ink(ui)),
                    );
                }
                if let Some(seconds) = entry.elapsed {
                    ui.add_space(3.);
                    ui.label(RichText::new("·").color(muted(ui)));
                    let duration = elapsed_label(seconds);
                    ui.label(
                        RichText::new(if crate::i18n::english() {
                            format!("Worked for {duration}")
                        } else {
                            format!("已工作 {duration}")
                        })
                        .size(14.5)
                        .color(muted(ui)),
                    );
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if tool(ui, Icon::Copy, crate::i18n::text("复制回复")).clicked() {
                        ui.ctx().copy_text(entry.body.clone());
                    }
                    if !read_only
                        && writing.is_none()
                        && !entry.turn_id.is_empty()
                        && ui.available_width() >= 34.
                        && fork_turn_button(ui, fork_hint).clicked()
                    {
                        selected = Some(MessageAction::Fork);
                    }
                    ui.painter().hline(
                        ui.available_rect_before_wrap().x_range(),
                        y,
                        Stroke::new(1_f32, line(ui).color.gamma_multiply(0.55)),
                    );
                });
            });
            ui.add_space(6.0);
            if let Some(hit) = hit {
                // Only the active result shows source text so markers, link
                // destinations and code are all searchable at exact offsets.
                anchor = Some(hit.highlight(ui, entry, raw));
            } else if raw {
                blocks::literal(ui, &entry.body, BlockKind::Source);
            } else {
                let mut shown = entry.body.len();
                if let Some(motion) = &mut entry.stream {
                    if ui.style().animation_time > 0. && entry.body.len() < 65536 {
                        shown = motion.step(&entry.body);
                    }
                    if shown == entry.body.len() {
                        entry.stream = None;
                    } else {
                        ui.ctx().request_repaint();
                    }
                }
                blocks::markdown(ui, cache, &entry.body[..shown]);
            }
            ui.add_space(8.);
        }
        if entry.user {
            ui.add_space(6. * amount);
        }
        if entry.user && !entry.media.is_empty() {
            ui.with_layout(
                Layout::right_to_left(Align::Center).with_main_wrap(true),
                |ui| {
                    for path in &entry.media {
                        super::attachments::thumbnail(ui, media, path, false);
                    }
                    if !read_only && entry.body.is_empty() {
                        if tool(ui, Icon::Plus, tr("追加到草稿", "Append to draft")).clicked()
                        {
                            selected = Some(MessageAction::Append);
                        }
                        if !entry.turn_id.is_empty() {
                            if fork_turn_button(ui, fork_hint).clicked() {
                                selected = Some(MessageAction::Fork);
                            }
                            if tool(ui, Icon::Undo2, tr("从本轮撤回", "Rewind from this turn"))
                                .clicked()
                            {
                                selected = Some(MessageAction::Rewind);
                            }
                        }
                    }
                },
            );
        } else if entry.activity.is_none() {
            for path in &entry.media {
                super::attachments::inline(ui, media, path);
            }
        }
    });
    entry.size = Some((width, response.response.rect.height()));
    (selected, anchor)
}

#[cfg(test)]
#[tokio::test]
async fn composer_lights_follow_effort_during_work_and_respect_reduced_motion() {
    let ctx = Context::default();
    let settings = Settings::default();
    let mut app = App::new(&ctx, settings.clone(), Gateway::new(settings).unwrap());
    app.chat.busy = true;
    for (dark, level, reduced) in [
        (true, "xhigh", false),
        (true, "high", false),
        (false, "xhigh", false),
        (false, "xhigh", true),
    ] {
        ctx.set_visuals(if dark {
            Visuals::dark()
        } else {
            Visuals::light()
        });
        ctx.style_mut(|style| style.animation_time = 0.);
        app.chat.effort = level.into();
        app.settings.reduced_motion = reduced;
        let mut border = Color32::TRANSPARENT;
        let tint = codex_link::effort_color(level, dark);
        let out = ctx.run(RawInput::default(), |ctx| {
            CentralPanel::default().show(ctx, |ui| {
                ui.set_width(640.);
                app.composer(ui, 640.);
                border = line(ui).color;
            });
        });
        let lamp = out.shapes.iter().any(|s| {
            matches!(&s.shape, Shape::Rect(r) if r.fill == tint && (r.rect.size() - vec2(4., 3.)).length() < 0.01)
        });
        assert_eq!(lamp, !reduced, "{level} / dark {dark}");
        let frame = out.shapes.iter().any(|s| {
            matches!(&s.shape, Shape::Vec(v) if matches!(v.first(),
                Some(Shape::Rect(r)) if r.rect.width() >= 600.
                && [0.55, 1.].into_iter().any(|emphasis| r.fill == border.lerp_to_gamma(tint, 0.32 + 0.50 * emphasis))))
        });
        assert!(frame, "{level} / dark {dark}");
    }
}

#[cfg(test)]
#[tokio::test]
async fn pasted_draft_grows_and_keeps_the_caret_in_view() {
    let ctx = Context::default();
    let settings = Settings::default();
    let mut app = App::new(&ctx, settings.clone(), Gateway::new(settings).unwrap());
    let render = |app: &mut App, paste: Option<String>, size: Vec2| {
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            ..Default::default()
        };
        if let Some(text) = paste {
            input.events.push(Event::Paste(text));
        }
        let _ = ctx.run(input, |ctx| app.conversation(ctx));
        ctx.data(|data| {
            data.get_temp::<(Rect, Rect)>(Id::new("draft-geometry"))
                .unwrap()
        })
    };
    let full = vec2(920.0, 740.0);
    render(&mut app, None, full);
    let (small, _) = render(&mut app, None, full);
    let mid = ctx.data(|data| data.get_temp::<f32>(Id::new("composer-center")).unwrap());
    assert!((mid - full.y * 0.5).abs() <= 2., "composer center {mid}");
    let welcome = ctx.data(|data| data.get_temp::<f32>(Id::new("welcome-geometry")).unwrap());
    app.settings.typography.interface = 19;
    app.transition.update(&ctx, &app.settings);
    render(&mut app, None, full);
    let larger_welcome =
        ctx.data(|data| data.get_temp::<f32>(Id::new("welcome-geometry")).unwrap());
    assert!(larger_welcome > welcome, "{welcome} -> {larger_welcome}");
    app.settings.typography.chat = 24;
    app.transition.update(&ctx, &app.settings);
    render(&mut app, None, full);
    let (larger_composer, _) = render(&mut app, None, full);
    assert!(
        larger_composer.height() > small.height(),
        "{small:?} -> {larger_composer:?}"
    );
    app.settings.typography = Default::default();
    app.transition.update(&ctx, &app.settings);
    render(&mut app, None, full);
    let (small, _) = render(&mut app, None, full);
    render(&mut app, Some("中英文 gjpqy_\n".repeat(4)), full);
    let (grown, cursor) = render(&mut app, None, full);
    assert!(
        grown.height() >= small.height() * 1.9,
        "{small:?} {grown:?}"
    );
    assert!(cursor.bottom() <= grown.bottom() + 0.5);
    render(&mut app, Some("Text 自动换行 gjpqy_ ".repeat(180)), full);
    let (long, cursor) = render(&mut app, None, full);
    assert!(long.height() > grown.height() && long.height() <= full.y * 0.4);
    assert!(
        (long.height() - small.height() * 3.).abs() < 4.,
        "expected a two to six line viewport: {small:?} {long:?}"
    );
    assert!(
        cursor.bottom() <= long.bottom() + 0.5 && cursor.top() >= long.top() - 0.5,
        "{cursor:?} {long:?}"
    );
    app.expanded_draft = true;
    render(&mut app, None, full);
    let (expanded, _) = render(&mut app, None, full);
    assert!(expanded.height() > long.height());
    app.expanded_draft = false;
    app.settings.typography.chat = 24;
    for _ in 0..3 {
        render(&mut app, None, vec2(550.0, 510.0));
    }
    let (narrow, cursor) = render(&mut app, None, vec2(550.0, 510.0));
    assert!(
        cursor.bottom() <= narrow.bottom() + 0.5 && cursor.top() >= narrow.top() - 0.5,
        "{cursor:?} {narrow:?}"
    );
    assert!(narrow.bottom() < 455.0);
}

#[cfg(test)]
#[test]
fn clicking_the_group_reveals_and_refolds_the_original_rows() {
    let ctx = Context::default();
    fonts(&ctx);
    apply(
        &ctx,
        true,
        codex_theme::ThemePack::default().dark,
        Default::default(),
    );
    let mut heights = Heights::default();
    let mut cache = CommonMarkCache::default();
    let mut rows: Vec<_> = (0..5)
        .map(|i| Entry {
            activity: Some(crate::chat::Activity::Command),
            id: i.to_string(),
            turn_id: "t".into(),
            body: "complete transcript".into(),
            label: format!("pwsh -c 'echo {i}'"),
            ..Default::default()
        })
        .collect();
    let mut click = |pressed: Option<bool>| {
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800., 450.))),
            ..Default::default()
        };
        if let Some(pressed) = pressed {
            let pos = pos2(55., 19.);
            input.events = vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ];
        }
        let _ = ctx.run(input, |ctx| {
            CentralPanel::default().show(ctx, |ui| {
                let _ = transcript(
                    ui,
                    &mut rows,
                    &mut cache,
                    false,
                    &Find::default(),
                    &mut heights,
                    (&mut Default::default(), None),
                );
            });
        });
        (rows[0].expanded, heights.before(rows.len()))
    };
    let (open, initial) = click(None);
    assert!(!open && initial < 60.);
    click(Some(true));
    let (open, expanded) = click(Some(false));
    assert!(open && expanded > initial * 3.);
    click(Some(true));
    let (open, folded) = click(Some(false));
    assert!(!open && (initial - folded).abs() < 1.);
    assert!(rows.iter().all(|e| e.body == "complete transcript"));
}

#[cfg(test)]
#[test]
fn long_transcript_layout() {
    bench_scroll(1000);
}

#[cfg(test)]
#[test]
fn large_transcript_layout() {
    bench_scroll(100_000);
}

#[cfg(test)]
fn bench_scroll(count: usize) {
    let ctx = Context::default();
    fonts(&ctx);
    apply(
        &ctx,
        false,
        codex_theme::ThemePack::default().light,
        Default::default(),
    );
    let mut cache = CommonMarkCache::default();
    let mut heights = Heights::default();
    let mut entries: Vec<_> = (0..count)
        .map(|index| Entry {
            id: index.to_string(),
            user: index % 2 == 0,
            body: if index % 2 == 0 {
                "看看这个项目的依赖关系".into()
            } else {
                "**测试结果**：编译通过。\n\n```rust\nfn main() {}\n```".into()
            },
            ..Default::default()
        })
        .collect();
    let mut samples = Vec::new();
    for frame in 0..121 {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 720.0))),
            ..Default::default()
        };
        let start = std::time::Instant::now();
        let output = ctx.run(input, |ctx| {
            CentralPanel::default().show(ctx, |ui| {
                ScrollArea::vertical()
                    .vertical_scroll_offset(frame as f32 * 52.0)
                    .show(ui, |ui| {
                        centered(ui, |ui| {
                            let _ = transcript(
                                ui,
                                &mut entries,
                                &mut cache,
                                false,
                                &Find::default(),
                                &mut heights,
                                (&mut Default::default(), None),
                            );
                        });
                    });
            });
        });
        assert!(!output.shapes.is_empty());
        samples.push(start.elapsed().as_micros());
    }
    let laid_out = entries.iter().filter(|entry| entry.size.is_some()).count();
    assert!(
        (10..200).contains(&laid_out),
        "unexpected number of layouts: {laid_out}"
    );
    let initial = samples.remove(0);
    samples.sort_unstable();
    println!(
        "{count} entries, 120 scroll frames: initial {initial} us, median {} us, p95 {} us, measured {laid_out} entries",
        samples[59], samples[113]
    );
}
impl App {
    pub(super) fn select_model(&mut self, pool: bool, model: String) {
        if !self.chat.adjustable() || self.chat.pool == pool && self.chat.model == model {
            return;
        }
        self.chat.switch_model(pool, &model);
        if self.chat.active.id.is_empty() && !self.chat.temporary {
            if self.edit.pool == self.settings.pool {
                self.edit.pool = pool;
            }
            self.settings.pool = pool;
            self.settings.model = model;
            self.persist();
        }
    }

    fn composer(&mut self, ui: &mut Ui, available: f32) {
        self.focus_draft |= std::mem::take(&mut self.chat.focus_rewind);
        let start = ui.next_widget_position().y;
        self.queue_strip(ui);
        self.goal_strip(ui);
        let mut send = self.suggestions(ui);
        let focus = ui.ctx().animate_bool(
            Id::new("focus_frame"),
            ui.memory(|memory| memory.has_focus(Id::new("draft"))),
        );
        let short_window = self.console.open || ui.ctx().content_rect().height() < 660.0;
        let background = ui.painter().add(Shape::Noop);
        let mut divider = 0.;
        let frame = Frame::NONE
            .inner_margin(Margin::symmetric(12, if short_window { 6 } else { 8 }))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                self.attachment_strip(ui);
                let prefix = reference::chip(ui, &mut self.chat);
                let id = Id::new("draft");
                let focused = ui.memory(|memory| memory.has_focus(id));
                if focused
                    && !send
                    && (!self.chat.busy || !self.chat.turn.is_empty())
                    && self.chat.approvals.is_empty()
                {
                    send = ui.input_mut(|input| take_draft_key(input, Key::Enter));
                }
                let queue_requested = focused
                    && !send
                    && !self.chat.turn.is_empty()
                    && self.chat.approvals.is_empty()
                    && !self.chat.draft.trim_start().starts_with('/')
                    && (self.chat.has_input()
                        || ui.input(|input| {
                            input
                                .events
                                .iter()
                                .any(|e| matches!(e, Event::Text(_) | Event::Paste(_)))
                        }))
                    && ui.input_mut(|input| take_draft_key(input, Key::Tab));
                if queue_requested {
                    // egui schedules focus traversal before the first widget.
                    // Consuming the key alone still blurs the editor mid-frame.
                    ui.memory_mut(|m| m.move_focus(FocusDirection::None));
                }
                let font = FontId::proportional(self.settings.typography.chat.into());
                let line = ui.fonts_mut(|fonts| fonts.row_height(&font)).ceil();
                let remaining = available - (ui.next_widget_position().y - start);
                let (rows, height) = draft_limits(
                    remaining,
                    line,
                    self.settings.typography.draft_rows,
                    self.expanded_draft,
                    !self.chat.active.id.is_empty() || available < 340.0,
                );
                let mut layout = |ui: &Ui, text: &dyn TextBuffer, width: f32| {
                    let mut job = text::LayoutJob::simple(
                        text.as_str().to_owned(),
                        font.clone(),
                        ink(ui),
                        width,
                    );
                    job.sections[0].format.line_height = Some(line);
                    ui.fonts_mut(|fonts| fonts.layout_job(job))
                };
                ui.add_space(4.0);
                let previous_margin = ui.visuals().clip_rect_margin;
                ui.visuals_mut().clip_rect_margin = 0.0;
                ScrollArea::vertical()
                    .id_salt("input")
                    .animated(false)
                    .auto_shrink([false, true])
                    .min_scrolled_height(height)
                    .max_height(height)
                    .show(ui, |ui| {
                        let mut edit = TextEdit::multiline(&mut self.chat.draft)
                            .id(id)
                            .frame(false)
                            .font(font.clone())
                            .layouter(&mut layout)
                            .margin(Margin {
                                left: 3,
                                right: 10,
                                top: 0,
                                bottom: 0,
                            })
                            .desired_rows(rows)
                            .min_size(vec2(0.0, line * rows as f32))
                            .desired_width(f32::INFINITY)
                            .hint_text(
                                RichText::new(if self.chat.active.id.is_empty() {
                                    crate::i18n::text("描述任务")
                                } else {
                                    crate::i18n::text("询问后续问题")
                                })
                                .color(muted(ui)),
                            )
                            .return_key(KeyboardShortcut::new(Modifiers::SHIFT, Key::Enter))
                            .show(ui);
                        #[cfg(test)]
                        {
                            let bounds = edit.text_clip_rect.intersect(ui.clip_rect());
                            let cursor = edit
                                .galley
                                .pos_from_cursor(
                                    edit.cursor_range
                                        .map_or_else(|| edit.galley.end(), |range| range.primary),
                                )
                                .translate(edit.galley_pos.to_vec2());
                            ui.data_mut(|data| {
                                data.insert_temp(Id::new("draft-geometry"), (bounds, cursor))
                            });
                        }
                        if edit.response.changed()
                            && edit.galley.size().y > edit.text_clip_rect.height() + 0.5
                        {
                            ui.ctx().request_discard("composer grew");
                        }
                        let size = vec2(edit.text_clip_rect.width(), height);
                        let resized = ui.data_mut(|data| {
                            let old = data.get_temp::<Vec2>(id.with("viewport"));
                            data.insert_temp(id.with("viewport"), size);
                            old != Some(size)
                        });
                        if self.focus_draft {
                            edit.response.request_focus();
                            let end = edit.galley.end();
                            edit.state
                                .cursor
                                .set_char_range(Some(text::CCursorRange::one(end)));
                            edit.state.store(ui.ctx(), id);
                            ui.scroll_to_rect(
                                edit.galley
                                    .pos_from_cursor(end)
                                    .translate(edit.galley_pos.to_vec2()),
                                Some(Align::Max),
                            );
                            self.focus_draft = false;
                        } else if (resized || edit.response.changed())
                            && let Some(range) = edit.cursor_range
                        {
                            let cursor = edit
                                .galley
                                .pos_from_cursor(range.primary)
                                .translate(edit.galley_pos.to_vec2());
                            ui.scroll_to_rect(
                                cursor,
                                (range.primary == edit.galley.end()).then_some(Align::Max),
                            );
                        }
                    });
                if let Some(mut prefix) = prefix {
                    if !prefix.ends_with(char::is_whitespace)
                        && self
                            .chat
                            .draft
                            .starts_with(|c: char| c.is_ascii_alphanumeric() || "-_/?#".contains(c))
                    {
                        prefix.push(' ');
                    }
                    self.chat.draft.insert_str(0, &prefix);
                }
                // Text and Tab can arrive in one native frame. Snapshot the
                // queue payload only after TextEdit has applied the new text.
                if queue_requested && !self.chat.draft.trim_start().starts_with('/') {
                    self.chat.follow_up(true);
                }
                ui.visuals_mut().clip_rect_margin = previous_margin;
                divider = ui.next_widget_position().y + if short_window { 1. } else { 2. };
                ui.add_space(if short_window { 5.0 } else { 7.0 });
                let compact = ui.available_width() < 632.0
                    || self.settings.typography.interface >= 18 && ui.available_width() < 742.0;
                let toolbar = ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if tool(
                        ui,
                        Icon::Plus,
                        tr("添加附件 · Ctrl+V", "Attach files · Ctrl+V"),
                    )
                    .clicked()
                    {
                        self.pick(Pick::Attachments);
                    }
                    if tool(
                        ui,
                        Icon::Mic,
                        tr(
                            "按住说话，松开发送，上滑取消",
                            "Hold to talk, release to send, slide up to cancel",
                        ),
                    )
                    .is_pointer_button_down_on()
                        && ui.input(|i| i.pointer.primary_pressed())
                    {
                        ui.memory_mut(|m| m.surrender_focus(id));
                        self.start_voice(ui.ctx());
                    }
                    if tool(
                        ui,
                        if self.expanded_draft {
                            Icon::ChevronsDown
                        } else {
                            Icon::ChevronsUp
                        },
                        if self.expanded_draft {
                            tr("收起输入框", "Collapse composer")
                        } else {
                            tr("展开输入框", "Expand composer")
                        },
                    )
                    .clicked()
                    {
                        self.expanded_draft = !self.expanded_draft;
                        ui.memory_mut(|memory| memory.request_focus(id));
                    }
                    ui.separator();
                    ui.visuals_mut().widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
                    ui.visuals_mut().widgets.inactive.bg_fill = Color32::TRANSPARENT;
                    ui.add_enabled_ui(
                        self.chat.adjustable()
                            && (!self.chat.temporary || !self.chat.active.draft_key.is_empty()),
                        |ui| self.access_button(ui, compact),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if self.chat.busy {
                            if !self.chat.turn.is_empty()
                                && self.chat.has_input()
                                && composer_action(ui, &self.chat, ComposerAction::Steer).clicked()
                            {
                                send = true;
                            }
                            if composer_action(ui, &self.chat, ComposerAction::Stop).clicked() {
                                self.chat.stop();
                            }
                        } else if composer_action(ui, &self.chat, ComposerAction::Send).clicked() {
                            send = true;
                        }
                        ui.add_enabled_ui(self.chat.adjustable(), |ui| {
                            self.effort_button(ui, compact);
                            self.model_picker(ui, compact);
                        });
                    });
                });
                // Only the blank space behind the controls restores the
                // draft. The actual buttons keep their own pointer events.
                if toolbar.response.interact(Sense::click()).clicked() {
                    ui.memory_mut(|m| m.request_focus(id));
                }
            });
        let rect = frame.response.rect;
        // The frame carries the same effort signal as the selector, including
        // during a turn. Stop, access, synchronisation and error controls retain
        // their semantic colors independently.
        let tint = codex_link::effort_color(&self.chat.effort, ui.visuals().dark_mode);
        let emphasis = if self.chat.busy {
            focus.max(0.55)
        } else {
            focus
        };
        let outer = line(ui).color.lerp_to_gamma(tint, 0.32 + 0.50 * emphasis);
        let field = ui.visuals().panel_fill.lerp_to_gamma(surface(ui), 0.68);
        let footer = surface(ui).lerp_to_gamma(tint, 0.035 * emphasis);
        let mut shapes = Vec::with_capacity(10);
        for (r, fill) in [(rect, outer), (rect.shrink(1.), field)] {
            for (x, y) in [(0., 6.), (3., 3.), (6., 0.)] {
                shapes.push(Shape::rect_filled(r.shrink2(vec2(x, y)), 0, fill));
            }
        }
        for (x, y) in [(1., 7.), (4., 4.), (7., 1.)] {
            shapes.push(Shape::rect_filled(
                Rect::from_min_max(pos2(rect.left() + x, divider), rect.max - vec2(x, y)),
                0,
                footer,
            ));
        }
        ui.painter().set(background, Shape::Vec(shapes));
        ui.painter().hline(
            rect.left() + 1.0..=rect.right() - 1.,
            divider,
            Stroke::new(1_f32, line(ui).color.gamma_multiply(0.48)),
        );
        let end = (rect.width() - 18.) * (0.18 + emphasis * 0.64);
        ui.painter().hline(
            rect.left() + 9.0..=rect.left() + 9. + end,
            rect.top() + 0.5,
            Stroke::new(2_f32, tint.gamma_multiply(0.48 + 0.40 * emphasis)),
        );
        if self.chat.busy && !self.settings.reduced_motion {
            let phase = ui.input(|input| (input.time * 0.46).fract() as f32);
            for i in 0..9 {
                let x = rect.left()
                    + 9.
                    + (rect.width() - 22.) * (phase - 0.012 * i as f32).rem_euclid(1.);
                ui.painter().rect_filled(
                    Rect::from_min_size(pos2(x, rect.top() - 1.), vec2(4., 3.)),
                    0,
                    tint.gamma_multiply(1. - i as f32 * 0.1),
                );
            }
            ui.ctx().request_repaint_after(Duration::from_millis(24));
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            if pixel::button(
                ui,
                if self.chat.pool {
                    Art::Network
                } else {
                    Art::Monitor
                },
                crate::i18n::text("供应商"),
            )
            .clicked()
            {
                self.page = Page::Providers;
            }
            if ui
                .add(
                    crate::widgets::Button::new(if self.chat.pool {
                        crate::i18n::text("聚合")
                    } else {
                        crate::i18n::text("本地")
                    })
                    .frame_when_inactive(false),
                )
                .clicked()
            {
                self.page = Page::Providers;
            }
            self.workspace_picker(ui);
            if !self.chat.entries.is_empty()
                && ui.available_width() > if self.chat.busy && !self.settings.hide_usage {245.} else {175.}
                && pixel::button(
                    ui,
                    Art::Search,
                    tr("查找对话内容 · Ctrl+F", "Find in conversation · Ctrl+F"),
                )
                .clicked()
            {
                self.find.open("");
                ui.ctx().request_repaint();
            }
            if !self.settings.hide_branch
                && !self.tools.branch.is_empty()
                && ui.available_width() > 442.0
            {
                ui.separator();
                ui.label(icon(Icon::GitBranch, 17.0).color(accent(ui)));
                if ui
                    .add(
                        crate::widgets::Button::new(
                            RichText::new(short(&self.tools.branch, 18)).monospace(),
                        )
                        .frame_when_inactive(false),
                    )
                    .clicked()
                {
                    self.open_git();
                }
            }
            if ui.available_width() > if self.chat.busy && !self.settings.hide_usage {296.} else {200.} {
                ui.add_enabled_ui(self.chat.adjustable(), |ui| {
                    if ui
                        .pixel_selectable_label(self.chat.plan_mode, crate::i18n::text("计划模式"))
                        .clicked()
                    {
                        self.chat.plan_mode = !self.chat.plan_mode;
                        self.chat.adjust_live();
                    }
                });
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if self.chat.busy {
                    let tuning = if self.chat.tuning_pending() {
                        Some((tr("同步中…", "Syncing…"),ui.visuals().warn_fg_color))
                    } else {
                        self.chat.tuning.synced.map(|ok| if ok {
                            (tr("设置已同步", "Settings synced"),accent(ui))
                        } else {
                            (tr("同步失败", "Sync failed"),ui.visuals().error_fg_color)
                        })
                    };
                    if let Some((label, color)) = tuning && ui.available_width()>if self.settings.hide_usage {150.} else {270.} {
                        ui.label(RichText::new(label).size(13.).color(color)).on_hover_text(tr(
                            "引擎将在后续请求中使用新设置。已发出的请求和已启动的子代理保留原设置。",
                            "Updates apply to subsequent requests. Current calls and existing subagents keep their settings."));
                    }
                    let width=ui.available_width();
                    if width>if self.settings.hide_usage {90.} else {192.} {
                        let elapsed=elapsed_label(self.chat.since.elapsed().as_secs());
                        let value=if width<330. { elapsed } else if crate::i18n::english() {
                            format!("Working for {elapsed}")
                        } else {
                            format!("已工作 {elapsed}")
                        };
                        ui.label(RichText::new(value).color(muted(ui)).size(14.));
                    }
                    if width > 50. {
                    let (rect, _) = ui.allocate_exact_size(vec2(36.0, 22.0), Sense::hover());
                    for step in 0..3 {
                        let phase = if self.settings.reduced_motion {
                            0.0
                        } else {
                            (ui.input(|input| input.time) as f32 * 7.0 - step as f32 * 0.9).sin()
                        };
                        ui.painter().rect_filled(
                            Rect::from_center_size(
                                rect.center() + vec2((step as f32 - 1.0) * 9.0, -phase * 2.3),
                                Vec2::splat(4.0),
                            ),
                            0,
                            tint.gamma_multiply(0.7 + 0.3 * phase),
                        );
                    }
                    }
                }
                if !self.settings.hide_usage {
                    metrics::context_length(ui,self.chat.usage,self.chat.window);
                }
            });
        });
        if send && self.chat.loading.is_none() && self.chat.has_input() {
            if self.chat.active.cwd.is_empty() {
                self.focus_draft = true;
            }
            let before = self.chat.entries.len();
            self.submit_draft();
            if self.chat.entries.len() > before && self.chat.sending_input() {
                self.find.after_send();
                self.focus_draft = true;
                ui.ctx().data_mut(|d| {
                    d.remove::<eframe::egui::text_edit::TextEditState>(Id::new("draft"))
                });
                ui.ctx()
                    .request_discard("draw local echo and clear the composer together");
                ui.ctx().request_repaint();
            }
            if self.chat.busy || self.chat.draft.is_empty() {
                self.expanded_draft = false;
            }
        }
    }
}
