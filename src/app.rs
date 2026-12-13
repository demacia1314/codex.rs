use crate::widgets::PixelUi;
use crate::{chat::Chat, config::Settings, gateway::Gateway, theme::*};
use crate::{
    chat::Thread,
    pixel::{self, Art},
};
use eframe::egui::*;
use egui_commonmark::CommonMarkCache;
use lucide_icons::Icon;
use std::time::Instant;
use std::{sync::mpsc, time::Duration};

mod appearance;
mod console;
mod conversation;
mod extensions;
mod interactions;
mod preferences;
mod prompts;
mod providers;
mod shell;
mod slash;
mod tools;
mod updates;

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Chat,
    Providers,
    Settings,
    Account,
    Appearance,
    Projects,
    Updates,
    Log,
    Plugins,
    Routines,
}

impl Page {
    fn is_settings(self) -> bool {
        !matches!(self, Self::Chat | Self::Plugins | Self::Routines)
    }
}

pub struct App {
    ctx: Context,
    settings: Settings,
    transition: Transition,
    updater: crate::update::Updater,
    edit: Settings,
    gateway: Gateway,
    chat: Chat,
    page: Page,
    sidebar: bool,
    details: bool,
    search: String,
    focus_search: bool,
    focus_draft: bool,
    expanded_draft: bool,
    cache: CommonMarkCache,
    notice: String,
    discovery: Option<providers::Discovery>,
    provider_ui: providers::Editor,
    cache_models: Vec<String>,
    nav: shell::Navigation,
    tools: tools::Tools,
    console: console::Dock,
    extensions_ui: extensions::Browser,
    slash: slash::Palette,
    side: Option<Chat>,
    prompts: Vec<prompts::Prompt>,
    previous: Page,
    window_title: String,
    entered: Instant,
    #[cfg(feature = "ui-smoke")]
    capture_frame: Option<u64>,
}

impl App {
    pub fn new(ctx: &Context, settings: Settings, gateway: Gateway) -> Self {
        fonts(ctx);
        let transition = Transition::new(ctx, &settings);
        let chat = Chat::new(ctx, gateway.clone(), &settings);
        let cache_models = settings.models();
        Self {
            extensions_ui: Default::default(),
            slash: Default::default(),
            side: None,
            prompts: prompts::load(),
            ctx: ctx.clone(),
            updater: Default::default(),
            console: Default::default(),
            nav: Default::default(),
            tools: Default::default(),
            previous: Page::Chat,
            window_title: String::new(),
            entered: Instant::now(),
            #[cfg(feature = "ui-smoke")]
            capture_frame: None,
            edit: settings.clone(),
            transition,
            settings,
            gateway,
            chat,
            page: Page::Chat,
            sidebar: true,
            details: false,
            search: String::new(),
            focus_search: false,
            focus_draft: true,
            expanded_draft: false,
            cache: CommonMarkCache::default(),
            notice: String::new(),
            discovery: None,
            provider_ui: Default::default(),
            cache_models,
        }
    }

    fn persist(&mut self) {
        self.edit.pinned.clone_from(&self.settings.pinned);
        self.edit.presets.clone_from(&self.settings.presets);
        if let Err(error) = self.settings.save() {
            self.notice = if crate::i18n::english() {
                format!("Unable to save settings · {error}")
            } else {
                format!("无法保存设置：{error}")
            };
        }
    }

    fn project(&mut self) {
        if self.chat.busy {
            return;
        }
        if let Some(folder) = rfd::FileDialog::new()
            .set_title(crate::i18n::text("选择工作目录"))
            .pick_folder()
        {
            let cwd = folder.display().to_string();
            self.settings.projects.retain(|item| item != &cwd);
            self.settings.projects.insert(0, cwd.clone());
            self.settings.projects.truncate(12);
            self.edit.projects.retain(|item| item != &cwd);
            self.edit.projects.insert(0, cwd.clone());
            self.edit.projects.truncate(12);
            self.persist();
            self.new_chat(cwd);
        }
    }

