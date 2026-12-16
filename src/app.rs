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
mod attachments;
mod blocks;
use codex_link::snippet::Kind as BlockKind;
mod changes;
mod close;
mod console;
mod conversation;
mod drafts;
mod extensions;
mod files;
pub(crate) use files::pdf_worker;
mod ime;
mod instructions;
mod interactions;
mod link;
mod native_picker;
#[cfg(feature = "ui-smoke")]
mod scroll_probe;
use native_picker::{FileAction, Pick};
mod preferences;
mod prompts;
mod providers;
mod queue;
mod quota;
mod route_stats;
mod selector;
mod shell;
use shell::NavigationClick;
mod slash;
mod split;
mod tools;
mod updates;
mod voice;

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Chat,
    Providers,
    Settings,
    Account,
    Shortcuts,
    Projects,
    Updates,
    Log,
    Plugins,
    Routines,
    SettingsPlugins,
}

impl Page {
    fn is_settings(self) -> bool {
        !matches!(self, Self::Chat | Self::Plugins | Self::Routines)
    }

    fn is_plugins(self) -> bool {
        matches!(self, Self::Plugins | Self::SettingsPlugins)
    }
}

pub struct App {
    ctx: Context,
    close_area: Option<(Rect, LayerId)>,
    settings: Settings,
    save_choice_at: Option<Instant>,
    transition: Transition,
    updater: crate::update::Updater,
    picker: selector::Picker,
    native_picker: native_picker::Dialogs,
    edit: Settings,
    gateway: Gateway,
    chat: Chat,
    control: crate::control::Panel,
    devices: codex_link::Link,
    link_open: bool,
    page: Page,
    sidebar: bool,
    details: bool,
    agent_pane: conversation::AgentPane,
    search: String,
    find: conversation::Find,
    heights: conversation::Heights,
    shelf: drafts::Shelf,
    files: files::Browser,
    reader: files::Reader,
    changes: changes::Changes,
    queue: Option<queue::Editor>,
    focus_search: bool,
    focus_draft: bool,
    expanded_draft: bool,
    remember_full: bool,
    rewind: Option<(String, String, usize)>,
    cache: CommonMarkCache,
    notice: String,
    media_export: Option<attachments::Export>,
    voice: Option<voice::Session>,
    discovery: Option<providers::Discovery>,
    provider_ui: providers::Editor,
    cache_models: Vec<String>,
    nav: shell::Navigation,
    tools: tools::Tools,
    console: console::Dock,
    extensions_ui: extensions::Browser,
    instructions: instructions::Editor,
    slash: slash::Palette,
    side: Option<Chat>,
    prompts: Vec<prompts::Prompt>,
    prompt_refresh: prompts::Refresh,
    previous: Page,
    window_title: String,
    entered: Instant,
    #[cfg(feature = "ui-smoke")]
    capture_frame: Option<u64>,
    #[cfg(feature = "ui-smoke")]
    scroll_probe: Option<scroll_probe::Probe>,
}

impl App {
    pub fn new(ctx: &Context, settings: Settings, gateway: Gateway) -> Self {
        ctx.add_plugin(ime::Composition::default());
        fonts(ctx);
        let transition = Transition::new(ctx, &settings);
        let mut chat = Chat::desktop(ctx, gateway.clone(), &settings);
        chat.restore_permissions(&settings);
        chat.load_model_choices(&settings);
        let cache_models = settings.models();
        Self {
            extensions_ui: Default::default(),
            instructions: Default::default(),
            slash: Default::default(),
            side: None,
            prompts: vec![],
            prompt_refresh: prompts::Refresh::start(ctx),
            ctx: ctx.clone(),
            close_area: None,
            updater: Default::default(),
            picker: Default::default(),
            native_picker: Default::default(),
            console: Default::default(),
            nav: Default::default(),
            tools: Default::default(),
            previous: Page::Chat,
            window_title: String::new(),
            entered: Instant::now(),
            #[cfg(feature = "ui-smoke")]
            capture_frame: None,
            #[cfg(feature = "ui-smoke")]
            scroll_probe: None,
            edit: settings.clone(),
            save_choice_at: None,
            transition,
            settings,
            gateway,
            chat,
            devices: link::init(),
            link_open: false,
            control: Default::default(),
            page: Page::Chat,
            sidebar: true,
            details: false,
            agent_pane: Default::default(),
            search: String::new(),
            find: Default::default(),
            heights: Default::default(),
            shelf: Default::default(),
            files: Default::default(),
            reader: Default::default(),
            changes: Default::default(),
            queue: None,
            focus_search: false,
            focus_draft: true,
            expanded_draft: false,
            rewind: None,
            remember_full: true,
            cache: CommonMarkCache::default(),
            notice: String::new(),
            media_export: None,
            voice: None,
            discovery: None,
            provider_ui: Default::default(),
            cache_models,
        }
    }

    fn persist(&mut self) {
        self.save_choice_at = None;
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

    // Slider changes are committed on release. Coalesce repeated key presses
    // before encrypting settings, without delaying the engine update.
    fn adjust_reasoning(&mut self) {
        self.chat.adjust_live();
        if self.chat.remember_model_choice(&mut self.settings) {
            self.edit.reasoning.clone_from(&self.settings.reasoning);
            self.save_choice_at = Some(Instant::now() + Duration::from_millis(350));
            self.ctx.request_repaint();
        }
    }

    fn new_chat(&mut self, cwd: String) {
        self.chat.reset(cwd);
        self.reset_view();
        self.prompt_refresh.request(&self.ctx);
        self.chat
            .use_model(self.settings.pool, &self.settings.model);
    }

    fn choose_access(&mut self, access: crate::engine::Access) {
        if access == crate::engine::Access::Full {
            if self.chat.access != access {
                self.remember_full = true;
                self.chat.confirm_full_access = true;
            }
            return;
        }
        self.set_access(access, true);
    }

    fn set_access(&mut self, access: crate::engine::Access, remember: bool) {
        self.chat.access = access;
        self.chat.adjust_live();
        self.chat.confirm_full_access = false;
        if !self.chat.temporary && self.chat.remember_permission(&mut self.settings, remember) {
            self.edit
                .workspace_access
                .clone_from(&self.settings.workspace_access);
            self.persist();
        }
    }

    fn navigation_feedback(&mut self, ctx: &Context) {
        let Some((target, reason)) = &self.chat.navigation_error else {
            return;
        };
        let mut retry = false;
        let mut close = false;
        TopBottomPanel::top("navigation-error")
            .frame(Frame::NONE.inner_margin(Margin::symmetric(12, 5)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        close = tool(ui, Icon::X, tr("关闭", "Dismiss")).clicked();
                        retry = ui.pixel_button(tr("重试", "Retry")).clicked();
                        let caption = format!(
                            "{} · {}",
                            tr("未能打开对话", "Could not open chat"),
                            target.title
                        );
                        ui.add(
                            Label::new(RichText::new(caption).color(ui.visuals().warn_fg_color))
                                .truncate(),
                        )
                        .on_hover_text(format!("{}\n{reason}", target.title));
                    });
                });
            });
        if close {
            self.chat.navigation_error = None;
        } else if retry && let Some((thread, _)) = self.chat.navigation_error.take() {
            self.chat.navigate(thread);
            if self.chat.loading.is_none() {
                self.reset_view();
            }
        }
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
        let media = std::mem::take(&mut self.chat.media);
        let cwd = self.chat.active.cwd.clone();
        let recent = std::mem::take(&mut self.chat.recent_drafts);
        self.chat = Chat::desktop(ctx, self.gateway.clone(), &self.settings);
        self.chat.active.cwd = cwd;
        self.chat.recent_drafts = recent;
        self.chat.media = media;
        self.chat.restore_permissions(&self.settings);
        self.chat.load_model_choices(&self.settings);
        self.chat.draft = draft;
        self.chat.images = images;
    }
}

