use super::*;
use serde_json::json;

#[derive(Default)]
pub(super) struct Palette {
    index: usize,
    query: String,
    hidden: bool,
    pub dialog: String,
    pub raw: bool,
    pub(super) worktree: String,
    import_selection: Vec<usize>,
    import_cursor: bool,
    side_source: String,
    side_prompt: String,
    review_kind: usize,
    review_input: String,
    stop_process: Option<String>,
    preset_slot: usize,
    preset_body: String,
}

const NATIVE: &[(&str, &str, &str)] = &[
    ("plan", "切换计划模式", "Toggle plan mode"),
    ("goal", "设置或管理目标", "Set or manage a goal"),
    (
        "review",
        "审查工作区、分支或提交",
        "Review workspace, branch or commit",
    ),
    ("compact", "压缩上下文", "Compact context"),
    (
        "recap",
        "在临时会话总结当前对话",
        "Summarize in a side chat",
    ),
    (
        "debug-config",
        "配置来源与策略限制",
        "Configuration layers and policies",
    ),
    (
        "presets",
        "管理常用提示词和命令",
        "Manage prompt and command presets",
    ),
    ("exit", "退出 codex.rs", "Exit codex.rs"),
    ("quit", "退出 codex.rs", "Exit codex.rs"),
    ("plugins", "查看和安装插件", "Browse and install plugins"),
    ("skills", "管理技能", "Manage skills"),
    ("mcp", "查看工具与授权", "MCP tools and authorization"),
    ("apps", "连接器", "Connectors"),
    ("hooks", "查看钩子", "Inspect hooks"),
    ("model", "切换模型", "Switch model"),
    ("reasoning", "推理强度", "Reasoning effort"),
    ("fast", "切换快速服务层级", "Toggle fast tier"),
    ("ultrafast", "切换极速服务层级", "Toggle Ultrafast tier"),
    ("persistent", "持续执行任务", "Use Persistent mode"),
    ("permissions", "调整沙箱权限", "Change permissions"),
    (
        "setup-default-sandbox",
        "检查和配置 Windows 沙箱",
        "Check and set up the Windows sandbox",
    ),
    ("status", "会话与配额", "Session and rate limits"),
    ("usage", "账号用量", "Account usage"),
    ("memories", "记忆设置与摘要", "Memory settings and summary"),
    ("side", "临时分支对话", "Temporary side chat"),
    ("btw", "临时分支对话", "Temporary side chat"),
    ("fork", "分支对话", "Fork chat"),
    ("new", "同一目录开始新对话", "New chat here"),
    ("chat", "新建无项目对话", "New chat without a project"),
    ("clear", "清屏并新建对话", "Start fresh"),
    ("resume", "搜索历史对话", "Search chats"),
    ("project", "选择项目", "Choose project"),
    ("local", "选择本地目录", "Select local folder"),
    ("pin", "切换置顶", "Toggle pin"),
    ("rename", "重命名会话", "Rename chat"),
    ("archive", "归档会话", "Archive chat"),
    (
        "archived",
        "查找和恢复归档会话",
        "Search and restore archived chats",
    ),
    ("search", "搜索本地会话正文", "Search local chats"),
    ("find", "在当前聊天中查找", "Find in this chat"),
    ("copy", "复制最近回复", "Copy latest answer"),
    ("diff", "查看工作区更改", "Review workspace diff"),
    ("init", "生成 AGENTS.md", "Generate AGENTS.md"),
    ("mention", "选择文件", "Mention a file"),
    ("export", "导出对话为 Markdown", "Export as Markdown"),
    ("files", "按文件名打开项目预览", "Browse project files"),
    ("grep", "搜索项目文件内容", "Search inside project files"),
    (
        "drafts",
        "找回未发送或已保存的内容",
        "Recover recent or saved drafts",
    ),
    ("ps", "管理后台终端", "Manage background terminals"),
    ("stop", "停止后台终端", "Stop background terminals"),
    ("pwd", "当前目录", "Working directory"),
    ("cwd", "当前目录", "Working directory"),
    ("theme", "切换深浅主题", "Switch theme"),
    ("config", "客户端设置", "Client settings"),
    ("terminal", "打开或收起终端", "Toggle terminal"),
    ("app", "查看当前应用和引擎", "About this app and engine"),
    ("login", "登录 ChatGPT", "Sign in with ChatGPT"),
    ("worktree", "创建 Git 工作树", "Create a Git worktree"),
    ("keymap", "查看快捷键", "View keyboard shortcuts"),
    ("statusline", "自定义状态栏", "Customize the status bar"),
    ("title", "设置窗口标题", "Customize the window title"),
    (
        "import",
        "导入其他工具的配置",
        "Import settings from other tools",
    ),
    ("agents", "切换会话", "Switch chats"),
    (
        "subagents",
        "查看或请求子代理协作",
        "Browse or request subagents",
    ),
    ("delete", "永久删除会话", "Delete chat permanently"),
    ("feedback", "保存本地诊断包", "Save diagnostic ZIP"),
    ("experimental", "实验性功能", "Experimental features"),
    ("logout", "退出 Codex 登录", "Sign out of Codex"),
    ("raw", "切换原文显示", "Toggle raw transcript"),
    ("warnings", "查看引擎警告", "View engine warnings"),
    ("cd", "切换会话目录", "Change working directory"),
];

const UNAVAILABLE: &[&str] = &[
    "ide",
    "vim",
    "approve",
    "daybreak",
    "voice",
    "pets",
    "tui",
    "daemon",
    "cloud",
    "cloud-environment",
    "ide-context",
    "pet",
];

fn options(query: &str, skills: &[(String, String, String)]) -> Vec<(String, String)> {
    let mut items = vec![];
    if query.contains(char::is_whitespace) {
        return items;
    }
    let Some(prefix) = query
        .chars()
        .next()
        .filter(|prefix| matches!(prefix, '/' | '$'))
    else {
        return items;
    };
    let filter = query[1..].to_ascii_lowercase();
    if prefix == '/' {
        for &(name, zh, en) in NATIVE {
            if name.starts_with(&filter) {
                items.push((format!("/{name}"), tr(zh, en).to_owned()));
            }
        }
        for name in UNAVAILABLE.iter().filter(|name| name.starts_with(&filter)) {
            items.push((format!("/{name}"), tr("暂不可用", "Unavailable").into()));
        }
    }
    for (name, _, path) in skills {
        if name.to_ascii_lowercase().starts_with(&filter) {
            items.push((format!("${name}"), path.clone()));
        }
    }
    items.sort_by_key(|(name, _)| !name.eq_ignore_ascii_case(query));
    items
}

pub(super) fn effort_name(value: &str) -> &str {
    match value {
        "" => tr("自动", "Auto"),
        "none" => tr("无", "None"),
        "minimal" => tr("最低", "Minimal"),
        "low" => tr("低", "Low"),
        "medium" => tr("中", "Medium"),
        "high" => tr("高", "High"),
        "xhigh" => tr("极高", "Extra high"),
        "ultra" => tr("超高", "Ultra"),
        "max" => tr("最高", "Max"),
        "persistent" => tr("持续", "Persistent"),
        other => other,
    }
}

impl App {
    fn switch_speed(&mut self, ultra: bool, action: &str) -> bool {
        let offer = self.chat.offered_tier(ultra);
        if !matches!(action, "" | "on" | "off") {
            self.notice = if ultra {
                "/ultrafast [on|off]"
            } else {
                "/fast [on|off]"
            }
            .into();
            return false;
        }
        if action == "off"
            || action.is_empty() && offer.is_some() && self.chat.tier.as_deref() == offer
        {
            self.chat.tier = Some("default".into());
            self.notice = tr("已切换到标准速度。", "Standard speed enabled.").into();
            return true;
        }
        let Some(offer) = offer else {
            self.notice = tr(
                "当前账号与模型未提供该速度档位，已保留草稿。",
                "This tier is unavailable for the current account and model. Draft kept.",
            )
            .into();
            return false;
        };
        self.chat.tier = Some(offer.into());
        self.notice = format!(
            "{} · {}",
            if ultra { "Ultrafast" } else { "Fast" },
            tr("可能增加用量", "May increase usage")
        );
        true
    }