    fn new_chat(&mut self, cwd: String) {
        if self.chat.busy {
            return;
        }
        self.chat.reset(cwd);
        self.expanded_draft = false;
        self.prompts = prompts::load();
        self.extensions_ui = Default::default();
        self.entered = Instant::now();
        self.page = Page::Chat;
        self.focus_draft = true;
        self.chat.model = self.settings.model.clone();
        self.chat.pool = self.settings.pool;
    }

    fn engine_status(&self) -> &'static str {
        if self.chat.ready {
            tr("已连接", "Connected")
        } else if self.chat.waiting("initialize") {
            tr("正在启动…", "Starting…")
        } else {
            tr("未连接", "Disconnected")
        }
    }

    fn reconnect(&mut self, ctx: &Context) {
        let draft = std::mem::take(&mut self.chat.draft);
        let images = std::mem::take(&mut self.chat.images);
        let cwd = self.chat.active.cwd.clone();
        self.chat = Chat::new(ctx, self.gateway.clone(), &self.settings);
        self.chat.active.cwd = cwd;
        self.chat.draft = draft;
        self.chat.images = images;
    }
}

impl eframe::App for App {
    fn clear_color(&self, visuals: &Visuals) -> [f32; 4] {
        visuals.panel_fill.to_normalized_gamma_f32()
    }

    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        self.updater.poll(ctx, !self.settings.disable_update_checks);
        match self.updater.state {
            crate::update::State::Restarting => {
                ctx.send_viewport_cmd(ViewportCommand::Close);
                return;
            }
            crate::update::State::Installing => {
                if ctx.input(|input| input.viewport().close_requested()) {
                    ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                }
                CentralPanel::default().show(ctx, |ui| {
                    ui.centered_and_justified(|ui| ui.heading(crate::i18n::text("正在安装更新…")));
                });
                return;
            }
            _ => {}
        }
        let appearance = if self.page.is_settings() {
            &self.edit
        } else {
            &self.settings
        };
        self.transition.update(ctx, appearance);
        crate::i18n::activate(appearance.language);
        let duration = if appearance.reduced_motion { 0.0 } else { 0.20 };
        if ctx.style().animation_time != duration {
            ctx.style_mut(|style| style.animation_time = duration);
        }
        if !cfg!(feature = "ui-smoke")
            || ctx.cumulative_frame_nr() < 6
            || matches!(self.page, Page::Settings | Page::Plugins)
        {
            let starting = self.chat.waiting("initialize");
            self.chat.poll(ctx);
            if starting && self.chat.ready && self.page == Page::Plugins {
                self.extensions();
            }
        }
        self.update_tools(ctx);
        let title = if self.settings.show_chat_title {
            self.chat.active.title.as_str()
        } else {
            ""
        };
        if self.window_title != title {
            title.clone_into(&mut self.window_title);
            ctx.send_viewport_cmd(ViewportCommand::Title(if title.is_empty() {
                crate::APP_NAME.into()
            } else {
                format!("{title} · {}", crate::APP_NAME)
            }));
        }
        self.poll_discovery();
        let can_open_settings = self.chat.approvals.is_empty()
            && self.provider_ui.import.is_none()
            && self.nav.rename.is_none()
            && !self.nav.archive
            && !self.chat.confirm_full_access;
        let can_type = can_open_settings && self.slash.dialog.is_empty();
        if can_type && ctx.input_mut(|input| input.consume_key(Modifiers::CTRL, Key::Backtick)) {
            self.toggle_console();
        }
        let terminal_focus = self.console.focused(ctx) && self.page == Page::Chat;
        if can_open_settings
            && !terminal_focus
            && ctx.input_mut(|input| input.consume_key(Modifiers::CTRL, Key::Comma))
        {
            self.page = Page::Settings;
        }
        if can_type
            && !terminal_focus
            && ctx.input_mut(|input| input.consume_key(Modifiers::CTRL, Key::N))
        {
            self.new_chat(self.chat.active.cwd.clone());
        }
        if can_type
            && !terminal_focus
            && ctx.input_mut(|input| input.consume_key(Modifiers::CTRL, Key::K))
        {
            self.sidebar = true;
            self.nav.searching = true;
            self.page = Page::Chat;
            self.focus_search = true;
        }
        if self.chat.busy {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
        self.sidebar(ctx);
        self.header(ctx);
        if self.page != self.previous {
            self.entered = Instant::now();
            self.previous = self.page;
        }
        if !self.notice.is_empty()
            || !self.chat.error.is_empty() && matches!(self.page, Page::Chat | Page::Plugins)
        {
            TopBottomPanel::top("notice")
                .frame(Frame::NONE.inner_margin(10))
                .show(ctx, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        if tool(ui, Icon::X, crate::i18n::text("关闭")).clicked() {
                            if self.notice.is_empty() {
                                self.chat.error.clear();
                            } else {
                                self.notice.clear();
                            }
                        }
                        if !self.chat.ready
                            && !self.chat.waiting("initialize")
                            && ui.pixel_button(crate::i18n::text("重连")).clicked()
                        {
                            self.reconnect(ctx);
                        }
                        let message = if self.notice.is_empty() {
                            &self.chat.error
                        } else {
                            &self.notice
                        };
                        ui.label(RichText::new(short(message, 200)).size(14.0))
                            .on_hover_text(message);
                    });
                });
        }
        self.console.show(
            ctx,
            &self.chat.active.cwd,
            self.page == Page::Chat,
            can_type,
            &mut self.notice,
        );
        match self.page {
            Page::Chat => self.conversation(ctx),
            Page::Plugins | Page::Routines => self.utilities(ctx),
            _ => self.preferences(ctx),
        }
        self.dialogs(ctx);
        self.import_mappings(ctx);
        self.command_dialog(ctx);
        self.side_chat(ctx);
        self.resize(ctx);
        if !self.chat.approvals.is_empty() {
            self.approval(ctx);
        }
        self.permission_dialog(ctx);
        #[cfg(feature = "ui-smoke")]
        self.capture(ctx);
    }
}