pub use close::Desktop;

fn close_window(ctx: &Context) {
    #[cfg(feature = "ui-smoke")]
    crate::trace_close("close command");
    ctx.send_viewport_cmd(ViewportCommand::Close);
    ctx.request_repaint();
}

impl App {
    fn update(&mut self, ctx: &Context, frame: &mut eframe::Frame) {
        #[cfg(feature = "ui-smoke")]
        let began = Instant::now();
        self.prompt_refresh.poll(&mut self.prompts);
        if let Some(deadline) = self.save_choice_at {
            if let Some(delay) = deadline.checked_duration_since(Instant::now()) {
                ctx.request_repaint_after(delay);
            } else {
                self.persist();
            }
        }
        self.updater.poll(ctx, !self.settings.disable_update_checks);
        match self.updater.state {
            crate::update::State::Restarting => {
                close_window(ctx);
                return;
            }
            crate::update::State::Installing => {
                self.voice = None;
                CentralPanel::default().show(ctx, |ui| {
                    self.installing(ui);
                });
                #[cfg(feature = "ui-smoke")]
                self.capture(ctx);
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
            || self.page == Page::Settings
            || self.page.is_plugins()
        {
            let starting = self.chat.waiting("initialize");
            let target = self.chat.loading.as_ref().map(|(_, t)| t.id.clone());
            self.chat.poll(ctx);
            self.apply_pending_proxy();
            if self.chat.ready {
                self.updater.cleanup_after_startup();
            }
            self.control.sync(
                &mut self.chat,
                self.settings.computer_use,
                self.page == Page::Settings,
            );
            if target.as_ref().is_some_and(|id| id == &self.chat.active.id) {
                self.reset_document();
                if self.page == Page::Chat && self.nav.searching && !self.search.trim().is_empty() {
                    self.find.open(self.search.trim());
                }
            }
            self.poll_avatar(ctx);
            let mut save = false;
            for (id, deleted) in std::mem::take(&mut self.chat.library.removed) {
                if deleted {
                    self.deleted_row(ctx, &id);
                }
                self.nav.forget(&id);
                if self.settings.pinned.contains(&id) {
                    self.settings.pinned.retain(|v| v != &id);
                    self.edit.pinned.retain(|v| v != &id);
                    save = true;
                }
            }
            if save {
                self.persist();
            }
            if !self.chat.library.notice.is_empty() {
                self.notice = std::mem::take(&mut self.chat.library.notice);
            }
            if starting && self.chat.ready && self.page.is_plugins() {
                self.extensions();
            }
        }
        self.poll_native_picker(frame);
        self.link_tick(ctx);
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
        let can_open_settings = self.voice.is_none()
            && self.chat.media.expanded.is_none()
            && !self.files.open
            && !self.changes.visible()
            && !self.shelf.open
            && self.queue.is_none()
            && !self.provider_ui.transfer_busy()
            && self.chat.approvals.is_empty()
            && self.provider_ui.import.is_none()
            && self.nav.manage.is_none()
            && self.rewind.is_none()
            && !self.chat.confirm_full_access;
        let can_type = can_open_settings && self.slash.dialog.is_empty() && self.queue.is_none();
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
            self.nav.search_scope = shell::Scope::Content;
            self.page = Page::Chat;
            self.focus_search = true;
        }
        if can_type
            && !terminal_focus
            && ctx.input_mut(|i| i.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::L))
        {
            self.open_link(ctx);
        }
        let composer = can_type
            && self.chat.loading.is_none()
            && ctx.input(|i| i.focused)
            && !terminal_focus
            && self.page == Page::Chat
            && ctx.memory(|m| m.focused().is_none_or(|id| id == Id::new("draft")));
        // Consume copy before an editor under the modal can replace the
        // clipboard with its text selection in the same frame.
        if let Some(path) = &self.chat.media.expanded
            && attachments::copy_shortcut(ctx)
        {
            self.chat.media.image_action = Some((crate::media::ImageAction::Copy, path.clone()));
        }
        let private_media = self
            .chat
            .temporary
            .then(|| self.chat.media_project().to_owned());
        self.chat.media.protect(
            &self.chat.images,
            private_media.as_deref().unwrap_or(&self.chat.active.cwd),
        );
        if crate::media::paste_target(ctx, composer) {
            match self.chat.media.clipboard(ctx) {
                Ok(files) => self.add_files(files),
                Err(e) => self.notice = e.to_string(),
            }
        }
        if can_type && !terminal_focus && self.page == Page::Chat {
            let chord = Modifiers::CTRL | Modifiers::SHIFT;
            self.navigate_keys(ctx);
            self.dropped_files(ctx);
            if !self.chat.active.id.is_empty()
                && ctx.input_mut(|i| i.consume_key(chord, Key::Delete))
            {
                self.request_delete();
            }
            if ctx.input_mut(|i| i.consume_key(chord, Key::G)) {
                self.changes.open(ctx, &self.chat.active.cwd);
            }
            if ctx.input_mut(|i| i.consume_key(chord, Key::F)) {
                self.open_files(true, "");
            }
            if ctx.input_mut(|i| {
                i.consume_key(Modifiers::CTRL, Key::P) || i.consume_key(chord, Key::E)
            }) {
                self.open_files(false, "");
            }
            if !self.chat.busy
                && !self.chat.active.id.is_empty()
                && ctx.input_mut(|i| i.consume_key(chord, Key::A))
            {
                self.request_archive();
            }
            if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::S)) {
                self.save_draft();
            }
            if ctx.input_mut(|i| i.consume_key(chord, Key::D)) {
                self.shelf.show(ctx, &self.chat.active.cwd);
            }
            if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::B)) {
                self.sidebar = !self.sidebar;
            }
            if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Slash)) {
                self.show_command("keymap");
            }
        } else if can_type && !terminal_focus {
            self.page_back_shortcut(ctx);
        }
        if self.chat.busy {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
        if self.page == Page::Chat
            && self.chat.loading.is_none()
            && ctx.input(|i| i.focused && i.viewport().minimized != Some(true))
        {
            self.chat.acknowledge_finished();
        }
        self.poll_reader(ctx);
        self.sidebar(ctx);
        self.header(ctx);
        if self.page == Page::Chat {
            self.update_banner(ctx);
            self.navigation_feedback(ctx);
        }
        if self.page != self.previous {
            self.entered = Instant::now();
            self.previous = self.page;
        }
        if !self.notice.is_empty()
            || !self.chat.error.is_empty() && (self.page == Page::Chat || self.page.is_plugins())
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
            Page::Chat => {
                self.conversation(ctx);
                self.conversation_links(ctx);
            }
            Page::Plugins | Page::SettingsPlugins | Page::Routines => self.utilities(ctx),
            _ => self.preferences(ctx),
        }
        self.dialogs(ctx);
        self.import_mappings(ctx);
        self.command_dialog(ctx);
        self.queue_editor(ctx);
        self.drafts_dialog(ctx);
        self.files_dialog(ctx);
        self.media_dialog(ctx);
        self.voice_dialog(ctx);
        if self.chat.approvals.is_empty()
            && self.changes.show(ctx, &self.chat.active.cwd)
            && self.nav.git
        {
            self.run_command("status");
        }
        self.side_chat(ctx);
        self.resize(ctx);
        if !self.chat.approvals.is_empty() {
            self.approval(ctx);
        }
        self.rewind_dialog(ctx);
        self.permission_dialog(ctx);
        self.link_window(ctx);
        #[cfg(feature = "ui-smoke")]
        {
            if let Some(probe) = &mut self.scroll_probe {
                probe.update_cost(began, frame.info().cpu_usage);
            }
            self.capture(ctx);
        }
    }
}

