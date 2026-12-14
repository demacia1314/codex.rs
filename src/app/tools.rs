use super::*;
use crate::config::Routine;
use serde_json::json;
use tokio::process::Command;

#[derive(Default)]
pub(super) struct Tools {
    pub branch: String,
    pub(super) cwd: String,
    status: String,
    pub(super) commit: String,
    pub(super) job: Option<tokio::task::JoinHandle<()>>,
    result: Option<mpsc::Receiver<(String, String)>>,
    pub(super) prompt: String,
    minutes: u64,
    pub running: Option<crate::chat::Chat>,
    report: String,
    pub filter: String,
}

fn now() -> u64 {
    chrono::Local::now().timestamp().max(0) as u64
}

async fn execute(cwd: &str, exe: &str, args: &[&str]) -> String {
    let mut command = Command::new(exe);
    command
        .current_dir(cwd)
        .args(args)
        .creation_flags(0x08000000)
        .kill_on_drop(true)
        .stdin(std::process::Stdio::null());
    match tokio::time::timeout(Duration::from_secs(120), command.output()).await {
        Ok(Ok(output)) => {
            let mut bytes = output.stdout;
            bytes.extend(output.stderr);
            let mut result = String::from_utf8_lossy(&bytes[..bytes.len().min(256 * 1024)])
                .trim_end()
                .to_owned();
            if bytes.len() > 256 * 1024 {
                result.push_str(crate::i18n::text("\n… 输出已截断"));
            }
            if !output.status.success() || result.is_empty() {
                result.push_str(&format!("\n{}", output.status));
            }
            result
        }
        Ok(Err(error)) => error.to_string(),
        Err(_) => crate::i18n::text("执行超时").into(),
    }
}

impl App {
    pub(super) fn extensions(&mut self) {
        if self.chat.waiting("initialize") {
            return;
        }
        if !self.chat.ready {
            self.notice = crate::i18n::text("引擎尚未连接").into();
            return;
        }
        self.chat.refresh_catalog();
    }

    fn start_routine(&mut self, index: usize) {
        if self.tools.running.is_some() {
            return;
        }
        let task = &mut self.settings.routines[index];
        task.next = now() + task.minutes.clamp(5, 43200) * 60;
        let mut chat = Chat::new(&self.ctx, self.gateway.clone(), &self.settings);
        let task = &self.settings.routines[index];
        chat.reset(task.cwd.clone());
        chat.draft = task.prompt.clone();
        chat.pool = task.pool;
        chat.model = task.model.clone();
        self.tools.running = Some(chat);
        self.tools.report.clear();
        self.persist();
    }

    pub(super) fn utilities(&mut self, ctx: &Context) {
        CentralPanel::default()
            .frame(Frame::NONE.inner_margin(26))
            .show(ctx, |ui| {
                let progress = reveal(ctx, self.entered);
                ui.multiply_opacity(progress);
                ui.add_space((1.0 - progress) * 12.0);
                ScrollArea::vertical()
                    .id_salt(self.page as u8)
                    .show(ui, |ui| {
                        if self.page == Page::Plugins {
                            ui.horizontal_wrapped(|ui| {
                                let (slot, _) =
                                    ui.allocate_exact_size(Vec2::splat(30.), Sense::hover());
                                pixel::paint(ui, Art::Plugin, slot.center(), 28., 0.);
                                ui.heading(crate::i18n::text("插件与技能"));
                                if tool(ui, Icon::RefreshCw, crate::i18n::text("重新读取"))
                                    .clicked()
                                {
                                    if self.extensions_ui.tab == "agents.md" {
                                        self.instructions.refresh();
                                    } else {
                                        self.extensions();
                                    }
                                }
                                if self.extensions_ui.tab != "agents.md" {
                                    ui.add(
                                        crate::widgets::TextEdit::singleline(
                                            &mut self.tools.filter,
                                        )
                                        .hint_text(crate::i18n::text("搜索名称"))
                                        .desired_width(150.0),
                                    );
                                }
                            });
                            self.extension_panel(ui);
                        } else {
                            self.routines(ui);
                        }
                    });
            });
    }