    pub(super) fn speed_picker(&mut self, ui: &mut Ui) {
        if self.chat.offered_tier(false).is_none() && self.chat.offered_tier(true).is_none() {
            return;
        }
        ui.separator();
        ui.weak(tr(
            "速度 · 加速可能增加用量",
            "Speed · Faster tiers may increase usage",
        ));
        ui.horizontal_wrapped(|ui| {
            if ui
                .pixel_selectable_label(
                    matches!(self.chat.tier.as_deref(), None | Some("default")),
                    tr("标准", "Standard"),
                )
                .clicked()
            {
                self.switch_speed(false, "off");
                ui.close();
            }
            for (ultra, name) in [(false, "Fast"), (true, "Ultrafast")] {
                if let Some(id) = self.chat.offered_tier(ultra)
                    && ui
                        .pixel_selectable_label(self.chat.tier.as_deref() == Some(id), name)
                        .clicked()
                {
                    self.switch_speed(ultra, "on");
                    ui.close();
                }
            }
        });
    }

    pub(super) fn effort_picker(&mut self, ui: &mut Ui) {
        for value in std::iter::once(String::new()).chain(self.chat.levels()) {
            if ui
                .pixel_selectable_label(self.chat.effort == value, effort_name(&value))
                .clicked()
            {
                if value == "persistent" {
                    self.notice = tr(
                        "持续模式可能消耗更多用量。",
                        "Persistent mode may increase usage.",
                    )
                    .into();
                }
                self.chat.effort = value;
                ui.close();
            }
        }
        self.speed_picker(ui);
    }