fn dialog_title(ui: &mut Ui, art: Art, title: &str) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(25.), Sense::hover());
        pixel::paint(ui, art, rect.center(), 24., 0.);
        ui.add(Label::new(RichText::new(title).strong().size(19.).color(ink(ui))).truncate());
    });
    ui.separator();
}

fn overlay(ctx: &Context, id: Id) -> Modal {
    let style = ctx.style();
    let v = &style.visuals;
    Modal::new(id)
        .area(Modal::default_area(id).default_size(ctx.content_rect().size() * 0.78))
        .backdrop_color(Color32::from_black_alpha(145))
        .frame(
            Frame::popup(&style)
                .inner_margin(14)
                .fill(v.panel_fill.lerp_to_gamma(v.window_fill, 0.45))
                .corner_radius(2)
                .stroke(v.window_stroke),
        )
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
    fn catalog_fixture(&mut self, view: &str) {
        use crate::chat::Plugin;
        use serde_json::json;
        self.page = Page::Plugins;
        self.tools.filter.clear();
        self.extensions_ui.tab = match view {
            "plugins" => "market",
            "apps" => "apps",
            "hooks" => "hooks",
            "skills-panel" => "skills",
            "mcp-panel" => "mcp",
            _ => "plugins",
        };
        self.chat.error.clear();
        self.chat.active.cwd = "C:/example/Atlas".into();
        self.chat.catalog = Default::default();
        let catalog = &mut self.chat.catalog;
        catalog.plugins = [
            (
                "openai-templates",
                "openai-curated-remote",
                tr(
                    "从精选模板快速创建演示文稿和项目文档。",
                    "Start a presentation or project brief from a curated template.",
                ),
                true,
                true,
                true,
            ),
            (
                "release-notes",
                "team-tools",
                tr(
                    "整理近期提交，生成带有版本号的更新日志。",
                    "Turn recent commits into a versioned changelog.",
                ),
                false,
                false,
                true,
            ),
            (
                "design-review",
                "studio",
                tr(
                    "对照设计稿检查间距、对比度和键盘导航。",
                    "Review spacing, contrast and keyboard navigation against a design.",
                ),
                true,
                true,
                true,
            ),
            (
                "data-explorer",
                "team-tools",
                tr(
                    "分析表格并找出异常数据。",
                    "Profile tables and flag unusual values.",
                ),
                true,
                false,
                true,
            ),
            (
                "deployment-map",
                "studio",
                tr(
                    "查看服务依赖和部署环境。",
                    "Explore service dependencies and deployment targets.",
                ),
                false,
                false,
                false,
            ),
            (
                "test-recorder",
                "team-tools",
                tr(
                    "录制测试步骤并生成可复用的检查清单。",
                    "Capture test steps and turn them into reusable checks.",
                ),
                true,
                true,
                true,
            ),
        ]
        .map(
            |(name, market, description, installed, enabled, available)| Plugin {
                id: format!("{name}@{market}"),
                name: name.into(),
                market: market.into(),
                description: description.into(),
                params: json!({"pluginName":name,"remoteMarketplaceName":market}),
                installed,
                enabled,
                available,
            },
        )
        .to_vec();
        self.chat.skills = [
            (
                "audit",
                tr(
                    "核对项目结构与依赖版本。",
                    "Check project structure and dependency versions.",
                ),
            ),
            (
                "bench",
                tr(
                    "运行性能基准，标出帧耗时的变化。",
                    "Run benchmarks and identify changes in frame time.",
                ),
            ),
            (
                "review",
                tr(
                    "审查当前变更并标注潜在回归。",
                    "Review local changes and flag potential regressions.",
                ),
            ),
            (
                "theme",
                tr("预览暗色与亮色主题。", "Preview dark and light themes."),
            ),
        ]
        .map(|(name, description)| {
            (
                name.into(),
                description.into(),
                format!("C:/example/skills/{name}/SKILL.md"),
            )
        })
        .to_vec();
        catalog.disabled = vec![(
            "docs".into(),
            tr("生成接口文档。", "Generate API documentation.").into(),
            "C:/example/skills/docs/SKILL.md".into(),
        )];
        catalog.servers = vec![
            json!({"name":"workspace","environmentId":"Atlas","tools":{"read_file":{},"list":{},"find":{}},"resources":[{"name":"Roadmap","uri":"notes://roadmap"}],"authStatus":"oAuth"}),
            json!({"name":"design-library","environmentId":"Studio","tools":{"list_components":{}},"authStatus":"notLoggedIn"}),
            json!({"name":"docs","environmentId":"Atlas","tools":{"search":{},"read":{}},"resources":[{"name":"Guide","uri":"docs://guide"},{"name":"API","uri":"docs://api"}],"authStatus":"bearerToken"}),
        ];
        catalog.apps = [
            ("Calendar",tr("查看近期日程和会议。","Check upcoming events and meetings."),true),
            ("Project Drive",tr("检索项目文件和共享文档。","Search shared documents and project files."),false),
            ("Issue Tracker",tr("查看缺陷、优先级和负责人。","Find issues, their priority and their owners."),true),
            ("Notes",tr("检索工作笔记。","Find notes across notebooks."),false),
        ].map(|(name,description,connected)|json!({"name":name,"id":name,"description":description,"isAccessible":connected,"isEnabled":connected})).to_vec();
        catalog.hooks = [
            ("SessionStart","Trusted",tr("加载项目偏好设置。","Load workspace preferences.")),
            ("PreToolUse","Pending",tr("运行工具前检查目标路径。","Review target paths before running tools.")),
            ("Stop","Trusted",tr("将测试结果写入本地摘要。","Save test results to a local summary.")),
        ].map(|(event,status,message)|json!({"eventName":event,"trustStatus":status,"statusMessage":message,"sourcePath":format!("C:/example/Atlas/hooks/{event}.json")})).to_vec();
        self.chat.finish_catalog_fixture();
    }

    fn capture(&mut self, ctx: &Context) {
        let frame = ctx.cumulative_frame_nr();
        if frame == 6
            && !ctx.data(|d| {
                d.get_temp::<bool>(Id::new("fixture-loaded"))
                    .unwrap_or(false)
            })
        {
            ctx.data_mut(|d| d.insert_temp(Id::new("fixture-loaded"), true));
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
                Ok("devices") => self.link_open = true,
                Ok("navigation-timeout") => {
                    self.chat.navigation_error = Some((
                        Thread {
                            id: "slow-read".into(),
                            title: "An unusually long conversation name · 中英文界面同步测试"
                                .into(),
                            ..Default::default()
                        },
                        "Reading the conversation timed out.".into(),
                    ));
                }
                Ok("control") => self.page = Page::Settings,
                Ok("account") => self.page = Page::Account,
                Ok("projects") => self.page = Page::Projects,
                Ok(view @ ("about" | "about-light" | "about-download" | "about-small")) => {
                    self.page = Page::Updates;
                    self.settings.dark = view != "about-light";
                    self.updater.state = crate::update::State::Current;
                    if view == "about-small" {
                        ctx.send_viewport_cmd(ViewportCommand::InnerSize(vec2(740., 510.)));
                    }
                    if view == "about-download" {
                        self.updater.example("download");
                        self.updater.dismissed = true;
                    }
                }
                Ok("automations") => self.page = Page::Routines,
                Ok(
                    view @ ("settings-plugins"
                    | "settings-plugins-small"
                    | "settings-plugins-light"),
                ) => {
                    self.catalog_fixture(if view == "settings-plugins-small" {
                        "mcp-panel"
                    } else {
                        "installed"
                    });
                    if view == "settings-plugins-small" {
                        ctx.send_viewport_cmd(ViewportCommand::InnerSize(vec2(790., 590.)));
                    }
                    if view == "settings-plugins-light" {
                        self.edit.dark = false;
                    }
                    self.page = Page::Settings;
                    self.sidebar = false;
                    self.open_settings_plugins();
                }
                Ok(
                    view @ ("installed" | "plugins" | "skills-panel" | "mcp-panel" | "apps"
                    | "hooks"),
                ) => self.catalog_fixture(view),
                Ok(view @ ("download" | "update-ready" | "update" | "install")) => {
                    self.updater.example(view)
                }
                Ok(view @ ("quota" | "quota-small" | "quota-light" | "account-card")) => {
                    self.chat.ready = true;
                    if view == "quota-small" {
                        ctx.send_viewport_cmd(ViewportCommand::InnerSize(vec2(790., 770.)));
                    }
                    if view == "quota-light" {
                        self.settings.dark = false;
                        self.edit.dark = false;
                    }
                    if view != "account-card" {
                        self.page = Page::Account;
                    }
                    self.chat.account = "demo@example.test".into();
                    let now = chrono::Local::now().timestamp();
                    let q = &mut self.chat.quota;
                    q.active = true;
                    q.plan = "plus".into();
                    q.workspace = "Personal".into();
                    q.until = Some(now + 16 * 86400);
                    q.fetched = Some(now);
                    let today = chrono::Local::now().date_naive();
                    let buckets: Vec<_> = [
                        Some(7034),
                        Some(150445),
                        Some(630538),
                        None,
                        Some(0),
                        Some(20248),
                        Some(294538),
                    ]
                    .into_iter()
                    .enumerate()
                    .filter_map(|(day, count)| {
                        let date = today - chrono::Days::new(day as u64);
                        Some(serde_json::json!({"startDate":date.to_string(),"tokens":count?}))
                    })
                    .collect();
                    q.usage = serde_json::json!({"summary":{"lifetimeTokens":174283912,"currentStreakDays":12,"longestStreakDays":22,"peakDailyTokens":27100940,"longestRunningTurnSec":8585},"dailyUsageBuckets":buckets});
                    q.limits = serde_json::json!({"rateLimits":{"primary":{"windowDurationMins":300,"usedPercent":14.5,"resetsAt":now+9000},"secondary":{"windowDurationMins":10080,"usedPercent":73,"resetsAt":now+300000},"credits":{"balance":"128.50"}},"rateLimitResetCredits":{"availableCount":2,"credits":[{"status":"available","expiresAt":now+864000},{"status":"available","expiresAt":now+1296000}]}});
                }
                Ok("stats") => {
                    self.page = Page::Log;
                    self.gateway.example_stats();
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
                Ok(
                    view @ ("providers" | "providers-narrow" | "connection" | "model-picker"
                    | "model-short" | "folders" | "folders-light"),
                ) => {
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
                    if view.starts_with("folders") {
                        self.settings.dark = view != "folders-light";
                        self.edit.dark = self.settings.dark;
                        self.edit.providers[0].name = "subtoken".into();
                        let mut p = crate::config::Provider {
                            name: "qwen".into(),
                            base: "https://api.example.com/v1".into(),
                            ..Default::default()
                        };
                        p.sync_models(&["qwen".into()]);
                        self.edit.providers.push(p);
                        self.edit.providers.push(Default::default());
                        self.edit.pool = true;
                        self.provider_ui.preview_folder();
                    }
                    if view == "connection" {
                        self.edit.strategy = crate::config::Strategy::WeightedRoundRobin;
                        self.edit.providers[0].weight = 3;
                    }
                    if matches!(view, "model-picker" | "model-short") {
                        let p = &mut self.edit.providers[0];
                        p.name = "subtoken".into();
                        p.models.clear();
                        p.sync_models(
                            &[
                                "auto",
                                "codex-auto-review",
                                "gpt-5.2",
                                "gpt-5.3-codex",
                                "gpt-5.3-codex-spark",
                                "gpt-5.4",
                                "gpt-5.4-mini",
                                "gpt-5.5",
                            ]
                            .map(String::from),
                        );
                        let mut qwen = crate::config::Provider {
                            name: "qwen".into(),
                            base: "https://api.example.com/v1".into(),
                            ..Default::default()
                        };
                        qwen.sync_models(&["Qwen4-35B-A3B".into()]);
                        self.edit.providers.push(qwen);
                        let saved = self.settings.provider_changes(&self.edit, None).unwrap();
                        self.apply_providers(saved);
                        self.chat.pool = true;
                        self.chat.model = format!("cpx-{}/gpt-5.4", self.settings.providers[0].id);
                        self.chat.effort = "xhigh".into();
                        self.page = Page::Chat;
                        self.notice.clear();
                    }
                }
                Ok(
                    view @ ("settings" | "theme" | "settings-narrow" | "fonts" | "fonts-small"
                    | "fonts-light" | "fonts-max" | "shortcuts" | "proxy-on" | "proxy-off"
                    | "proxy-custom" | "proxy-custom-small"),
                ) => {
                    if matches!(view, "proxy-custom" | "proxy-custom-small") {
                        let route = codex_link::network::Route::custom("127.0.0.1:7890").unwrap();
                        self.chat.core_route = Some(route.clone());
                        self.settings.set_network_route(&route);
                        self.edit.set_network_route(&route);
                        self.settings.dark = view == "proxy-custom";
                        self.edit.dark = self.settings.dark;
                        if view == "proxy-custom-small" {
                            ctx.send_viewport_cmd(ViewportCommand::InnerSize(vec2(790., 550.)));
                        }
                    }
                    if view == "proxy-on" {
                        self.chat.core_route = Some(codex_link::network::Route::System);
                        self.settings.dark = true;
                        self.edit.dark = true;
                    }
                    if view == "proxy-off" {
                        self.chat.core_route = Some(codex_link::network::Route::System);
                        self.settings.disable_proxy = true;
                        self.edit.disable_proxy = true;
                        ctx.send_viewport_cmd(ViewportCommand::InnerSize(vec2(790., 550.)));
                    }
                    if view == "fonts-light" || view == "proxy-off" {
                        self.settings.dark = false;
                        self.edit.dark = false;
                    }
                    if view == "fonts-max" {
                        let ty = &mut self.edit.typography;
                        ty.interface = 19;
                        ty.chat = 24;
                        ty.code = 22;
                        ty.terminal = 22;
                        ty.draft_rows = 10;
                    }
                    if view == "fonts-small" {
                        ctx.send_viewport_cmd(ViewportCommand::InnerSize(vec2(790., 800.)));
                    }
                    if view == "settings-narrow" {
                        ctx.send_viewport_cmd(ViewportCommand::InnerSize(vec2(790.0, 550.0)));
                    }
                    self.page = match view {
                        "shortcuts" => Page::Shortcuts,
                        _ => Page::Settings,
                    };
                    if std::env::var("VIEW").as_deref() == Ok("theme") {
                        self.edit.theme = codex_theme::ThemePack::from_json(include_bytes!(
                            "../theme-api/examples/lagoon.json"
                        ))
                        .unwrap();
                        self.edit.custom_theme = true;
                    }
                }
                Ok(
                    "thread"
                    | "terminal"
                    | "narrow"
                    | "light"
                    | "summary"
                    | "access"
                    | "agents"
                    | "find"
                    | "files"
                    | "files-narrow"
                    | "git"
                    | "git-narrow"
                    | "archive"
                    | "drafts"
                    | "queue"
                    | "media"
                    | "media-hover"
                    | "image-menu"
                    | "image-menu-light"
                    | "history-menu"
                    | "background"
                    | "commands-closed"
                    | "commands-open"
                    | "commands-find"
                    | "commands-small"
                    | "output"
                    | "output-small"
                    | "output-light"
                    | "mcp-log"
                    | "instructions"
                    | "activity"
                    | "effort-picker"
                    | "welcome"
                    | "workspace-top"
                    | "workspace-top-small"
                    | "workspace-bottom-light"
                    | "access-picker"
                    | "selector-small"
                    | "effort-small"
                    | "link-preview"
                    | "approval"
                    | "agent-table"
                    | "agent-table-light"
                    | "agent-table-small"
                    | "approval-small"
                    | "short-titles"
                    | "agent-strip"
                    | "agent-cards"
                    | "baseline"
                    | "current"
                    | "batch-selection"
                    | "skill-create"
                    | "mcp-create"
                    | "rewind"
                    | "split"
                    | "rename-title"
                    | "interrupted"
                    | "missing-reply"
                    | "effort-light"
                    | "snippets"
                    | "snippets-light"
                    | "snippets-small"
                    | "snippets-long"
                    | "references"
                    | "link-menu"
                    | "fork"
                    | "fork-small"
                    | "questions"
                    | "questions-multi"
                    | "questions-light"
                    | "questions-small"
                    | "fork-light"
                    | "frame-scroll"
                    | "latest"
                    | "latest-light",
                ) => {
                    self.settings.dark = !matches!(
                        std::env::var("VIEW").as_deref(),
                        Ok("light"
                            | "effort-light"
                            | "snippets-light"
                            | "agent-table-light"
                            | "fork-light"
                            | "questions-light"
                            | "workspace-bottom-light"
                            | "image-menu-light"
                            | "output-light"
                            | "latest-light")
                    );
                    if matches!(
                        std::env::var("VIEW").as_deref(),
                        Ok("narrow"
                            | "files-narrow"
                            | "git-narrow"
                            | "selector-small"
                            | "effort-small"
                            | "snippets-small"
                            | "fork-small"
                            | "questions-small"
                            | "workspace-top-small"
                            | "commands-small"
                            | "output-small"
                            | "agent-table-small"
                            | "approval-small")
                    ) {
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
                        ..Default::default()
                    })
                    .collect();
                    if std::env::var("VIEW").as_deref() == Ok("batch-selection") {
                        self.settings.panel_widths[0] = 280;
                        self.start_selection_preview();
                    }
                    self.settings.pinned = vec!["5".into(), "6".into()];
                    if matches!(
                        std::env::var("VIEW").as_deref(),
                        Ok("rename-title" | "current" | "light")
                    ) {
                        self.chat.history[0].cwd = "minecraft_server".into();
                    }
                    self.chat.active = self.chat.history[0].clone();
                    if matches!(
                        std::env::var("VIEW").as_deref(),
                        Ok("current" | "agent-table" | "agent-table-light" | "agent-table-small")
                    ) {
                        self.chat.quota.active = true;
                        self.chat.quota.limits = serde_json::json!({"rateLimits":{"primary":{"windowDurationMins":300,"usedPercent":28},"secondary":{"windowDurationMins":10080,"usedPercent":11}}});
                    }
                    if std::env::var("VIEW").as_deref() == Ok("rename-title") {
                        self.preview_rename();
                    }
                    self.chat.model = "GPT-5.3-Codex".into();
                    self.chat.effort = "high".into();
                    self.chat.efforts.insert(
                        self.chat.model.clone(),
                        ["low", "medium", "high", "xhigh"]
                            .map(String::from)
                            .to_vec(),
                    );
                    self.chat
                        .fast_tiers
                        .insert(self.chat.model.clone(), "priority".into());
                    self.chat
                        .ultra_tiers
                        .insert(self.chat.model.clone(), "ultrafast".into());
                    self.chat.tier = Some("priority".into());
                    self.chat.sample_rate();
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
                    for (i, e) in self.chat.entries.iter_mut().enumerate() {
                        e.turn_id = if i < 2 { "one" } else { "two" }.into();
                    }
                    if let Ok(view) = std::env::var("VIEW") {
                        match view.as_str() {
                            "frame-scroll" | "latest" | "latest-light" => {
                                self.settings.dark = view != "latest-light";
                                ctx.send_viewport_cmd(ViewportCommand::InnerSize(vec2(
                                    1190., 780.,
                                )));
                                self.chat.ready = true;
                                self.chat.entries=(0..320).flat_map(|n|{
                                    let mut group=Vec::new();
                                    for (i,text) in [
                                        format!("第 {} 轮 · 请检查移动端的附件与网络恢复。",n+1),
                                        format!("已完成第 {} 组文件校验，耗时 {} 毫秒。\n\n**验证结果**  \n- 照片、视频及音频的摘要匹配\n- 断线恢复后仅收到了一个回执",n+1,46+n%30),
                                    ].into_iter().enumerate(){
                                        group.push(crate::chat::Entry{id:format!("s{n}-{i}"),turn_id:format!("t{n}"),user:i==0,body:text,..Default::default()});
                                    }
                                    group
                                }).collect();
                                if view == "frame-scroll" {
                                    self.scroll_probe = scroll_probe::Probe::new();
                                } else {
                                    ctx.data_mut(|d| {
                                        d.insert_temp(Id::new("preview-scroll"), true)
                                    });
                                }
                            }
                            "fork" | "fork-small" | "fork-light" => {
                                self.chat.ready = true;
                                self.chat.access = crate::engine::Access::Full;
                                self.chat.draft = tr(
                                    "这里保留着原对话的草稿。",
                                    "An unsent draft in the original conversation.",
                                )
                                .into();
                            }
                            "link-menu" => {
                                self.chat.entries.truncate(2);
                                self.chat.entries[0].body = tr(
                                    "告诉我启动检查写在哪里，顺便给个预览入口。",
                                    "Where is the startup check? I'd also like the preview link.",
                                )
                                .into();
                                self.chat.entries[1].body=tr(
                                    "启动检查在 [启动流程](src/startup.rs#L42-L48) 的第 42–48 行。\n\n也可以打开 [本地预览](http://localhost:4173) 或回到 [上次讨论](codex://threads/01234567-89ab-4cde-8fed-123456789abc)。",
                                    "See [the startup check](src/startup.rs#L42-L48) on lines 42–48.\n\nYou can also open the [local preview](http://localhost:4173) or return to [the previous conversation](codex://threads/01234567-89ab-4cde-8fed-123456789abc)."
                                ).into();
                            }
                            "references" => {
                                self.chat.draft="codex://threads/01234567-89ab-4cde-8fed-123456789abc 接管这个对话，再试一下语音和图片。".into();
                                self.chat.history[1].id =
                                    "01234567-89ab-4cde-8fed-123456789abc".into();
                                self.chat.entries.truncate(2);
                                self.chat.entries[0].body="这张地图需要一条经过车库、充电站和海边灯塔的路线。请把出发点标在车库门口，沿途显示剩余里程，最后再加一段夜间模式的说明。".into();
                                self.chat.entries[1].body = "已经保留了你的草稿。".into();
                                self.chat.entries.push(crate::chat::Entry {
                                    user: true,
                                    id: "voice".into(),
                                    media: vec![r"C:\demo\Voice-3s-demo.wav".into()],
                                    ..Default::default()
                                });
                            }
                            "snippets" | "snippets-light" | "snippets-small" | "snippets-long" => {
                                self.chat.entries.truncate(2);
                                self.chat.entries[0].body = tr(
                                    "把参数和示例分开给我。",
                                    "Show the flags and the example separately.",
                                )
                                .into();
                                self.chat.entries[1].body = format!(
                                    "{}\n\n```\n-np 4 -c 393216 --kv-unified\n```\n\n{}\n\n```rust\nfn main() {{\n    println!(\"Hello, world!\");\n}}\n```",
                                    tr("启动参数", "Launch flags"),
                                    tr("Rust 示例", "Rust example")
                                );
                                if view == "snippets-small" {
                                    self.settings.typography.code = 21;
                                }
                                if view == "snippets-long" {
                                    self.chat.entries[1].body = format!(
                                        "1. Run the following\n\n    ~~~sh\n    echo {}\n    ~~~\n\n2. Check the diff\n\n> ```diff\n> @@ -1,1 +1,1 @@\n> -enabled=false\n> +enabled=true\n> ```",
                                        "abc中文".repeat(36)
                                    );
                                }
                            }
                            "effort-light" | "effort-picker" | "effort-small" => {
                                self.chat.ready = true;
                                if view == "effort-small" {
                                    self.chat.tier = Some("default".into());
                                    self.chat.ultra_tiers.clear();
                                }
                                self.chat.efforts.insert(
                                    self.chat.model.clone(),
                                    [
                                        "low",
                                        "medium",
                                        "high",
                                        "xhigh",
                                        "ultra",
                                        "max",
                                        "persistent",
                                    ]
                                    .map(String::from)
                                    .to_vec(),
                                );
                            }
                            "interrupted" | "missing-reply" => {
                                self.chat.ready = true;
                                self.chat.entries.pop();
                                self.chat.entries.push(crate::chat::Entry {
                                    id: "turn-end".into(),
                                    turn_id: "two".into(),
                                    end: Some(if view == "missing-reply" {
                                        crate::chat::TurnEnd::MissingReply
                                    } else {
                                        crate::chat::TurnEnd::Interrupted
                                    }),
                                    elapsed: Some(20),
                                    ..Default::default()
                                });
                            }
                            "rewind" => {
                                for entry in &mut self.chat.entries {
                                    entry.turn_id = "demo".into();
                                }
                                self.rewind = Some((
                                    self.chat.active.id.clone(),
                                    "demo".into(),
                                    self.chat.entries.len(),
                                ));
                            }
                            "split" => {
                                self.settings.panel_widths = [300, 360];
                                self.details = true;
                            }
                            "skill-create" | "mcp-create" => {
                                self.extensions_ui.adding = view.ends_with("create");
                                self.chat.active.cwd = std::env::current_dir()
                                    .unwrap()
                                    .join("Warmpix")
                                    .display()
                                    .to_string();
                                self.page = Page::Plugins;
                                self.extensions_ui.tab = if view.starts_with("skill") {
                                    "skills"
                                } else {
                                    "mcp"
                                };
                            }
                            "activity" => {
                                self.chat.entries.splice(3..4, ["cat ./AGENTS.md","cat app/AGENTS.md","cat skills/audit/SKILL.md","cat skills/bench/SKILL.md","git status --short","cargo test --offline"].iter().enumerate().map(|(i,cmd)|crate::chat::Entry::parse(&serde_json::json!({"id":format!("log-{i}"),"type":"commandExecution","command":cmd,"status":"completed","exitCode":0}),"batch").unwrap()));
                            }
                            "mcp-log" => {
                                self.chat.entries.splice(
                                    3..4,
                                    ["search", "get_file", "get_file", "list_changes"]
                                        .iter()
                                        .enumerate()
                                        .map(|(i, tool)| crate::chat::Entry {
                                            id: format!("mcp-{i}"),
                                            turn_id: "batch".into(),
                                            activity: Some(crate::chat::Activity::Mcp),
                                            label: format!(
                                                "MCP · workspace / {tool} · {} ms",
                                                65 + i * 13
                                            ),
                                            failed: i == 1,
                                            body: if i == 1 { "File not found" } else { "OK" }
                                                .into(),
                                            ..Default::default()
                                        }),
                                );
                            }
                            "instructions" => {
                                self.page = Page::Plugins;
                                self.extensions_ui.tab = "agents.md";
                                self.chat.active.cwd = std::env::current_dir()
                                    .unwrap()
                                    .join("Warmpix")
                                    .display()
                                    .to_string();
                                self.chat.instructions = Some(vec![
                                    std::path::Path::new(&self.chat.active.cwd)
                                        .join("AGENTS.md")
                                        .display()
                                        .to_string(),
                                ]);
                            }
                            "questions" | "questions-light" | "questions-small"
                            | "questions-multi" => {
                                let title = tr(
                                    "这次检查完成后，想先看哪一项？",
                                    "What would you like to review first?",
                                );
                                let first = tr("先看运行结果", "Show the results first");
                                let second = tr(
                                    "先对比改动，再看每一步的检查记录",
                                    "Compare the changes, then show the individual checks",
                                );
                                self.chat.entries.clear();
                                self.chat.draft.clear();
                                self.chat.ready = true;
                                self.chat.loaded = true;
                                self.chat.busy = true;
                                self.chat.turn = "view-question".into();
                                let (title, options) =
                                    if std::env::var("VIEW").as_deref() == Ok("questions-multi") {
                                        (
                                            "想看哪些内容？",
                                            vec![
                                                "运行结果",
                                                "改动对比",
                                                "检查记录",
                                                "测试报告",
                                                "性能分析",
                                                "错误日志",
                                                "受影响文件",
                                                "后续建议",
                                            ],
                                        )
                                    } else {
                                        (title, vec![first, second])
                                    };
                                for item in [
                                    serde_json::json!({"id":"do","type":"userMessage","content":[{"type":"text","text":tr("检查新版本的启动速度","Check startup time for the new build")}]}),
                                    serde_json::json!({"id":"c1","type":"commandExecution","command":r#"powershell -Command "[Console]::OutputEncoding = [Text.UTF8Encoding]::new(); $OutputEncoding = [Text.UTF8Encoding]::new(); cargo test --release""#,"aggregatedOutput":"startup ... ok\nwarm_start ... ok\n","exitCode":0,"status":"completed"}),
                                    serde_json::json!({"id":"ask","type":"agentMessage","phase":"final_answer","delivery":"async","text":format!("{title}\n- {}",options.join("\n- ")),"questions":[{"title":title,"options":options}]}),
                                ] {
                                    self.chat.dispatch_packet(
                                        ctx,
                                        serde_json::json!({
                                            "method":"item/completed","params":{
                                                "threadId":self.chat.active.id,
                                                "turnId":self.chat.turn,
                                                "item":item
                                            }
                                        }),
                                    );
                                }
                            }
                            "output" | "output-light" | "output-small" => {
                                self.chat.entries.truncate(3);
                                self.chat.entries.push(crate::chat::Entry::parse(&serde_json::json!({
                                    "id":"preview-cli","type":"commandExecution","status":"completed",
                                    "command":"cargo test --locked --release --workspace --quiet",
                                    "exitCode":0,
                                    "aggregatedOutput":"running 3 tests\n...\ntest result: ok. 3 passed; 0 failed"
                                }),"batch").unwrap());
                            }
                            "commands-closed" | "commands-open" | "commands-find"
                            | "commands-small" => {
                                let cmds = [
                                    "git status --short",
                                    "rg paint src",
                                    "cargo test --offline",
                                    "cargo fmt --check",
                                    "git diff --stat",
                                ];
                                self.chat.entries.splice(3..4,cmds.into_iter().enumerate().map(|(i,c)| {
                                    let mut row = crate::chat::Entry::parse(&serde_json::json!({
                                        "id":format!("cmd-{i}"),"type":"commandExecution","status":"completed",
                                        "command":format!(r#""C:\WINDOWS\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -Command "[Console]::OutputEncoding = [Text.UTF8Encoding]::new(); $OutputEncoding = [Text.UTF8Encoding]::new(); {c}""#),
                                        "exitCode":if i==3 {1} else {0},
                                        "aggregatedOutput":match i {1=>"src/paint.rs\nsrc/render.rs",2=>"test paint_switch ... ok",3=>"Diff in src/lib.rs",_=>""}
                                    }),"batch").unwrap();
                                    row.expanded=i==0 && matches!(view.as_str(),"commands-open" | "commands-small");
                                    row
                                }));
                                if view == "commands-find" {
                                    self.find.open("paint_switch");
                                }
                            }
                            "image-menu" | "image-menu-light" => {
                                self.chat.media.expanded = Some(
                                    std::env::current_dir()
                                        .unwrap()
                                        .join("test.png")
                                        .display()
                                        .to_string(),
                                );
                            }
                            "media" | "media-hover" => {
                                let base = std::env::current_dir().unwrap();
                                let sample = base.join("test.png").display().to_string();
                                self.chat.images = vec![
                                    sample.clone(),
                                    base.join("test.mp4").display().to_string(),
                                    base.join("Release notes · 0.8.pdf").display().to_string(),
                                    base.join("Voice memo.wav").display().to_string(),
                                ];
                                self.chat.entries.push(crate::chat::Entry {
                                    id: "generated".into(),
                                    label: tr("生成图片", "Generated image").into(),
                                    media: vec![sample],
                                    ..Default::default()
                                });
                            }
                            "short-titles" => {
                                self.settings.pinned.clear();
                                self.chat.history.truncate(5);
                                let prompts = [
                                    tr("开几个subagent我看看", "Please test subagents"),
                                    "/model",
                                    tr("compter use操控我的电脑", "Please test Computer Use"),
                                    tr("请帮我修复输入法退格问题", "Please fix IME backspace"),
                                    tr("用subagent找找ssh mimo的情况", "Please check SSH on demo"),
                                ];
                                for (row, prompt) in self.chat.history.iter_mut().zip(prompts) {
                                    row.cwd = "demo".into();
                                    row.summarize(prompt, &[]);
                                }
                                self.chat.active = self.chat.history[0].clone();
                                self.chat.tracked = true;
                                self.chat.busy = true;
                                self.chat.entries.truncate(1);
                                self.chat.entries[0].body = prompts[0].into();
                            }
                            "baseline" => {
                                self.chat.entries.clear();
                                self.chat.entries.push(crate::chat::Entry{
                                    id:"line".into(),
                                    body:"- [主域名官网](https://example.org)明确显示「示例科技有限公司」。\n- 参照[产品文档](https://example.org)和**版本记录**。\n\n1. [Link](https://example.org) in a normal paragraph.\n2. [发布记录](https://example.org)包含详细信息。".into(),..Default::default()
                                });
                            }
                            "agent-table" | "agent-table-light" | "agent-table-small" => {
                                self.chat.entries[0].body = tr(
                                    "请分三路检查工作区。",
                                    "Check this workspace with three agents.",
                                )
                                .into();
                                self.chat.entries.truncate(2);
                                self.chat.entries[1].body = tr(
                                    "已完成检查。\n\n| Subagent | 任务 | 结果 |\n| --- | --- | --- |\n| `workspace` | 扫描工作区 | ✓ 170 个目录，812 个文件 |\n| `git_status` | 检查 Git 状态 | ✓ 当前目录不是 Git 仓库 |\n| `docs` | 查找项目说明 | ✓ 找到 5 份 README 类文件 |",
                                    "The workspace check is complete.\n\n| Subagent | Task | Result |\n| --- | --- | --- |\n| `workspace` | Scan workspace | ✓ 170 directories, 812 files |\n| `git_status` | Check Git status | ✓ No repository in this directory |\n| `docs` | Find documentation | ✓ Found 5 README files |"
                                ).into();
                                for (id, name) in
                                    [("A", "workspace"), ("B", "git_status"), ("C", "docs")]
                                {
                                    self.chat.observe_agent(id, name, "", "completed", false);
                                }
                            }
                            "agent-strip" | "agent-cards" => {
                                for (id, name, state) in [
                                    ("A", "ui_start", "started"),
                                    ("B", "sync_path", "completed"),
                                    ("C", "build_check", "errored"),
                                ] {
                                    let item = serde_json::json!({"id":id,"agentThreadId":id,"type":"subAgentActivity","kind":state,"agentPath":format!("/root/{name}"),"model":"demo","reasoningEffort":"high"});
                                    self.chat.observe_agent(id, name, "", state, false);
                                    let activity = self.chat.parse_entry(&item, "t1").unwrap();
                                    self.chat.entries.push(activity);
                                }
                                if view == "agent-cards" {
                                    self.show_command("subagents");
                                }
                            }
                            "approval" | "approval-small" => {
                                self.chat.busy = true;
                                self.chat.turn = "parent-turn".into();
                                self.chat.approvals.push_back(serde_json::json!({"id":447,"method":"item/commandExecution/requestApproval","params":{
                                  "threadId":"agent-example","turnId":"child-turn","availableDecisions":["accept","decline"],
                                  "command":"cargo test --release --locked --workspace","reason":tr("验证项目修改并检查回归。","Check the changes for regressions."),"cwd":"C:/Projects/Warmpix"
                                }}));
                            }
                            "background" | "current" => {
                                self.chat
                                    .outcomes
                                    .insert("1".into(), crate::chat::Outcome::Finished);
                                self.chat
                                    .outcomes
                                    .insert("2".into(), crate::chat::Outcome::Error);
                                self.chat.busy = true;
                                self.chat.turn = "fixture".into();
                                self.chat.tracked = true;
                                self.new_chat("Warmpix".into());
                                if view == "current" {
                                    self.chat.activate(0);
                                }
                            }
                            "find" => self.find.open("预览"),
                            "files" | "files-narrow" | "git" | "git-narrow" => {
                                self.chat.active.cwd = std::env::current_dir()
                                    .unwrap()
                                    .join("Warmpix")
                                    .display()
                                    .to_string();
                                if view.starts_with("git") {
                                    self.changes.open(ctx, &self.chat.active.cwd);
                                } else {
                                    self.open_files(false, "");
                                }
                            }
                            "archive" => {
                                self.browse_archive("");
                                self.chat.library.query = Some((String::new(), true));
                                self.chat.library.hits = self
                                    .chat
                                    .history
                                    .iter()
                                    .skip(1)
                                    .take(4)
                                    .cloned()
                                    .map(|t| (t, String::new()))
                                    .collect();
                            }
                            "drafts" => {
                                self.shelf.open = true;
                                self.chat
                                    .recent_drafts
                                    .push(crate::config::drafts::Draft::new(
                                        "2",
                                        "Warmpix",
                                        "接着检查切换车漆时显存有没有持续增长。",
                                        &[],
                                    ));
                                self.chat
                                    .recent_drafts
                                    .push(crate::config::drafts::Draft::new(
                                        "3",
                                        "Launcher",
                                        "整理更新日志，把修复项按模块分组。",
                                        &[],
                                    ));
                            }
                            "queue" => {
                                self.chat.queued = vec![
                                    serde_json::json!({"id":"demo","input":[{"type":"text","text":"再测试一次快速切换模型的情况。"}]}),
                                ];
                                self.preview_queue();
                            }
                            "access" => self.chat.confirm_full_access = true,
                            "summary" | "agents" => {
                                self.chat.model = "Demo".into();
                                self.chat
                                    .ultra_tiers
                                    .insert("Demo".into(), "ultrafast".into());
                                self.chat.efforts.insert(
                                    "Demo".into(),
                                    vec!["high".into(), "persistent".into()],
                                );
                                self.chat.tier = Some("ultrafast".into());
                                self.chat.effort = "persistent".into();
                                self.chat.entries.insert(
                                    3,
                                    crate::chat::Entry {
                                        id: "summary".into(),
                                        summary: true,
                                        label: tr("思考摘要", "Thinking summary").into(),
                                        body: tr(
                                            "检查资源缓存与重复加载次数",
                                            "Checking cache and repeated loads",
                                        )
                                        .into(),
                                        ..Default::default()
                                    },
                                );
                                if view == "agents" {
                                    self.chat.children = vec![Thread {
                                        id: "agent-1".into(),
                                        agent: "worker · Demo".into(),
                                        status: "idle".into(),
                                        title: tr("检查材质缓存", "Check texture cache").into(),
                                        ..Default::default()
                                    }];
                                    self.show_command("subagents");
                                    self.chat.preview_agent = "agent-1".into();
                                    self.chat.agent_messages=vec![
                                        crate::chat::Entry{user:true,id:"ask".into(),body:tr("检查一下图像缓存。","Check the texture cache.").into(),..Default::default()},
                                        crate::chat::Entry{id:"reply".into(),body:tr("先查一下缓存目录和清理策略。","I'll check the cache location and eviction policy.").into(),..Default::default()},
                                        crate::chat::Entry{id:"output".into(),label:"cargo test --release cache".into(),body:"test result: ok. 4 passed".into(),..Default::default()},
                                        crate::chat::Entry{id:"result".into(),body:tr("已验证。缓存上限是 **24 MiB**，达到上限后先移除最早使用的条目。","Verified. The **24 MiB** cache evicts the oldest entries first.").into(),..Default::default()},
                                    ];
                                }
                            }
                            _ => {}
                        }
                    }
                    self.chat.diff_stats = (2, 2, 1);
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
                    if matches!(
                        std::env::var("VIEW").as_deref(),
                        Ok("workspace-top" | "workspace-top-small" | "workspace-bottom-light")
                    ) {
                        self.chat.active.cwd = r"D:\Projects\game_server".into();
                        self.settings.projects = [
                            r"E:\Lab\playground",
                            r"D:\Projects\Warmpix",
                            r"G:\experiments\2026\Warmpix",
                        ]
                        .map(String::from)
                        .to_vec();
                    }
                    if matches!(
                        std::env::var("VIEW").as_deref(),
                        Ok("welcome" | "workspace-top" | "workspace-top-small")
                    ) {
                        self.chat.active.id.clear();
                        self.chat.entries.clear();
                        self.chat.window = 0;
                        self.chat.usage = 0;
                        self.chat.diff.clear();
                        self.chat.diff_stats = Default::default();
                    }
                    if std::env::var("VIEW").as_deref() == Ok("link-preview") {
                        self.chat.active.cwd =
                            std::env::current_dir().unwrap().display().to_string();
                        ctx.open_url(OpenUrl::new_tab(
                            std::env::var("PREVIEW_FILE")
                                .unwrap_or_else(|_| "preview.rs#L3-L6".into()),
                        ));
                        self.conversation_links(ctx);
                    }
                    self.tools.cwd = self.chat.active.cwd.clone();
                }
                _ => {}
            }
        }
        ctx.request_repaint_after(Duration::from_millis(70));
        let waiting = match self.page {
            Page::Settings => self.chat.waiting("initialize") || self.chat.waiting("account/read"),
            Page::Plugins | Page::SettingsPlugins => {
                self.chat.waiting("initialize")
                    || self.chat.waiting("plugin/installed")
                    || self.chat.waiting("plugin/list")
                    || self.chat.waiting("skills/list")
                    || self.chat.waiting("mcpServerStatus/list")
            }
            _ => false,
        };
        if self.files.open {
            self.files.preview_first(ctx);
        }
        if std::env::var("VIEW").as_deref() == Ok("history-menu") && frame > 6 {
            self.menu_preview(ctx);
        }
        if std::env::var_os("CODEX_RS_CLOSE_TRACE").is_some() {
            return;
        }
        if let Some(probe) = &mut self.scroll_probe {
            probe.sample(ctx);
            return;
        }
        // Record only this smoke fixture's GPU frames, never the desktop.
        if let Ok(path) = std::env::var("CAPTURE_VIDEO")
            && frame >= 12
        {
            if let Some(image) = ctx.input(|i| {
                i.events.iter().find_map(|e| match e {
                    Event::Screenshot { image, .. } => Some(image.clone()),
                    _ => None,
                })
            }) {
                use std::io::Write;
                let bytes: Vec<_> = image.pixels.iter().flat_map(|p| p.to_array()).collect();
                let mut file = std::fs::OpenOptions::new()
                    .append(true)
                    .create(true)
                    .open(path)
                    .unwrap();
                file.write_all(&bytes).unwrap();
                let count = self.capture_frame.unwrap_or_default() + 1;
                self.capture_frame = Some(count);
                if count >= 96 {
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                    return;
                }
            }
            ctx.send_viewport_cmd(ViewportCommand::Screenshot(Default::default()));
            ctx.request_repaint();
            return;
        }
        if frame >= 68
            && self.capture_frame.is_none()
            && !waiting
            && !self.chat.media.pending()
            && !self.files.loading()
            && !self.reader.loading()
            && (!self.reader.visible()
                || ctx.animate_bool(Id::new("detail_motion"), self.details) >= 0.999)
            && !self.changes.pending()
        {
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