    fn routines(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            let (slot, _) = ui.allocate_exact_size(Vec2::splat(30.), Sense::hover());
            pixel::paint(ui, Art::Bot, slot.center(), 28., 0.);
            ui.heading(crate::i18n::text("自动化"));
            ui.small(crate::i18n::text("应用运行期间 · 只读"));
        });
        ui.add_space(12.);
        preferences::section(ui, tr("新建计划", "New schedule"), |ui| {
            if ui
                .pixel_button(if self.chat.active.cwd.is_empty() {
                    crate::i18n::text("选择项目")
                } else {
                    &self.chat.active.cwd
                })
                .clicked()
            {
                self.project();
                self.page = Page::Routines;
            }
            ui.add(
                crate::widgets::TextEdit::multiline(&mut self.tools.prompt)
                    .desired_rows(3)
                    .desired_width(f32::INFINITY)
                    .hint_text(crate::i18n::text("任务内容"))
                    .background_color(surface(ui)),
            );
            ui.horizontal_wrapped(|ui| {
                if self.tools.minutes == 0 {
                    self.tools.minutes = 60;
                }
                ui.label(crate::i18n::text("每隔"));
                ui.add(
                    DragValue::new(&mut self.tools.minutes)
                        .range(5..=43200)
                        .suffix(crate::i18n::text(" 分钟")),
                );
                for (minutes, name) in [
                    (15, tr("15 分钟", "15m")),
                    (60, tr("每小时", "Hourly")),
                    (1440, tr("每天", "Daily")),
                ] {
                    ui.pixel_selectable_value(&mut self.tools.minutes, minutes, name);
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.small(if self.chat.model.is_empty() {
                    crate::i18n::text("默认模型")
                } else {
                    &self.chat.model
                });
                let enabled = !self.tools.prompt.trim().is_empty()
                    && !self.chat.active.cwd.is_empty()
                    && self.chat.ready;
                if ui
                    .add_enabled_ui(enabled, |ui| primary(ui, crate::i18n::text("创建定时任务")))
                    .inner
                    .clicked()
                {
                    self.settings.routines.push(Routine {
                        prompt: std::mem::take(&mut self.tools.prompt),
                        cwd: self.chat.active.cwd.clone(),
                        minutes: self.tools.minutes,
                        next: now() + self.tools.minutes * 60,
                        enabled: true,
                        pool: self.chat.pool,
                        model: self.chat.model.clone(),
                    });
                    self.persist();
                    ui.ctx().request_repaint();
                }
            });
        });
        ui.add_space(8.);
        ui.strong(format!(
            "{}  ·  {}",
            tr("计划列表", "Schedules"),
            self.settings.routines.len()
        ));
        if self.settings.routines.is_empty() {
            crate::widgets::card(ui, |ui| {
                ui.horizontal(|ui| {
                    let (slot, _) = ui.allocate_exact_size(Vec2::splat(34.), Sense::hover());
                    pixel::paint(ui, Art::Clock, slot.center(), 28., 0.);
                    ui.weak(tr(
                        "暂无计划，创建后会在这里显示下次执行时间。",
                        "No schedules yet. Next runs will appear here.",
                    ));
                });
            });
        }
        let mut remove = None;
        let mut run = None;
        let mut changed = false;
        for (index, task) in self.settings.routines.iter_mut().enumerate() {
            crate::widgets::card(ui, |ui| {
                ui.horizontal(|ui| {
                    if ui.pixel_switch(&mut task.enabled, "").changed() {
                        task.next = now() + task.minutes * 60;
                        changed = true;
                    }
                    ui.label(short(&task.prompt, 26))
                        .on_hover_text(&task.prompt);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if tool(ui, Icon::Trash2, crate::i18n::text("删除计划")).clicked() {
                            remove = Some(index);
                        }
                        if ui
                            .add_enabled_ui(self.tools.running.is_none(), |ui| {
                                tool(ui, Icon::Play, crate::i18n::text("立即运行"))
                            })
                            .inner
                            .clicked()
                        {
                            run = Some(index);
                        }
                    });
                });
                let next = if task.enabled {
                    chrono::DateTime::from_timestamp(task.next as i64, 0)
                        .map(|date| {
                            date.with_timezone(&chrono::Local)
                                .format("%m-%d %H:%M")
                                .to_string()
                        })
                        .unwrap_or_default()
                } else {
                    crate::i18n::text("已暂停").into()
                };
                ui.small({
                    if crate::i18n::english() {
                        format!(
                            "{}  ·  {} min  ·  {}",
                            file_name(&task.cwd),
                            task.minutes,
                            next
                        )
                    } else {
                        format!(
                            "{}  ·  {} 分钟  ·  {}",
                            file_name(&task.cwd),
                            task.minutes,
                            next
                        )
                    }
                });
            });
        }
        if let Some(index) = remove {
            self.settings.routines.remove(index);
            changed = true;
        } else if let Some(index) = run {
            self.start_routine(index);
        }
        if changed {
            self.persist();
        }
        if self.tools.running.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(crate::i18n::text("正在运行"));
                if tool(ui, Icon::Square, crate::i18n::text("停止自动化")).clicked() {
                    self.tools.running = None;
                }
            });
        }
        if !self.tools.report.is_empty() {
            ui.heading(crate::i18n::text("上次运行"));
            ui.label(&self.tools.report);
        }
    }

    pub(super) fn dialogs(&mut self, ctx: &Context) {
        self.history_dialog(ctx);
        if let Some(name) = &mut self.nav.rename {
            let mut close = false;
            crate::app::overlay(ctx, Id::new("rename")).show(ctx, |ui| {
                crate::app::dialog_title(ui, Art::Write, crate::i18n::text("重命名会话"));
                ui.add(crate::widgets::TextEdit::singleline(name).desired_width(320.0));
                ui.horizontal(|ui| {
                    if ui.pixel_button(crate::i18n::text("取消")).clicked() {
                        close = true;
                    }
                    if primary(ui, crate::i18n::text("保存")).clicked() && !name.trim().is_empty()
                    {
                        self.chat.rpc(
                            "thread/name/set",
                            json!({"threadId":self.chat.active.id,"name":name.trim()}),
                        );
                        close = true;
                    }
                });
            });
            if close {
                self.nav.rename = None;
            }
        }
        if self.nav.archive {
            crate::app::overlay(ctx, Id::new("archive")).show(ctx, |ui| {
                crate::app::dialog_title(ui, Art::Folder, crate::i18n::text("归档当前会话？"));
                ui.label(short(&self.chat.active.title, 36));
                ui.horizontal(|ui| {
                    if ui.pixel_button(crate::i18n::text("取消")).clicked() {
                        self.nav.archive = false;
                    }
                    if primary(ui, crate::i18n::text("归档")).clicked() {
                        self.chat.busy = true;
                        self.chat
                            .rpc("thread/archive", json!({"threadId":self.chat.active.id}));
                        self.nav.archive = false;
                    }
                });
            });
        }
    }
    pub(super) fn open_git(&mut self) {
        if self.chat.active.cwd.is_empty() {
            self.pick(Pick::Git);
            return;
        }
        self.page = Page::Chat;
        self.nav.git = true;
        self.details = true;
        self.run_command("status");
    }

    pub(super) fn run_command(&mut self, action: &'static str) {
        let cwd = self.chat.active.cwd.clone();
        if cwd.is_empty() || self.tools.job.is_some() {
            return;
        }
        let message = self.tools.commit.trim().to_owned();
        let worktree = self.slash.worktree.trim().to_owned();
        let ctx = self.ctx.clone();
        let (sender, receiver) = mpsc::channel();
        self.tools.result = Some(receiver);
        self.tools.job = Some(tokio::spawn(async move {
            let result = match action {
                "worktree" => {
                    let result = Command::new("git.exe")
                        .current_dir(&cwd)
                        .args(["worktree", "add", "--detach", "--", &worktree, "HEAD"])
                        .creation_flags(0x08000000)
                        .kill_on_drop(true)
                        .stdin(std::process::Stdio::null())
                        .output()
                        .await;
                    match result {
                        Ok(output) if output.status.success() => {
                            let _ = sender.send(("worktree-created".into(), worktree));
                            ctx.request_repaint();
                            return;
                        }
                        Ok(output) => String::from_utf8_lossy(&output.stderr).into_owned(),
                        Err(error) => error.to_string(),
                    }
                }
                "commit" => execute(&cwd, "git.exe", &["commit", "-m", &message]).await,
                "branch" => {
                    let query = Command::new("git.exe")
                        .current_dir(&cwd)
                        .args(["--no-optional-locks", "branch", "--show-current"])
                        .creation_flags(0x08000000)
                        .kill_on_drop(true)
                        .stdin(std::process::Stdio::null())
                        .output();
                    match tokio::time::timeout(Duration::from_secs(10), query).await {
                        Ok(Ok(output)) if output.status.success() => {
                            String::from_utf8_lossy(&output.stdout).trim().to_owned()
                        }
                        _ => String::new(),
                    }
                }
                _ => {
                    let status = execute(
                        &cwd,
                        "git.exe",
                        &[
                            "--no-optional-locks",
                            "-c",
                            "core.quotepath=false",
                            "status",
                            "--short",
                            "--branch",
                        ],
                    )
                    .await;
                    if status.starts_with("##") {
                        let diff = execute(
                            &cwd,
                            "git.exe",
                            &[
                                "--no-optional-locks",
                                "diff",
                                "--no-ext-diff",
                                "--no-textconv",
                                "HEAD",
                                "--",
                            ],
                        )
                        .await;
                        if crate::i18n::english() {
                            format!("{status}\n\nTracked changes · HEAD\n{diff}")
                        } else {
                            format!("{status}\n\n已跟踪的更改 · HEAD\n{diff}")
                        }
                    } else {
                        status
                    }
                }
            };
            let _ = sender.send((action.to_owned(), result));
            ctx.request_repaint();
        }));
    }

    pub(super) fn update_tools(&mut self, ctx: &Context) {
        if self.tools.cwd != self.chat.active.cwd {
            if let Some(job) = self.tools.job.take() {
                job.abort();
            }
            self.tools.result = None;
            self.tools.status.clear();
            self.tools.branch.clear();
            self.tools.commit.clear();
            self.tools.cwd = self.chat.active.cwd.clone();
            self.run_command(if self.nav.git { "status" } else { "branch" });
        }
        if let Some(receiver) = &self.tools.result
            && let Ok((action, result)) = receiver.try_recv()
        {
            self.tools.result = None;
            self.tools.job = None;
            match action.as_str() {
                "worktree" => self.notice = result,
                "worktree-created" => {
                    if !self.settings.projects.contains(&result) {
                        self.settings.projects.insert(0, result.clone());
                        if !self.edit.projects.contains(&result) {
                            self.edit.projects.insert(0, result.clone());
                        }
                        self.persist();
                    }
                    if !self.chat.busy && self.chat.draft.is_empty() && self.chat.images.is_empty()
                    {
                        self.new_chat(result);
                    } else {
                        self.notice =
                            format!("{} · {result}", tr("工作树已创建", "Worktree created"));
                    }
                }
                "branch" => self.tools.branch = result,
                "status" => {
                    if let Some(branch) = result
                        .strip_prefix("## ")
                        .and_then(|value| value.lines().next())
                    {
                        self.tools.branch = branch.split("...").next().unwrap_or_default().into();
                    }
                    self.tools.status = result;
                }
                _ => {
                    self.notice = result;
                    self.tools.commit.clear();
                    self.run_command("status");
                }
            }
        }
        if let Some(chat) = &mut self.tools.running {
            chat.poll(ctx);
            while !chat.approvals.is_empty() {
                chat.approve(false);
            }
            if !chat.error.is_empty() {
                self.tools.report = chat.error.clone();
                self.tools.running = None;
            } else if chat.ready && !chat.busy {
                if chat.active.id.is_empty() {
                    chat.send();
                } else {
                    self.tools.report = chat
                        .entries
                        .iter()
                        .rev()
                        .find(|item| !item.user && item.label.is_empty())
                        .map(|item| item.body.clone())
                        .unwrap_or_else(|| crate::i18n::text("已结束").into());
                    self.tools.running = None;
                    self.chat.list(false);
                }
            }
        }
        let time = now();
        if let Some(next) = self
            .settings
            .routines
            .iter()
            .filter(|item| item.enabled)
            .map(|item| item.next)
            .min()
        {
            ctx.request_repaint_after(Duration::from_secs(next.saturating_sub(time).max(1)));
            if self.tools.running.is_none()
                && next <= time
                && let Some(index) = self
                    .settings
                    .routines
                    .iter()
                    .position(|item| item.enabled && item.next == next)
            {
                self.start_routine(index);
            }
        }
    }

    pub(super) fn git_panel(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label(icon(Icon::GitBranch, 17.0).color(accent(ui)));
            crate::app::dialog_title(ui, Art::Network, "Git");
            if tool(ui, Icon::RefreshCw, crate::i18n::text("刷新状态")).clicked() {
                self.run_command("status");
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if tool(ui, Icon::X, crate::i18n::text("收起")).clicked() {
                    self.details = false;
                }
            });
        });
        ui.separator();
        if ui
            .pixel_button(tr("按文件查看与暂存", "Review and stage files"))
            .clicked()
        {
            self.changes.open(ui.ctx(), &self.chat.active.cwd);
        }
        ScrollArea::both()
            .max_height(ui.available_height() * 0.50)
            .show(ui, |ui| {
                ui.monospace(&self.tools.status);
            });
        ui.separator();
        ui.add(
            crate::widgets::TextEdit::multiline(&mut self.tools.commit)
                .hint_text(crate::i18n::text("提交说明"))
                .desired_rows(3),
        );
        if ui
            .add_enabled(
                self.tools.job.is_none()
                    && !self.tools.commit.trim().is_empty()
                    && self.tools.status.starts_with("##"),
                crate::widgets::Button::new(crate::i18n::text("提交已暂存的更改")),
            )
            .clicked()
        {
            self.run_command("commit");
        }
        if ui
            .pixel_button(crate::i18n::text("审查工作区更改"))
            .clicked()
        {
            self.chat.draft = "/review".into();
            self.focus_draft = true;
            self.details = false;
        }
    }
}