    pub(super) fn goal_strip(&mut self, ui: &mut Ui) {
        let Some(objective) = self.chat.goal["objective"].as_str().map(str::to_owned) else {
            return;
        };
        let status = self.chat.goal["status"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let active = status == "active";
        ui.horizontal_wrapped(|ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::hover());
            pixel::paint(ui, Art::Star, rect.center(), 22.0, 0.0);
            ui.strong(short(
                &objective,
                ((ui.available_width() - 250.0) / 15.0).max(8.0) as usize,
            ))
            .on_hover_text(&objective);
            let status_label = match status.as_str() {
                "active" => tr("进行中", "Active"),
                "paused" => tr("已暂停", "Paused"),
                "complete" => tr("已完成", "Complete"),
                "blocked" => tr("受阻", "Blocked"),
                "usageLimited" => tr("达到用量限制", "Usage limit"),
                "budgetLimited" => tr("达到预算限制", "Budget limit"),
                other => other,
            };
            ui.small(format!(
                "{status_label} · {} tokens",
                self.chat.goal["tokensUsed"].as_u64().unwrap_or_default()
            ));
            ui.add_enabled_ui(
                self.chat.ready
                    && !self.chat.goal_pending
                    && (!self.chat.busy || !self.chat.turn.is_empty()),
                |ui| {
                    if status != "complete"
                        && ui
                            .pixel_button(if active {
                                tr("暂停", "Pause")
                            } else {
                                tr("恢复", "Resume")
                            })
                            .clicked()
                    {
                        self.chat
                            .goal_action(if active { "pause" } else { "resume" });
                    }
                    if !self.chat.busy
                        && self.chat.draft.is_empty()
                        && ui.pixel_button(tr("编辑", "Edit")).clicked()
                    {
                        self.chat.draft = format!("/goal {objective}");
                        self.focus_draft = true;
                    }
                    if ui.pixel_button(tr("清除", "Clear")).clicked() {
                        self.chat.goal_action("clear");
                    }
                },
            );
        });
    }

    fn worktree_panel(&mut self, ui: &mut Ui) -> bool {
        if self.chat.active.cwd.is_empty() {
            ui.label(tr("请先选择 Git 项目。", "Select a Git project first."));
            return false;
        }
        ui.label(&self.chat.active.cwd);
        ui.label(tr("从 HEAD 创建独立工作树，使用分离头指针。不会复制未提交的更改。完成后在新目录开始只读对话。", "Create a detached worktree from HEAD without uncommitted changes. Start a read-only chat there when ready."));
        ui.add(
            crate::widgets::TextEdit::singleline(&mut self.slash.worktree)
                .desired_width(f32::INFINITY),
        );
        let path = std::path::Path::new(self.slash.worktree.trim());
        if !path.is_absolute() || !matches!(path.try_exists(), Ok(false)) {
            ui.small(tr(
                "请填写尚不存在的绝对路径。",
                "Enter an absolute path that does not exist.",
            ));
            return false;
        }
        if ui
            .add_enabled(
                self.tools.job.is_none() && !self.chat.busy,
                crate::widgets::Button::new(tr("确认创建", "Create worktree")),
            )
            .clicked()
        {
            self.run_command("worktree");
            return true;
        }
        false
    }

    fn import_panel(&mut self, ui: &mut Ui) {
        if self.chat.waiting("externalAgentConfig/detect")
            || self.chat.waiting("externalAgentConfig/import")
            || self.chat.import_id.is_some()
        {
            ui.spinner();
            return;
        }
        ui.label(tr("检测本机用户目录和当前项目中的配置。导入前请确认来源可信，钩子和 MCP 可能执行程序。", "Scan your home and current project. Only import trusted settings. Hooks and MCP servers can run programs."));
        ui.horizontal(|ui| {
            for (cursor, label) in [(false, "Claude Code"), (true, "Cursor")] {
                if ui
                    .pixel_selectable_label(self.slash.import_cursor == cursor, label)
                    .clicked()
                {
                    self.slash.import_cursor = cursor;
                    self.slash.import_selection.clear();
                    self.chat.import_result = serde_json::Value::Null;
                }
            }
        });
        let source = if self.slash.import_cursor {
            "cursor"
        } else {
            "claude"
        };
        if ui
            .pixel_button(tr("检测可导入项", "Detect settings"))
            .clicked()
        {
            self.slash.import_selection.clear();
            self.chat.import_result = serde_json::Value::Null;
            let cwds: Vec<_> = std::iter::once(&self.chat.active.cwd)
                .filter(|cwd| !cwd.is_empty())
                .collect();
            self.chat.rpc(
                "externalAgentConfig/detect",
                json!({"includeHome":true,"cwds":cwds,"migrationSource":source}),
            );
            return;
        }
        if let Some(results) = self.chat.import_result["itemTypeResults"].as_array() {
            for result in results {
                ui.label(format!(
                    "{}  ·  {} {}",
                    result["itemType"].as_str().unwrap_or_default(),
                    result["successes"].as_array().map_or(0, Vec::len),
                    tr("项成功", "imported")
                ));
                for failure in result["failures"].as_array().into_iter().flatten() {
                    ui.colored_label(
                        ui.visuals().error_fg_color,
                        failure["message"].as_str().unwrap_or_default(),
                    );
                }
            }
        }
        let Some(items) = self.chat.import_result["items"].as_array() else {
            return;
        };
        if items.is_empty() {
            ui.small(tr("没有可导入项。", "Nothing to import."));
        }
        for (index, item) in items.iter().enumerate() {
            let selected = self.slash.import_selection.contains(&index);
            let label = format!(
                "{} · {}",
                item["itemType"].as_str().unwrap_or_default(),
                item["description"].as_str().unwrap_or_default()
            );
            if ui.pixel_selectable_label(selected, label).clicked() {
                if selected {
                    self.slash.import_selection.retain(|value| *value != index);
                } else {
                    self.slash.import_selection.push(index);
                }
            }
            if let Some(cwd) = item["cwd"].as_str() {
                ui.small(cwd);
            }
        }
        if !self.slash.import_selection.is_empty()
            && ui
                .pixel_button(tr("确认导入选中项", "Import selected items"))
                .clicked()
        {
            let selected: Vec<_> = self
                .slash
                .import_selection
                .iter()
                .filter_map(|index| items.get(*index))
                .collect();
            self.chat.rpc(
                "externalAgentConfig/import",
                json!({"migrationItems":selected,"migrationSource":source}),
            );
            self.slash.import_selection.clear();
        }
    }

    fn report_view(&mut self, ui: &mut Ui, name: &str) {
        if name == "status" {
            ui.strong(self.chat.effective_model());
            ui.label(&self.chat.active.cwd);
            ui.monospace(&self.chat.active.id);
            ui.label(format!(
                "{} · {} · {} / {} tokens",
                self.chat.access.label(),
                effort_name(&self.chat.effort),
                self.chat.usage,
                self.chat.window
            ));
            if let Some(actual) = self.chat.engine_access {
                ui.small(format!(
                    "{} · {}",
                    tr("引擎上次生效权限", "Last confirmed engine permissions"),
                    actual.label()
                ));
            }
            if let Some(tier) = &self.chat.tier {
                ui.small(format!("Tier · {tier}"));
            }
        }
        if name == "memories" {
            ui.horizontal(|ui| {
                for (setting, title) in [
                    ("on", tr("启用记忆", "Enable memories")),
                    ("off", tr("停用记忆", "Disable memories")),
                ] {
                    if !self.chat.busy && ui.pixel_button(title).clicked() {
                        self.chat.draft = format!("/memories {setting}");
                        self.submit_draft();
                    }
                }
            });
        }
        if !self.chat.error.is_empty() {
            return;
        }
        let report = &self.chat.report;
        let mut terminate = None;
        let mut refresh = false;
        if report.is_null() {
            ui.spinner();
            return;
        }
        if report == &json!({}) {
            ui.label(tr("操作已完成", "Done"));
            return;
        }
        if name == "usage" {
            let summary = &report["summary"];
            if let Some(tokens) = summary["lifetimeTokens"].as_u64() {
                ui.strong(format!(
                    "{} · {tokens} tokens",
                    tr("累计用量", "Lifetime usage")
                ));
            }
            for day in report["dailyUsageBuckets"]
                .as_array()
                .into_iter()
                .flatten()
                .rev()
                .take(7)
            {
                ui.label(format!(
                    "{}    {} tokens",
                    day["startDate"].as_str().unwrap_or_default(),
                    day["tokens"]
                ));
            }
        }
        if name == "status" {
            for key in ["primary", "secondary"] {
                let window = &report["rateLimits"][key];
                if let Some(used) = window["usedPercent"].as_f64() {
                    let minutes = window["windowDurationMins"].as_u64().unwrap_or_default();
                    ui.label(format!("{minutes} min · {} {used:.0}%", tr("已用", "Used")));
                    ui.add(ProgressBar::new((used as f32 / 100.0).clamp(0.0, 1.0)));
                }
            }
        }
        if name == "memories" {
            ui.label(
                report["summary"]
                    .as_str()
                    .unwrap_or(tr("没有可用的记忆摘要。", "No memory summary available.")),
            );
        }
        if name == "ps" {
            let items = report["data"].as_array();
            if items.is_none_or(Vec::is_empty) {
                ui.label(tr(
                    "没有运行中的后台终端。",
                    "No running background terminals.",
                ));
            }
            let locked = self.chat.waiting("process/refresh")
                || self.chat.waiting("thread/backgroundTerminals/terminate")
                || self.chat.waiting("thread/backgroundTerminals/list");
            for item in items.into_iter().flatten() {
                let Some(id) = item["processId"].as_str() else {
                    continue;
                };
                ui.push_id(id, |ui| {
                    ui.separator();
                    ui.monospace(item["command"].as_str().unwrap_or_default());
                    ui.weak(item["cwd"].as_str().unwrap_or_default());
                    ui.horizontal_wrapped(|ui| {
                        ui.label(format!("ID · {id}"));
                        if let Some(pid) = item["osPid"].as_u64() {
                            ui.weak(format!("PID {pid}"));
                        }
                        if let Some(cpu) = item["cpuPercent"].as_f64() {
                            ui.weak(format!("CPU {cpu:.1}%"));
                        }
                        if let Some(kb) = item["rssKb"].as_u64() {
                            ui.weak(format!("{:.1} MiB", kb as f64 / 1024.0));
                        }
                        if !locked && self.slash.stop_process.as_deref() == Some(id) {
                            if ui
                                .pixel_small_button(tr("确认结束", "Confirm stop"))
                                .clicked()
                            {
                                terminate = Some(id.to_owned());
                            }
                            if ui.pixel_small_button(tr("取消", "Cancel")).clicked() {
                                self.slash.stop_process = None;
                            }
                        } else if !locked
                            && ui
                                .pixel_small_button(tr("结束此进程", "Stop process"))
                                .clicked()
                        {
                            self.slash.stop_process = Some(id.to_owned());
                        }
                    });
                });
            }
            if !locked
                && ui
                    .pixel_button(tr("刷新进程", "Refresh processes"))
                    .clicked()
            {
                refresh = true;
            }
        }
        ui.collapsing(tr("引擎返回详情", "Engine details"), |ui| {
            ui.add(
                Label::new(
                    RichText::new(serde_json::to_string_pretty(report).unwrap_or_default())
                        .monospace(),
                )
                .wrap()
                .selectable(true),
            );
        });
        if let Some(pid) = terminate {
            self.slash.stop_process = None;
            self.chat.rpc(
                "thread/backgroundTerminals/terminate",
                json!({"threadId":self.chat.active.id,"processId":pid}),
            );
        } else if refresh {
            self.slash.stop_process = None;
            self.chat.list_processes();
        }
    }

    fn preset_panel(&mut self, ui: &mut Ui) -> bool {
        ui.label(tr("选择编号。填入后按回车执行，权限变更仍需按原流程确认。", "Choose a slot. Press Enter after inserting to run it. Permission confirmations still apply."));
        ui.horizontal_wrapped(|ui| {
            for (index, preset) in self.settings.presets.iter().enumerate() {
                let title = format!("{}{}", index + 1, if preset.is_empty() { "" } else { " ·" });
                if ui
                    .pixel_selectable_label(self.slash.preset_slot == index, title)
                    .on_hover_text(preset)
                    .clicked()
                {
                    self.slash.preset_slot = index;
                    self.slash.preset_body.clone_from(preset);
                }
            }
        });
        ui.add(
            crate::widgets::TextEdit::multiline(&mut self.slash.preset_body)
                .desired_rows(4)
                .desired_width(f32::INFINITY),
        );
        ui.horizontal_wrapped(|ui| {
            if ui.pixel_button(tr("当前模型", "Current model")).clicked() {
                self.slash.preset_body = format!("/model {}", self.chat.effective_model());
            }
            if ui
                .pixel_button(tr("当前权限", "Current permissions"))
                .clicked()
            {
                self.slash.preset_body = format!("/permissions {}", self.chat.access.sandbox());
            }
        });
        let index = self.slash.preset_slot;
        ui.horizontal_wrapped(|ui| {
            let value = self.slash.preset_body.trim();
            if ui
                .add_enabled(
                    self.settings.presets[index] != value,
                    crate::widgets::Button::new(if value.is_empty() {
                        tr("清空此项", "Clear slot")
                    } else {
                        tr("保存到此项", "Save slot")
                    }),
                )
                .clicked()
            {
                self.settings.presets[index] = value.to_owned();
                self.persist();
            }
            if ui
                .add_enabled(
                    !self.slash.preset_body.trim().is_empty(),
                    crate::widgets::Button::new(tr("填入对话", "Insert in chat")),
                )
                .clicked()
            {
                self.chat.draft = self.slash.preset_body.trim().to_owned();
                return true;
            }
            false
        })
        .inner
    }

    fn command_panel(&mut self, ui: &mut Ui, name: &str) -> bool {
        match name {
            "app" => {
                ui.strong(format!("codex.rs  v{}", crate::update::VERSION));
                ui.label(format!(
                    "{} · {}",
                    tr("内置 Rust 引擎", "Built-in Rust engine"),
                    self.engine_status()
                ));
                if ui.pixel_button(tr("打开设置", "Open settings")).clicked() {
                    self.page = Page::Settings;
                    return true;
                }
            }
            "import" => self.import_panel(ui),
            "worktree" => return self.worktree_panel(ui),
            "keymap" => preferences::shortcuts(ui),
            "statusline" => {
                if ui
                    .pixel_selectable_label(
                        !self.settings.hide_branch,
                        tr("Git 分支", "Git branch"),
                    )
                    .clicked()
                {
                    self.settings.hide_branch = !self.settings.hide_branch;
                    self.persist();
                }
                if ui
                    .pixel_selectable_label(
                        !self.settings.hide_usage,
                        tr("上下文用量", "Context usage"),
                    )
                    .clicked()
                {
                    self.settings.hide_usage = !self.settings.hide_usage;
                    self.persist();
                }
            }
            "title" => {
                if ui
                    .pixel_selectable_label(!self.settings.show_chat_title, "codex.rs")
                    .clicked()
                {
                    self.settings.show_chat_title = false;
                    self.persist();
                }
                if ui
                    .pixel_selectable_label(
                        self.settings.show_chat_title,
                        tr("对话标题 · codex.rs", "Chat title · codex.rs"),
                    )
                    .clicked()
                {
                    self.settings.show_chat_title = true;
                    self.persist();
                }
            }
            "setup-default-sandbox" => {
                if self.chat.waiting("windowsSandbox/readiness")
                    || self.chat.sandbox_status == "starting"
                {
                    ui.spinner();
                    ui.label(tr(
                        "正在等待引擎确认沙箱状态。",
                        "Waiting for the engine to confirm sandbox status.",
                    ));
                } else if self.chat.sandbox_status == "ready" {
                    ui.label(tr("Windows 沙箱已就绪。", "The Windows sandbox is ready."));
                } else if matches!(
                    self.chat.sandbox_status.as_str(),
                    "notConfigured" | "updateRequired"
                ) {
                    ui.strong(if self.chat.sandbox_status == "updateRequired" {
                        tr("沙箱需要更新", "Sandbox update required")
                    } else {
                        tr("尚未配置沙箱", "Sandbox not configured")
                    });
                    ui.label(tr("将调用官方引擎配置系统沙箱。Windows 可能请求管理员批准，聊天权限保持不变。", "The engine will configure the system sandbox. Windows may request administrator approval. Chat permissions stay unchanged."));
                    if ui
                        .add_enabled(
                            self.chat.ready && !self.chat.busy,
                            crate::widgets::Button::new(tr(
                                "确认配置 Windows 沙箱",
                                "Confirm Windows sandbox setup",
                            )),
                        )
                        .clicked()
                    {
                        self.chat.sandbox_status = "starting".into();
                        let cwd =
                            (!self.chat.active.cwd.is_empty()).then_some(&self.chat.active.cwd);
                        self.chat.rpc(
                            "windowsSandbox/setupStart",
                            json!({"mode":"elevated","cwd":cwd}),
                        );
                    }
                } else if self.chat.ready
                    && ui.pixel_button(tr("重新检查", "Check again")).clicked()
                {
                    self.chat.error.clear();
                    self.chat
                        .rpc("windowsSandbox/readiness", serde_json::Value::Null);
                }
            }
            "presets" => return self.preset_panel(ui),
            "quit" | "exit" => {
                ui.label(tr(
                    "退出将关闭所有内置终端，并中止本地运行中的工作。",
                    "Exiting closes all embedded terminals and interrupts local tasks.",
                ));
                if ui.pixel_button(tr("确认退出", "Confirm exit")).clicked() {
                    ui.ctx().send_viewport_cmd(ViewportCommand::Close);
                    return true;
                }
            }
            "debug-config" => {
                ui.label(tr(
                    "按优先级从低到高排列。隐藏配置值和凭据。",
                    "Lowest precedence first. Configuration values and credentials are hidden.",
                ));
                if self.chat.waiting("config/read") || self.chat.waiting("configRequirements/read")
                {
                    ui.spinner();
                }
                for (name, path, enabled) in self.chat.catalog.layers.iter().rev() {
                    ui.horizontal_wrapped(|ui| {
                        ui.strong(name);
                        ui.small(if *enabled {
                            tr("已启用", "Enabled")
                        } else {
                            tr("已停用", "Disabled")
                        });
                    });
                    if !path.is_empty() {
                        ui.label(path);
                    }
                }
                ui.separator();
                ui.strong(tr("托管策略", "Managed policy"));
                if self
                    .chat
                    .report
                    .as_object()
                    .is_some_and(|report| !report.is_empty())
                {
                    ui.add(
                        Label::new(
                            RichText::new(
                                serde_json::to_string_pretty(&self.chat.report).unwrap_or_default(),
                            )
                            .monospace(),
                        )
                        .wrap(),
                    );
                } else if self.chat.report.is_object() {
                    ui.label(tr("无已配置的限制。", "No configured restrictions."));
                }
            }
            "review" => {
                let choices = [
                    tr("未提交的更改", "Uncommitted changes"),
                    tr("对比基准分支", "Compare with base branch"),
                    tr("指定提交", "Review commit"),
                    tr("自定义审查", "Custom review"),
                ];
                for (index, title) in choices.iter().enumerate() {
                    if ui
                        .pixel_selectable_label(self.slash.review_kind == index, *title)
                        .clicked()
                    {
                        self.slash.review_kind = index;
                        self.slash.review_input.clear();
                    }
                }
                let kind = self.slash.review_kind;
                if kind != 0 {
                    let hint = match kind {
                        1 => "main",
                        2 => "Commit SHA",
                        _ => tr("审查重点", "Review instructions"),
                    };
                    ui.add(
                        crate::widgets::TextEdit::singleline(&mut self.slash.review_input)
                            .hint_text(hint)
                            .desired_width(f32::INFINITY),
                    );
                }
                let valid = kind == 0 || !self.slash.review_input.trim().is_empty();
                if ui
                    .add_enabled(
                        valid && !self.chat.busy,
                        crate::widgets::Button::new(tr("开始审查", "Start review")),
                    )
                    .clicked()
                {
                    let prefix = ["uncommitted", "base ", "commit ", "custom "][kind];
                    self.chat.draft = format!("/review {prefix}{}", self.slash.review_input.trim());
                    self.submit_draft();
                    return true;
                }
            }
            "warnings" => {
                if self.chat.warnings.is_empty() {
                    ui.label(tr("当前没有警告。", "No warnings."));
                }
                for warning in self.chat.warnings.iter().rev() {
                    ui.label(warning);
                    ui.separator();
                }
            }
            "model" => {
                self.model_picker(ui, false);
                ui.separator();
                self.effort_picker(ui);
            }
            "reasoning" => self.effort_picker(ui),
            "permissions" => {
                use crate::engine::Access;
                for mode in [Access::ReadOnly, Access::Workspace, Access::Full] {
                    if ui
                        .pixel_selectable_label(self.chat.access == mode, mode.label())
                        .clicked()
                    {
                        self.choose_access(mode);
                        return true;
                    }
                }
            }
            "agents" | "subagents" => {
                let children = name == "subagents";
                if !self.chat.preview_agent.is_empty() {
                    ui.horizontal(|ui| {
                        if ui.pixel_button(tr("返回列表", "Back to list")).clicked() {
                            self.chat.clear_agent_preview();
                        } else if ui.pixel_button(tr("刷新", "Refresh")).clicked() {
                            let id = self.chat.preview_agent.clone();
                            self.chat.read_agent(&id);
                        }
                    });
                    if self.chat.waiting("thread/read") {
                        ui.spinner();
                    } else if self.chat.agent_messages.is_empty() {
                        ui.weak(tr("暂无消息", "No messages yet"));
                    }
                    for entry in &self.chat.agent_messages {
                        ui.separator();
                        if !entry.label.is_empty() {
                            ui.collapsing(short(&entry.label, 45), |ui| {
                                ui.label(&entry.body);
                            });
                        } else {
                            ui.strong(if entry.user {
                                tr("任务", "Task")
                            } else {
                                tr("回复", "Response")
                            });
                            ui.label(&entry.body);
                        }
                    }
                    return false;
                }
                if children {
                    ui.weak(tr("用 /subagents 加任务描述请求模型分派工作。预览不会打断主会话。","Use /subagents followed by a task to request delegation. Previews keep the main task running."));
                    if ui
                        .pixel_button(tr("刷新子代理", "Refresh subagents"))
                        .clicked()
                    {
                        self.chat.list_agents(true);
                    }
                }
                if self.chat.waiting("thread/list") {
                    ui.spinner();
                } else if self.chat.agents.is_empty() {
                    ui.label(tr("未找到会话。", "No chats found."));
                }
                let mut selected = None;
                let mut preview = None;
                for thread in &self.chat.agents {
                    if children {
                        ui.separator();
                        let status = match thread.status.as_str() {
                            "active" => tr("运行中", "Running"),
                            "idle" => tr("空闲", "Idle"),
                            "systemError" => tr("错误", "Error"),
                            _ => tr("未加载", "Unloaded"),
                        };
                        ui.weak(format!("{status}  {}", thread.agent));
                    }
                    ui.horizontal_wrapped(|ui| {
                        if children && ui.pixel_button(tr("预览", "Preview")).clicked() {
                            preview = Some(thread.id.clone());
                        }
                        ui.add_enabled_ui(
                            !self.chat.busy && thread.accepts_input != Some(false),
                            |ui| {
                                if ui
                                    .pixel_selectable_label(
                                        thread.id == self.chat.active.id,
                                        short(&thread.title, 38),
                                    )
                                    .on_hover_text(&thread.cwd)
                                    .clicked()
                                {
                                    selected = Some(thread.clone());
                                }
                            },
                        );
                    });
                }
                if let Some(id) = preview {
                    self.chat.read_agent(&id);
                }
                if let Some(thread) = selected {
                    self.chat.open(thread);
                    return true;
                }
            }
            "experimental" => {
                let mut change = None;
                ui.label(tr(
                    "仅更改当前引擎进程中的测试版功能。",
                    "Adjust beta features for the current engine process.",
                ));
                let mut count = 0;
                for feature in self.chat.report["data"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|feature| feature["stage"] == "beta")
                {
                    count += 1;
                    let key = feature["name"].as_str().unwrap_or_default();
                    let mut enabled = feature["enabled"] == true;
                    if ui
                        .pixel_checkbox(
                            &mut enabled,
                            feature["displayName"].as_str().unwrap_or(key),
                        )
                        .changed()
                    {
                        change = Some(json!({"enablement":{(key):enabled}}));
                    }
                    if let Some(description) = feature["description"].as_str() {
                        ui.weak(description);
                    }
                }
                if count == 0 && !self.chat.waiting("experimentalFeature/list") {
                    ui.label(tr(
                        "没有可切换的测试版功能。",
                        "No beta features available.",
                    ));
                }
                if let Some(params) = change {
                    self.chat.rpc("experimentalFeature/enablement/set", params);
                }
            }
            "delete" => {
                ui.strong(&self.chat.active.title);
                ui.monospace(&self.chat.active.id);
                ui.label(tr(
                    "永久删除这个会话和记录？此操作无法撤销。",
                    "Permanently delete this chat and its history? This cannot be undone.",
                ));
                if !self.chat.busy
                    && ui
                        .pixel_button(tr("确认永久删除", "Delete permanently"))
                        .clicked()
                {
                    self.chat.busy = true;
                    self.chat
                        .rpc("thread/delete", json!({"threadId":self.chat.active.id}));
                    return true;
                }
            }
            "logout" => {
                ui.label(tr(
                    "退出 codex.rs 的直连账号，保留聚合供应商设置。",
                    "Sign out of codex.rs and keep your pooled provider settings.",
                ));
                if self.chat.report.is_object() {
                    ui.label(tr("已退出登录。", "Signed out."));
                } else if !self.chat.waiting("account/logout")
                    && !self.chat.waiting("account/login/start")
                    && !self.chat.external_auth.refreshing()
                    && ui
                        .pixel_button(tr("确认退出登录", "Confirm sign out"))
                        .clicked()
                {
                    self.chat.rpc("account/logout", json!({}));
                }
            }
            "feedback" => {
                ui.label(tr("保存本地诊断包，不附日志，不自动上传。分享前请先检查内容。","Save diagnostics locally without logs. Review the ZIP before sharing. Nothing is uploaded."));
                if let Some(path) = self.chat.report["savedPath"].as_str() {
                    ui.label(path);
                }
                if !self.chat.waiting("feedback/save")
                    && ui.pixel_button(tr("保存 ZIP", "Save ZIP")).clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .set_file_name("codex-diagnostics.zip")
                        .save_file()
                {
                    self.chat.rpc("feedback/save",json!({"classification":"bug","includeLogs":false,"savePath":path,"threadId":(!self.chat.active.id.is_empty()).then_some(&self.chat.active.id)}));
                }
            }
            "status" | "usage" | "memories" | "ps" | "stop" => self.report_view(ui, name),
            _ => {
                ui.label(tr("暂不可用", "Unavailable"));
            }
        }
        false
    }

    pub(super) fn command_dialog(&mut self, ctx: &Context) {
        let name = self.slash.dialog.clone();
        if name.is_empty() {
            return;
        }
        let mut close = false;
        let modal = Modal::new(Id::new("slash_command")).show(ctx, |ui| {
            ui.set_width(460.0_f32.min(ctx.content_rect().width() * 0.82));
            ui.horizontal(|ui| {
                ui.heading(format!("/{name}"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    close = tool(ui, Icon::X, tr("关闭", "Close")).clicked();
                });
            });
            ui.separator();
            ScrollArea::vertical()
                .max_height(ctx.content_rect().height() * 0.6)
                .show(ui, |ui| {
                    if !self.chat.error.is_empty() {
                        ui.colored_label(ui.visuals().error_fg_color, &self.chat.error);
                    }
                    close |= self.command_panel(ui, &name);
                });
        });
        if close || modal.should_close() || !self.chat.approvals.is_empty() {
            if name == "subagents" {
                self.chat.clear_agent_preview();
            }
            self.slash.dialog.clear();
            self.focus_draft = !self.console.open;
        }
    }

    pub(super) fn side_chat(&mut self, ctx: &Context) {
        let Some(side) = &mut self.side else {
            return;
        };
        side.poll(ctx);
        if side.ready && !self.slash.side_source.is_empty() {
            side.fork(&std::mem::take(&mut self.slash.side_source), true);
        }
        if !side.busy && side.temporary && !self.slash.side_prompt.is_empty() {
            side.draft = std::mem::take(&mut self.slash.side_prompt);
            side.send();
        }
        let mut open = true;
        Window::new(tr("临时会话 · 只读", "Side chat · Read only"))
            .open(&mut open)
            .default_width(460.0)
            .show(ctx, |ui| {
                if !side.error.is_empty() {
                    ui.colored_label(ui.visuals().error_fg_color, &side.error);
                }
                if !side.ready || side.busy {
                    ui.spinner();
                }
                ScrollArea::vertical()
                    .max_height(ctx.content_rect().height() * 0.4)
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        for entry in &side.entries {
                            if !entry.label.is_empty() {
                                ui.weak(&entry.label);
                            }
                            ui.add(Label::new(&entry.body).wrap().selectable(true));
                            ui.separator();
                        }
                    });
                if !side.approvals.is_empty() {
                    side.approve(false);
                    ui.label(tr(
                        "临时会话已拒绝额外权限请求。",
                        "Extra permission denied in the side chat.",
                    ));
                }
                if side.temporary && !side.busy {
                    let edit = ui.add(
                        crate::widgets::TextEdit::singleline(&mut side.draft)
                            .submit_on_enter(ui.ctx())
                            .desired_width(f32::INFINITY),
                    );
                    if ui.pixel_button(tr("发送", "Send")).clicked()
                        || edit.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter))
                    {
                        if side.draft.trim_start().starts_with('/') {
                            side.error = tr(
                                "临时会话只接受普通追问。",
                                "Use plain messages in side chat.",
                            )
                            .into();
                        } else {
                            side.send();
                        }
                    }
                } else if !side.turn.is_empty() && ui.pixel_button(tr("停止", "Stop")).clicked() {
                    side.stop();
                }
            });
        if !open {
            self.side = None;
            self.slash.side_prompt.clear();
            self.slash.side_source.clear();
        }
    }

    pub(super) fn suggestions(&mut self, ui: &mut Ui) -> bool {
        let state = &mut self.slash;
        let draft = &self.chat.draft;
        if state.query != *draft {
            state.index = 0;
            state.hidden = false;
            state.query.clone_from(draft);
        }
        if state.hidden
            || !self.chat.approvals.is_empty()
            || !state.dialog.is_empty()
            || !draft.starts_with(['/', '$'])
        {
            return false;
        }
        let mut items = options(draft, &self.chat.skills);
        if draft.starts_with('/') && !draft.contains(char::is_whitespace) {
            for prompt in &self.prompts {
                if prompt.command.starts_with(draft) {
                    items.push((prompt.command.clone(), prompt.description.clone()));
                }
            }
        }
        if items.is_empty() {
            return false;
        }
        state.index = state.index.min(items.len() - 1);
        let mut choose = false;
        let mut tab = false;
        let mut scroll = false;
        if ui.memory(|memory| memory.has_focus(Id::new("draft"))) {
            ui.input_mut(|input| {
                if input
                    .events
                    .iter()
                    .any(|event| matches!(event, Event::Ime(_)))
                {
                    return;
                }
                if input.consume_key(Modifiers::NONE, Key::Escape) {
                    state.hidden = true;
                }
                if input.consume_key(Modifiers::NONE, Key::ArrowDown) {
                    state.index = (state.index + 1) % items.len();
                    scroll = true;
                }
                if input.consume_key(Modifiers::NONE, Key::ArrowUp) {
                    state.index = (state.index + items.len() - 1) % items.len();
                    scroll = true;
                }
                tab = input.consume_key(Modifiers::NONE, Key::Tab);
                choose = tab || input.consume_key(Modifiers::NONE, Key::Enter);
            });
        }
        if state.hidden {
            return false;
        }
        let height: f32 = if self.console.open {
            70.0
        } else if ui.ctx().content_rect().height() < 660.0 {
            106.0
        } else {
            175.0
        };
        ui.set_min_height(height.min(35.0 * items.len() as f32));
        ScrollArea::vertical()
            .id_salt(("command_palette", &state.query))
            .min_scrolled_height(height.min(35.0 * items.len() as f32))
            .auto_shrink([false, true])
            .max_height(height)
            .show(ui, |ui| {
                for (index, (key, detail)) in items.iter().enumerate() {
                    let selected = index == state.index;
                    let row = ui
                        .horizontal(|ui| {
                            if ui
                                .pixel_selectable_label(selected, RichText::new(key).strong())
                                .clicked()
                            {
                                state.index = index;
                                choose = true;
                            }
                            ui.add(Label::new(RichText::new(detail).weak().size(13.5)).truncate());
                        })
                        .response;
                    if row.interact(Sense::click()).clicked() {
                        state.index = index;
                        choose = true;
                    }
                    if selected && scroll {
                        row.scroll_to_me(None);
                    }
                }
            });
        ui.separator();
        if !choose {
            return false;
        }
        let (key, path) = &items[state.index];
        self.focus_draft = true;
        if key.starts_with('$') {
            self.chat.draft = format!("[{key}]({path}) ");
            return false;
        }
        self.chat.draft = key.clone();
        if tab
            || (matches!(
                key.as_str(),
                "/goal" | "/side" | "/btw" | "/persistent" | "/subagents" | "/find" | "/search"
            ) || key.starts_with("/prompts:"))
                && state.query != *key
        {
            self.chat.draft.push(' ');
            return false;
        }
        true
    }

    pub(super) fn show_command(&mut self, name: &str) {
        self.chat.error.clear();
        self.slash.dialog = name.to_owned();
        self.slash.stop_process = None;
        self.chat.clear_report_requests();
    }

    pub(super) fn submit_draft(&mut self) {
        let draft = self.chat.draft.trim().to_owned();
        let mut thread_command = false;
        if draft.is_empty() {
            return;
        }
        if let Some(literal) = draft.strip_prefix("//") {
            self.chat.draft = format!("/{literal}");
        } else if let Some(command) = draft.strip_prefix('/') {
            let (verb, args) = command
                .split_once(char::is_whitespace)
                .unwrap_or((command, ""));
            let args = args.trim();
            let name = verb.to_ascii_lowercase();
            let name = name.as_str();
            let id = self.chat.active.id.clone();
            let current = !id.is_empty();
            if self.chat.busy
                && !matches!(
                    name,
                    "goal"
                        | "find"
                        | "search"
                        | "archived"
                        | "files"
                        | "grep"
                        | "drafts"
                        | "ps"
                        | "subagents"
                        | "side"
                        | "btw"
                        | "status"
                        | "usage"
                        | "copy"
                        | "pwd"
                        | "cwd"
                        | "terminal"
                        | "plugins"
                        | "mcp"
                        | "skills"
                        | "apps"
                        | "hooks"
                )
            {
                self.notice = tr(
                    "请等待当前任务完成。",
                    "Wait for the current turn to finish.",
                )
                .into();
                return;
            }
            if !current
                && matches!(
                    name,
                    "archive"
                        | "delete"
                        | "rename"
                        | "pin"
                        | "fork"
                        | "side"
                        | "btw"
                        | "compact"
                        | "recap"
                        | "ps"
                        | "stop"
                        | "memories"
                )
            {
                self.notice = tr("请先打开一个会话。", "Open a chat first.").into();
                return;
            }
            if !self.chat.images.is_empty()
                && !(name == "plan"
                    || matches!(name, "goal" | "persistent" | "subagents")
                        && !matches!(
                            args,
                            "" | "on" | "off" | "pause" | "resume" | "clear" | "status"
                        ))
            {
                self.notice = tr(
                    "请先移除附件，或将图片和普通消息一起发送。",
                    "Remove attachments before running this command.",
                )
                .into();
                return;
            }
            let mut send = false;
            if matches!(
                name,
                "app"
                    | "debug-config"
                    | "quit"
                    | "exit"
                    | "recap"
                    | "setup-default-sandbox"
                    | "login"
                    | "keymap"
                    | "statusline"
                    | "title"
                    | "import"
                    | "worktree"
            ) && !args.is_empty()
            {
                self.notice = tr("此命令无需参数。", "This command takes no arguments.").into();
                return;
            }
            match name {
                "quit" | "exit" | "app" | "keymap" | "statusline" | "title" => {
                    self.show_command(name)
                }
                "worktree" => {
                    self.slash.worktree = crate::runtime::home()
                        .map(|home| {
                            home.with_file_name("worktrees")
                                .join(uuid::Uuid::new_v4().to_string())
                                .display()
                                .to_string()
                        })
                        .unwrap_or_default();
                    self.show_command(name);
                }
                "import" => {
                    self.slash.import_selection.clear();
                    self.show_command(name);
                }
                "setup-default-sandbox" => {
                    self.show_command(name);
                    if self.chat.sandbox_status != "starting"
                        && !self.chat.waiting("windowsSandbox/readiness")
                    {
                        self.chat.sandbox_status.clear();
                        self.chat
                            .rpc("windowsSandbox/readiness", serde_json::Value::Null);
                    }
                }
                "debug-config" => {
                    self.show_command(name);
                    self.chat.read_layers();
                    self.chat
                        .rpc("configRequirements/read", serde_json::Value::Null);
                }
                "presets" => {
                    let slot = if args.is_empty() {
                        Some(1)
                    } else {
                        args.parse::<usize>().ok()
                    };
                    let Some(slot @ 1..=9) = slot else {
                        self.notice =
                            tr("请选择 1 至 9 的编号。", "Use a slot from 1 to 9.").into();
                        return;
                    };
                    self.slash.preset_slot = slot - 1;
                    self.slash
                        .preset_body
                        .clone_from(&self.settings.presets[slot - 1]);
                    self.show_command(name);
                }
                "review" if args.is_empty() => {
                    self.slash.review_kind = 0;
                    self.slash.review_input.clear();
                    self.show_command(name);
                }
                "persistent" | "goal"
                    if !self.chat.busy
                        && (name == "persistent"
                            || !matches!(args, "" | "pause" | "resume" | "clear" | "status")
                                && self.chat.goal.is_null()
                                && self.chat.levels().iter().any(|v| v == "persistent")) =>
                {
                    let active = self.chat.effort == "persistent";
                    if name == "persistent" && (args == "off" || args.is_empty() && active) {
                        if active {
                            self.chat.effort.clear();
                        }
                        self.notice = tr("已退出持续模式。", "Persistent mode off.").into();
                    } else if self.chat.levels().iter().any(|level| level == "persistent") {
                        self.chat.effort = "persistent".into();
                        self.notice = tr(
                            "已启用持续模式，可能增加用量。",
                            "Persistent mode enabled. Usage may increase.",
                        )
                        .into();
                        if !args.is_empty() && !(name == "persistent" && args == "on") {
                            self.chat.draft = args.to_owned();
                            send = true;
                        }
                    } else {
                        self.notice = tr(
                            "当前模型没有持续模式，可改用 /goal 设置目标。",
                            "Persistent mode is unavailable. Use /goal to track an objective.",
                        )
                        .into();
                        return;
                    }
                }
                "goal" if self.chat.busy => {
                    if !current
                        || self.chat.goal_pending
                        || !self.chat.ready
                        || !matches!(args, "pause" | "resume" | "clear" | "status" | "")
                    {
                        self.notice = tr(
                            "目标正在运行，可用 pause、resume、status 或 clear。",
                            "Use pause, resume, status or clear while running.",
                        )
                        .into();
                        return;
                    }
                    self.chat.goal_action(args);
                }
                "goal"
                    if !current && matches!(args, "" | "status" | "pause" | "resume" | "clear") =>
                {
                    self.chat.draft = "/goal ".into();
                    self.focus_draft = true;
                    self.notice =
                        tr("在 /goal 后输入目标。", "Enter the objective after /goal.").into();
                    return;
                }
                "ps" if (self.chat.loaded || self.chat.busy) && args.is_empty() => {
                    self.show_command("ps");
                    self.chat.list_processes();
                }
                "goal" | "review" | "compact" | "memories" | "ps" | "stop" => {
                    if (matches!(name, "compact" | "ps" | "stop") && !args.is_empty())
                        || name == "memories" && !matches!(args, "" | "on" | "off")
                        || name == "review" && matches!(args, "base" | "commit")
                    {
                        self.notice =
                            tr("参数无效，请检查命令。", "Invalid command arguments.").into();
                        return;
                    }
                    if name == "goal" && self.chat.goal_pending {
                        self.notice = tr(
                            "正在同步目标，请稍后重试。",
                            "Goal sync in progress. Try again shortly.",
                        )
                        .into();
                        return;
                    }
                    if matches!(name, "memories" | "ps" | "stop") {
                        self.show_command(name);
                    }
                    self.chat.draft = format!("/{name} {args}").trim_end().to_owned();
                    send = true;
                    thread_command = true;
                }
                "plan" => {
                    self.chat.plan_mode = if args.is_empty() {
                        !self.chat.plan_mode
                    } else {
                        true
                    };
                    if !args.is_empty() {
                        self.chat.draft = args.to_owned();
                        send = true;
                    }
                }
                "new" | "clear" => self.new_chat(self.chat.active.cwd.clone()),
                "chat" => {
                    let Some(base) = std::env::var_os("LOCALAPPDATA") else {
                        self.notice = crate::i18n::text("找不到本机应用数据目录").into();
                        return;
                    };
                    let cwd = std::path::PathBuf::from(base)
                        .join(crate::APP_NAME)
                        .join("chats")
                        .join(uuid::Uuid::new_v4().to_string());
                    if let Err(error) = std::fs::create_dir_all(&cwd) {
                        self.notice = error.to_string();
                        return;
                    }
                    self.new_chat(cwd.display().to_string());
                }
                "project" | "local" => self.project(),
                "find" => {
                    self.page = Page::Chat;
                    self.find.open(args);
                }
                "files" | "grep" => self.open_files(name == "grep", args),
                "drafts" if args.is_empty() => self.shelf.show(&self.ctx),
                "archived" => self.browse_archive(args),
                "resume" | "search" => {
                    self.nav.search_scope = shell::Scope::Content;
                    self.page = Page::Chat;
                    self.sidebar = true;
                    self.nav.searching = true;
                    self.search = args.to_owned();
                    self.focus_search = true;
                }
                "archive" => self.nav.archive = true,
                "subagents" if !args.is_empty() => {
                    self.chat.draft = format!(
                        "{}\n\n{args}",
                        tr(
                            "请使用内置子代理工具分派以下任务，等待并汇总结果。若工具不可用，请说明原因。",
                            "Use the built-in subagent tools to delegate the following task. Wait for the results and summarize them. If delegation is unavailable, explain why."
                        )
                    );
                    send = true;
                }
                "subagents" if !current => {
                    self.chat.draft = "/subagents ".into();
                    self.focus_draft = true;
                    self.notice =
                        tr("输入要交给子代理的任务。", "Enter a task to delegate.").into();
                    return;
                }
                "agents" | "subagents" => {
                    self.show_command(name);
                    self.chat.list_agents(name == "subagents");
                }
                "delete" | "logout" | "feedback" => self.show_command(name),
                "experimental" => {
                    self.show_command(name);
                    self.chat
                        .rpc("experimentalFeature/list", json!({"limit":500}));
                }
                "rename" => {
                    self.nav.rename = Some(if args.is_empty() {
                        self.chat.active.title.clone()
                    } else {
                        args.to_owned()
                    })
                }
                "pin" => {
                    if self.settings.pinned.contains(&id) {
                        self.settings.pinned.retain(|item| item != &id);
                    } else {
                        self.settings.pinned.push(id);
                    }
                    self.edit.pinned.clone_from(&self.settings.pinned);
                    self.persist();
                }
                "fork" => self.chat.fork(&id, false),
                "side" | "btw" | "recap" => {
                    if self.side.is_some() {
                        self.notice = tr(
                            "请先关闭已有的临时会话。",
                            "Close the current side chat first.",
                        )
                        .into();
                        return;
                    }
                    let mut side = Chat::new(&self.ctx, self.gateway.clone(), &self.settings);
                    side.reset(self.chat.active.cwd.clone());
                    side.model = self.chat.model.clone();
                    side.pool = self.chat.pool;
                    side.active.provider = self.chat.active.provider.clone();
                    self.slash.side_source = id;
                    self.slash.side_prompt = if name == "recap" {
                        tr("只根据已有对话简要总结目标、进展、重要决定和待办事项。不要使用工具或修改文件。", "Briefly recap the goal, progress, key decisions, and remaining work from the conversation alone. Do not use tools or change files.")
                    } else { args }.into();
                    self.side = Some(side);
                }
                "plugins" | "skills" | "mcp" | "apps" | "hooks" => {
                    self.page = Page::Plugins;
                    self.tools.filter = args.to_owned();
                    self.extensions_ui = Default::default();
                    self.extensions_ui.tab = match name {
                        "skills" => "skills",
                        "mcp" => "mcp",
                        "apps" => "apps",
                        "hooks" => "hooks",
                        _ => "market",
                    };
                    self.extensions();
                }
                "status" | "usage" => {
                    self.show_command(name);
                    self.chat.rpc(
                        if name == "usage" {
                            "account/usage/read"
                        } else {
                            "account/rateLimits/read"
                        },
                        json!({}),
                    );
                }
                "reasoning" if !args.is_empty() => {
                    if args == "auto" {
                        self.chat.effort.clear();
                    } else if self.chat.levels().iter().any(|level| level == args) {
                        self.chat.effort = args.into();
                    } else {
                        self.notice = tr(
                            "模型未提供此推理强度。",
                            "Reasoning level unavailable for this model.",
                        )
                        .into();
                        return;
                    }
                }
                "model" if !args.is_empty() => {
                    let available = |pool| {
                        if pool && self.settings.scoped_model(args).is_some() {
                            return true;
                        }
                        if pool {
                            &self.cache_models
                        } else {
                            &self.chat.models
                        }
                        .iter()
                        .any(|model| model == args)
                    };
                    let pool = if available(self.chat.pool) {
                        self.chat.pool
                    } else if !current && available(!self.chat.pool) {
                        !self.chat.pool
                    } else {
                        self.notice = tr(
                            "当前路由找不到该模型。",
                            "Model not found on the current route.",
                        )
                        .into();
                        return;
                    };
                    self.select_model(pool, args.into());
                }
                "permissions" if !args.is_empty() => {
                    use crate::engine::Access;
                    match args {
                        "full" | "full-access" | "danger-full-access" => {
                            self.choose_access(Access::Full)
                        }
                        "read-only" => self.choose_access(Access::ReadOnly),
                        "workspace-write" => self.choose_access(Access::Workspace),
                        _ => {
                            self.notice = "/permissions read-only | workspace-write | full".into();
                            return;
                        }
                    }
                }
                "model" | "reasoning" | "permissions" => self.show_command(name),
                "fast" | "ultrafast" => {
                    if !self.switch_speed(name == "ultrafast", args) {
                        return;
                    }
                }
                "init" => {
                    self.chat.draft=tr("检查当前仓库的构建、测试和编码规范，创建简洁准确的 AGENTS.md。若已有文件，先保留现有约束，再提出修改建议。","Inspect this repository and create a concise AGENTS.md covering build, tests and style. If it exists, preserve its rules and propose edits first.").into();
                    send = true;
                }
                "config" | "login" => {
                    self.page = if name == "login" {
                        Page::Account
                    } else {
                        Page::Settings
                    };
                }
                "theme" => self.switch_mode(),
                "terminal" => self.toggle_console(),
                "diff" => self.open_git(),
                "mention" => {
                    if let Some(path) = rfd::FileDialog::new()
                        .set_directory(&self.chat.active.cwd)
                        .pick_file()
                    {
                        self.chat.draft = format!("@\"{}\" {args}", path.display());
                        self.focus_draft = true;
                    }
                    return;
                }
                "copy" => {
                    if let Some(answer) = self.chat.entries.iter().rev().find(|entry| {
                        !entry.user && entry.label.is_empty() && !entry.body.is_empty()
                    }) {
                        self.ctx.copy_text(answer.body.clone());
                        self.notice = tr("已复制回复。", "Answer copied.").into();
                    } else {
                        self.notice = tr("没有可复制的回复。", "No answer to copy.").into();
                    }
                }
                "export" => {
                    if let Some(path) = rfd::FileDialog::new().set_file_name("chat.md").save_file()
                    {
                        let mut document = format!("# {}\n", self.chat.active.title);
                        for entry in &self.chat.entries {
                            let title = if entry.user {
                                tr("我", "You")
                            } else if entry.label.is_empty() {
                                "Codex"
                            } else {
                                &entry.label
                            };
                            document.push_str(&format!("\n## {title}\n\n{}\n", entry.body));
                        }
                        if let Err(error) = std::fs::write(path, document) {
                            self.notice = error.to_string();
                            return;
                        }
                    }
                }
                "pwd" | "cwd" => self.notice = self.chat.active.cwd.clone(),
                "warnings" => self.show_command(name),
                "raw" => {
                    self.slash.raw = !self.slash.raw;
                    for entry in &mut self.chat.entries {
                        entry.size = None;
                    }
                }
                "cd" => {
                    let folder = if args.is_empty() {
                        rfd::FileDialog::new()
                            .set_directory(&self.chat.active.cwd)
                            .pick_folder()
                    } else {
                        Some(
                            std::path::Path::new(&self.chat.active.cwd)
                                .join(args.trim_matches('"')),
                        )
                    };
                    let Some(folder) = folder else {
                        return;
                    };
                    if !folder.is_absolute() || !folder.is_dir() {
                        self.notice = tr(
                            "请选择有效的绝对目录。",
                            "Choose a valid absolute directory.",
                        )
                        .into();
                        return;
                    }
                    self.chat.active.cwd = folder.display().to_string();
                    self.chat.access = crate::engine::Access::ReadOnly;
                    self.chat.loaded = false;
                    self.chat.skills.clear();
                    self.chat.catalog = Default::default();
                    self.chat.load_skills(true);
                    self.notice = tr(
                        "已切换目录，下轮从只读权限开始。",
                        "Directory changed. The next turn starts read-only.",
                    )
                    .into();
                }
                _ if name.starts_with("prompts:") => {
                    let Some(template) = self
                        .prompts
                        .iter()
                        .find(|template| template.command[1..] == *verb)
                    else {
                        self.notice =
                            tr("找不到此自定义提示词。", "Custom prompt not found.").into();
                        return;
                    };
                    match template.expand(args) {
                        Ok(expanded) => {
                            self.chat.draft = expanded;
                            send = true;
                        }
                        Err(error) => {
                            self.notice = error;
                            return;
                        }
                    }
                }
                _ if UNAVAILABLE.contains(&name) || name == "cli" => {
                    self.notice = format!(
                        "/{name} · {}",
                        tr(
                            "暂不可用，已保留输入内容。",
                            "Unavailable. Your draft was kept."
                        )
                    );
                    return;
                }
                _ => {
                    let found: Vec<_> = self
                        .chat
                        .skills
                        .iter()
                        .filter(|skill| skill.0 == verb)
                        .collect();
                    if let [skill] = found.as_slice() {
                        self.chat.draft = format!("[${}]({}) {args}", skill.0, skill.2);
                        send = !args.is_empty();
                        if !send {
                            self.focus_draft = true;
                            return;
                        }
                    } else {
                        self.notice=tr("命令未知或重名。用 / 查看列表，// 发送以斜杠开头的原文。","Unknown or ambiguous command. Use / to browse or // to send literal text.").into();
                        return;
                    }
                }
            }
            if !send {
                self.chat.draft.clear();
                return;
            }
        }
        if self.chat.busy {
            self.chat.steer();
            return;
        }
        if self.chat.active.cwd.is_empty() {
            self.project();
        }
        if !self.chat.active.cwd.is_empty() {
            self.chat.submit(thread_command);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn dispatch_guards_permissions_and_unknown_commands() {
        use crate::engine::Access;
        let settings = Settings::default();
        let gateway = Gateway::new(settings.clone()).unwrap();
        let mut app = App::new(&Context::default(), settings, gateway);
        app.chat.ready = true;
        app.chat.draft = "/permissions full".into();
        app.submit_draft();
        assert_eq!(app.chat.access, Access::ReadOnly);
        assert!(app.chat.confirm_full_access);
        app.chat.confirm_full_access = false;
        app.chat.draft = "/no-such-command".into();
        app.submit_draft();
        assert_eq!(app.chat.draft, "/no-such-command");
        assert!(!app.chat.busy);
        assert!(!app.chat.waiting("thread/start"));
        app.chat.draft = "/review".into();
        app.submit_draft();
        assert_eq!(app.slash.dialog, "review");
        app.chat.model = "demo".into();
        app.chat.efforts.insert("demo".into(), vec!["ultra".into()]);
        app.chat.draft = "/reasoning ultra".into();
        app.submit_draft();
        assert_eq!(app.chat.effort, "ultra");
        app.chat.draft = "/reasoning low".into();
        app.submit_draft();
        assert_eq!(app.chat.effort, "ultra");
        app.chat.draft = "/worktree".into();
        app.submit_draft();
        assert_eq!(app.slash.dialog, "worktree");
        app.chat.draft = "/persistent goal text".into();
        app.submit_draft();
        assert_eq!(app.chat.draft, "/persistent goal text");
        app.chat
            .efforts
            .get_mut("demo")
            .unwrap()
            .push("persistent".into());
        app.chat
            .ultra_tiers
            .insert("demo".into(), "ultrafast".into());
        for (command, effort, tier) in [
            ("/persistent on", "persistent", None),
            ("/ultrafast on", "persistent", Some("ultrafast")),
            ("/persistent off", "", Some("ultrafast")),
            ("/ultrafast off", "", Some("default")),
        ] {
            app.chat.draft = command.into();
            app.submit_draft();
            assert_eq!(app.chat.effort, effort);
            assert_eq!(app.chat.tier.as_deref(), tier);
            assert!(!app.chat.busy && app.chat.draft.is_empty());
        }
        for name in UNAVAILABLE.iter().chain([&"cli"]) {
            app.chat.draft = format!("/{name}");
            app.submit_draft();
            assert_eq!(app.chat.draft, format!("/{name}"));
            assert!(!app.console.open && !app.chat.busy);
        }
        app.settings.presets[2] = "/permissions full".into();
        app.chat.draft = "/presets 3".into();
        app.submit_draft();
        assert_eq!(app.slash.dialog, "presets");
        assert_eq!(app.slash.preset_body, "/permissions full");
        assert!(!app.chat.confirm_full_access);
        assert_eq!(app.chat.access, Access::ReadOnly);
        app.chat.draft = "/presets 10".into();
        app.submit_draft();
        assert_eq!(app.chat.draft, "/presets 10");
        app.chat.draft = "/quit".into();
        app.submit_draft();
        assert_eq!(app.slash.dialog, "quit");
        app.chat.draft = "/app".into();
        app.submit_draft();
        assert_eq!(app.slash.dialog, "app");
        assert!(!app.chat.busy);
    }
    #[test]
    fn documented_commands_are_discoverable_once() {
        let documented = "agents app approve apps archive btw cd chat clear cloud cloud-environment compact config copy cwd daemon daybreak debug-config delete diff exit experimental export fast feedback fork goal hooks ide ide-context import init keymap local logout mcp memories mention model new permissions persistent pet pets pin plan plugins presets project ps pwd quit raw reasoning recap rename resume review setup-default-sandbox side skills status statusline stop subagents theme title tui usage vim voice warnings worktree";
        let all = options("/", &[]);
        for name in documented.split_whitespace() {
            let slash = format!("/{name}");
            assert_eq!(
                all.iter().filter(|(key, _)| key == &slash).count(),
                1,
                "{name}"
            );
            assert_eq!(options(&slash, &[])[0].0, slash);
        }
        let extras = [
            "login",
            "terminal",
            "ultrafast",
            "archived",
            "search",
            "find",
            "drafts",
            "files",
            "grep",
        ];
        for name in extras {
            assert!(NATIVE.iter().any(|row| row.0 == name));
        }
        assert_eq!(
            all.len(),
            documented.split_whitespace().count() + extras.len()
        );
        assert_eq!(options("/ultrafast", &[])[0].0, "/ultrafast");
        assert_eq!(NATIVE.len() - extras.len(), 61);
        assert_eq!(UNAVAILABLE.len(), 12);
        assert!(options("/cli", &[]).is_empty());
    }

    #[test]
    fn skill_completion_respects_command_arguments() {
        let skills = vec![(
            "build".to_owned(),
            String::new(),
            "demo/SKILL.md".to_owned(),
        )];
        for prefix in ["$bu", "/bu"] {
            assert_eq!(options(prefix, &skills)[0].0, "$build");
        }
        assert!(options("/goal build", &skills).is_empty());
        assert!(options("//goal", &skills).is_empty());
        assert!(options("/unknown", &skills).is_empty());
    }
}