fn tr<'a>(zh: &'a str, en: &'a str) -> &'a str {
    if crate::i18n::english() { en } else { zh }
}

fn age(timestamp: i64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let minutes = (now - timestamp).max(0) / 60;
    match minutes {
        0 => crate::i18n::text("刚刚").into(),
        1..60 => {
            if crate::i18n::english() {
                format!("{minutes} min ago")
            } else {
                format!("{minutes} 分钟前")
            }
        }
        60..1440 => {
            if crate::i18n::english() {
                format!("{} hours ago", minutes / 60)
            } else {
                format!("{} 小时前", minutes / 60)
            }
        }
        _ => {
            if crate::i18n::english() {
                format!("{} days ago", minutes / 1440)
            } else {
                format!("{} 天前", minutes / 1440)
            }
        }
    }
}

#[cfg(feature = "ui-smoke")]
impl App {
    fn capture(&mut self, ctx: &Context) {
        let frame = ctx.cumulative_frame_nr();
        if frame == 6 {
            match std::env::var("VIEW").as_deref() {
                Ok(
                    view @ ("draft" | "draft-long" | "draft-narrow" | "draft-wrap" | "draft-large"),
                ) => {
                    if matches!(view, "draft-narrow" | "draft-large") {
                        ctx.send_viewport_cmd(ViewportCommand::InnerSize(vec2(790.0, 550.0)));
                    }
                    if view == "draft-large" {
                        self.settings.typography.chat = 24;
                        self.settings.typography.interface = 19;
                    }
                    self.expanded_draft = view == "draft-long";
                    self.chat.draft = if view == "draft" {
                        ["Explain this project's structure, main entry points and how to run it.";
                            2]
                            .join("\n")
                    } else {
                        (1..=30).map(|number| format!("{number:02}  请检查自动换行和下缘。Typography, glyphs & descenders: gjpqy_" )).collect::<Vec<_>>().join(if view == "draft-wrap" { " " } else { "\n" })
                    };
                    self.focus_draft = true;
                }
                Ok("commands" | "commands-narrow") => {
                    if std::env::var("VIEW").as_deref() == Ok("commands-narrow") {
                        ctx.send_viewport_cmd(ViewportCommand::InnerSize(vec2(790.0, 550.0)));
                    }
                    self.chat.draft = "/".into();
                    self.focus_draft = true;
                }
                Ok("plugins") => {
                    self.page = Page::Plugins;
                    self.extensions_ui.tab = "market";
                    self.extensions();
                }
                Ok("presets") => {
                    self.settings.presets[0] = "/review base main".into();
                    self.chat.draft = "/presets".into();
                    self.submit_draft();
                }
                Ok("mcp-form") => {
                    self.chat.approvals.push_back(serde_json::json!({"id":701,"method":"mcpServer/elicitation/request","params":{
                        "serverName":"demo", "mode":"form", "message":tr("选择要导出的会话记录。","Choose the conversation history to export."),
                        "requestedSchema":{"type":"object","required":["format","limit"],"properties":{
                            "format":{"type":"string","title":tr("文件格式","File format"),"enum":["Markdown","JSON"]},
                            "limit":{"type":"integer","title":tr("最近的消息条数","Recent messages"),"minimum":1,"maximum":100},
                            "tools":{"type":"boolean","title":tr("包括工具输出","Include tool output")}
                        }}
                    }}));
                    self.chat
                        .mcp_reply
                        .fields
                        .insert("format".into(), "Markdown".into());
                    self.chat
                        .mcp_reply
                        .fields
                        .insert("limit".into(), "20".into());
                    self.chat
                        .mcp_reply
                        .fields
                        .insert("tools".into(), "false".into());
                }
                Ok(view @ ("providers" | "providers-narrow" | "connection" | "model-picker")) => {
                    if std::env::var("VIEW").as_deref() == Ok("providers-narrow") {
                        ctx.send_viewport_cmd(ViewportCommand::InnerSize(vec2(790.0, 550.0)));
                    }
                    self.page = Page::Providers;
                    let mut example = crate::config::Provider {
                        base: "https://api.example.com/v1".into(),
                        ..Default::default()
                    };
                    example.sync_models(
                        &(1..=28)
                            .map(|number| format!("example-model-{number:02}"))
                            .collect::<Vec<_>>(),
                    );
                    example.models[0].alias = "coding".into();
                    example.models[0].preferred = true;
                    self.edit.providers.push(example);
                    self.provider_ui.mappings = view != "connection";
                    if view == "model-picker" {
                        let saved = self.settings.provider_changes(&self.edit, None).unwrap();
                        self.apply_providers(saved);
                        self.page = Page::Chat;
                        self.notice.clear();
                    }
                }
                Ok(view @ ("settings" | "theme" | "settings-narrow" | "fonts")) => {
                    if std::env::var("VIEW").as_deref() == Ok("settings-narrow") {
                        ctx.send_viewport_cmd(ViewportCommand::InnerSize(vec2(790.0, 550.0)));
                    }
                    self.page = if view == "settings" {
                        Page::Settings
                    } else {
                        Page::Appearance
                    };
                    if std::env::var("VIEW").as_deref() == Ok("theme") {
                        self.edit.theme = codex_theme::ThemePack::from_json(include_bytes!(
                            "../theme-api/examples/lagoon.json"
                        ))
                        .unwrap();
                        self.edit.custom_theme = true;
                    }
                }
                Ok("thread" | "terminal" | "narrow" | "light") => {
                    if std::env::var("VIEW").as_deref() == Ok("light") {
                        self.settings.dark = false;
                    }
                    if std::env::var("VIEW").as_deref() == Ok("narrow") {
                        ctx.send_viewport_cmd(ViewportCommand::InnerSize(vec2(790.0, 550.0)));
                    }
                    self.details = false;
                    self.chat.history = [
                        crate::i18n::text("修复车库预览掉帧"),
                        crate::i18n::text("小地图标记优化"),
                        crate::i18n::text("重构载具终端"),
                        crate::i18n::text("调整聊天频道"),
                        crate::i18n::text("修复背包排序"),
                        crate::i18n::text("启动器更新"),
                        crate::i18n::text("官网改版"),
                        crate::i18n::text("更新菜单"),
                        crate::i18n::text("新增主页"),
                    ]
                    .iter()
                    .enumerate()
                    .map(|(index, title)| Thread {
                        id: index.to_string(),
                        title: title.to_string(),
                        cwd: match index {
                            0..=4 => "Warmpix",
                            5 | 7 => "Launcher",
                            _ => "WebCodex",
                        }
                        .into(),
                        provider: "openai".into(),
                        updated: chrono::Local::now().timestamp() - index as i64 * 2560,
                    })
                    .collect();
                    self.settings.pinned = vec!["5".into(), "6".into()];
                    self.chat.active = self.chat.history[0].clone();
                    self.chat.model = "GPT-5.3-Codex".into();
                    self.chat.effort = "high".into();
                    self.chat.window = 200000;
                    self.chat.usage = 12400;
                    self.tools.branch = "main".into();
                    self.chat.entries = vec![
                        crate::chat::Entry {
                            id:"1".into(),
                            user: true,
                            body: crate::i18n::text("切换车漆时会卡一下，保留原来的预览动画。").into(),
                            ..Default::default()
                        },
                        crate::chat::Entry {
                            id:"2".into(),elapsed:Some(99),
                            body:crate::i18n::text("问题出在换色时重新加载了整个车型。现在只更新车漆材质，车身模型会继续复用。\n\n预览动画和相机角度都会保留。").into(),
                            ..Default::default()
                        },
                        crate::chat::Entry {id:"3".into(),user:true,body:crate::i18n::text("连续快速切换颜色也测一下。").into(),..Default::default()},
                        crate::chat::Entry {id:"4".into(),label:crate::i18n::text("已运行 ./gradlew test").into(),body:"BUILD SUCCESSFUL".into(),..Default::default()},
                        crate::chat::Entry {
                            id:"5".into(),elapsed:Some(32),body:crate::i18n::text("测试通过。连续切换 100 次车漆，模型只加载了 1 次，动画没有重置。").into(),
                            ..Default::default()
                        },
                    ];
                    self.chat.diff = "diff --git a/Car.kt b/Car.kt\n+reuse()\n-load()\ndiff --git a/Test.kt b/Test.kt\n+check()".into();
                    if std::env::var("VIEW").as_deref() == Ok("narrow") {
                        self.chat.draft = (1..=15)
                            .map(|number| format!("{number:02}  底部测试，检查中英文 gjpqy_"))
                            .collect::<Vec<_>>()
                            .join("\n");
                        self.focus_draft = true;
                    }
                    if matches!(std::env::var("VIEW").as_deref(), Ok("terminal" | "narrow")) {
                        let path = std::env::current_dir().unwrap().join("Warmpix");
                        if path.is_dir() {
                            self.chat.active.cwd = path.display().to_string();
                            for thread in &mut self.chat.history {
                                if thread.cwd == "Warmpix" {
                                    thread.cwd = self.chat.active.cwd.clone();
                                }
                            }
                            self.toggle_console();
                            if std::env::var("VIEW").as_deref() == Ok("narrow") {
                                self.focus_draft = true;
                            }
                        }
                    }
                    self.tools.cwd = self.chat.active.cwd.clone();
                }
                _ => {}
            }
        }
        ctx.request_repaint_after(Duration::from_millis(70));
        let waiting = match self.page {
            Page::Settings => self.chat.waiting("initialize") || self.chat.waiting("account/read"),
            Page::Plugins => self.chat.waiting("initialize") || self.chat.waiting("plugin/list"),
            _ => false,
        };
        if frame >= 68 && self.capture_frame.is_none() && !waiting {
            self.capture_frame = Some(frame);
            ctx.send_viewport_cmd(ViewportCommand::Screenshot(Default::default()));
        }
        let screenshot = ctx.input(|input| {
            input.events.iter().find_map(|event| match event {
                Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        if let Some(image) = screenshot {
            let rgba: Vec<_> = image
                .pixels
                .iter()
                .flat_map(|pixel| pixel.to_array())
                .collect();
            image::save_buffer(
                std::env::var("CAPTURE").unwrap(),
                &rgba,
                image.width() as u32,
                image.height() as u32,
                image::ColorType::Rgba8,
            )
            .unwrap();
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        if self.capture_frame.is_some_and(|start| frame > start + 32)
            || self.entered.elapsed() > Duration::from_secs(25)
        {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }
}
