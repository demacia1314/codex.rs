use super::*;
use std::collections::{HashMap, HashSet};
use std::path::Path;

mod library;
pub(super) use library::Scope;

#[derive(Default)]
pub(super) struct Navigation {
    pub search_scope: Scope,
    search_time: Option<Instant>,
    pub searching: bool,
    expanded: HashMap<String, bool>,
    history: Vec<Thread>,
    forward: Vec<Thread>,
    pub rename: Option<String>,
    pub archive: bool,
    pub git: bool,
}

fn row(ui: &mut Ui, art: Art, label: &str, selected: bool, stamp: Option<i64>) -> Response {
    let (rect, response) = ui.allocate_exact_size(
        vec2(
            ui.available_width(),
            if stamp.is_some() { 31.0 } else { 35.0 },
        ),
        Sense::click(),
    );
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let hover = ui
        .ctx()
        .animate_bool(response.id.with("hover"), response.hovered());
    let on = ui.ctx().animate_bool(response.id.with("active"), selected);
    let background = ui.visuals().selection.bg_fill;
    crate::widgets::panel(
        ui.painter(),
        rect,
        background.gamma_multiply(hover * 0.32 + on * 0.62),
        Stroke::NONE,
    );
    if on > 0.0 {
        ui.painter().rect_filled(
            Rect::from_center_size(rect.left_center() + vec2(1.0, 0.0), vec2(2.0, on * 17.0)),
            0,
            accent(ui).gamma_multiply(on),
        );
    }
    let left = rect.left() + if stamp.is_some() { 15.0 } else { 19.0 };
    pixel::paint(
        ui,
        art,
        pos2(left, rect.center().y),
        if stamp.is_some() { 22.0 } else { 25.0 },
        hover,
    );
    let mut right = rect.right() - 6.0;
    if let Some(time) = stamp {
        let clock = chrono::DateTime::from_timestamp(time, 0)
            .map(|date| {
                date.with_timezone(&chrono::Local)
                    .format("%H:%M")
                    .to_string()
            })
            .unwrap_or_default();
        let bounds = ui.painter().text(
            rect.right_center() - vec2(7.0, 0.0),
            Align2::RIGHT_CENTER,
            clock,
            FontId::proportional(12.0),
            muted(ui),
        );
        right = bounds.left() - 10.0;
    }
    let size = TextStyle::Body.resolve(ui.style()).size - if stamp.is_some() { 1.0 } else { 0.0 };
    let start = left + 20.0;
    let galley = WidgetText::from(RichText::new(label).size(size)).into_galley(
        ui,
        Some(TextWrapMode::Truncate),
        (right - start - 2.0).max(1.0),
        TextStyle::Body,
    );
    ui.painter().galley(
        pos2(start + hover * 1.5, rect.center().y - galley.size().y / 2.0),
        galley,
        ink(ui),
    );
    response.on_hover_cursor(CursorIcon::PointingHand)
}

fn thread_art(title: &str) -> Art {
    if title.contains('车') {
        Art::Car
    } else if title.contains("测试") || title.to_lowercase().contains("test") {
        Art::Flask
    } else if title.contains("终端") || title.to_lowercase().contains("terminal") {
        Art::Monitor
    } else if title.contains('网') || title.contains("地图") || title.to_lowercase().contains("web")
    {
        Art::Globe
    } else if title.contains("插件") || title.to_lowercase().contains("plugin") {
        Art::Plugin
    } else if title.contains("文件") || title.to_lowercase().contains("file") {
        Art::Files
    } else {
        Art::Chat
    }
}

fn workspace_choices<'a>(
    current: &'a str,
    saved: &'a [String],
    history: &'a [Thread],
) -> Vec<&'a str> {
    let mut seen = HashSet::new();
    std::iter::once(current)
        .chain(saved.iter().map(String::as_str))
        .chain(history.iter().map(|thread| thread.cwd.as_str()))
        .filter(|path| !path.is_empty() && seen.insert(*path))
        .collect()
}

fn remember_workspace(projects: &mut Vec<String>, cwd: &str) {
    projects.retain(|item| item != cwd);
    projects.insert(0, cwd.to_owned());
}

impl App {
    pub(super) fn project(&mut self) {
        if !self.chat.busy
            && let Some(folder) = rfd::FileDialog::new()
                .set_title(crate::i18n::text("选择工作目录"))
                .pick_folder()
        {
            self.select_workspace(folder.display().to_string());
        }
    }

    fn select_workspace(&mut self, cwd: String) {
        if self.chat.busy {
            return;
        }
        let folder = Path::new(&cwd);
        if !folder.is_absolute() || !folder.is_dir() {
            self.notice = format!(
                "{} · {cwd}",
                tr("项目目录不存在", "Project directory not found")
            );
            return;
        }
        if self.settings.projects.first() != Some(&cwd) {
            remember_workspace(&mut self.settings.projects, &cwd);
            remember_workspace(&mut self.edit.projects, &cwd);
            self.persist();
        }
        self.nav.expanded.insert(cwd.clone(), true);
        if self.chat.active.cwd == cwd {
            self.page = Page::Chat;
            self.focus_draft = true;
            return;
        }
        if !self.chat.active.cwd.is_empty() {
            self.nav.history.push(self.chat.active.clone());
        }
        self.nav.forward.clear();

        // Keep unsent input and model choices, but start a fresh thread so
        // permissions, tools and conversation state belong to this workspace.
        let draft = std::mem::take(&mut self.chat.draft);
        let images = std::mem::take(&mut self.chat.images);
        let effort = std::mem::take(&mut self.chat.effort);
        let tier = self.chat.tier.take();
        let model = std::mem::take(&mut self.chat.model);
        let pool = self.chat.pool;
        let plan = self.chat.plan_mode;
        let expanded = self.expanded_draft;
        self.new_chat(cwd);
        self.chat.draft = draft;
        self.chat.images = images;
        self.chat.effort = effort;
        self.chat.tier = tier;
        self.chat.model = model;
        self.chat.pool = pool;
        self.chat.plan_mode = plan;
        self.expanded_draft = expanded;
    }

    pub(super) fn workspace_picker(&mut self, ui: &mut Ui) {
        self.workspace_menu(
            ui,
            (ui.available_width() - if self.chat.busy { 292.0 } else { 238.0 }).clamp(36.0, 172.0),
        );
    }

    fn workspace_menu(&mut self, ui: &mut Ui, max_width: f32) {
        let cwd = &self.chat.active.cwd;
        let name = if cwd.is_empty() {
            crate::i18n::text("选择项目")
        } else {
            file_name(cwd)
        };
        let icon = char::from(Icon::FolderOpen);
        let label = if max_width < 112.0 {
            icon.to_string()
        } else if max_width < 145.0 {
            format!("{icon}  {name}")
        } else {
            format!("{icon}  {name}  {}", char::from(Icon::ChevronDown))
        };
        let response = ui
            .scope(|ui| {
                ui.set_max_width(max_width);
                ui.add_enabled(
                    !self.chat.busy,
                    crate::widgets::Button::new(RichText::new(label).size(14.0))
                        .frame_when_inactive(false),
                )
            })
            .inner;
        if self.chat.busy {
            response.on_disabled_hover_text(tr(
                "任务结束后可切换工作区",
                "Switch workspaces after the turn finishes",
            ));
            return;
        }
        let tip = tr("切换工作区", "Switch workspace");
        let response = response.on_hover_text(format!("{tip}\n{cwd}").trim_end());
        let mut chosen = None;
        Popup::menu(&response).show(|ui| {
            ui.set_width((ui.ctx().content_rect().width() - 40.0).clamp(160.0, 360.0));
            ui.strong(tip);
            if !self.chat.active.id.is_empty() {
                ui.weak(tr(
                    "切换工作区将新建对话并保留草稿。",
                    "Switching starts a new chat with your draft.",
                ));
            }
            let projects = workspace_choices(cwd, &self.settings.projects, &self.chat.history);
            if !projects.is_empty() {
                ui.separator();
                ScrollArea::vertical().max_height(245.0).show(ui, |ui| {
                    for project in projects {
                        if ui
                            .pixel_selectable_label(project == cwd, project)
                            .on_hover_text(project)
                            .clicked()
                        {
                            chosen = Some(project.to_owned());
                            ui.close();
                        }
                    }
                });
            }
            ui.separator();
            if ui.pixel_button(crate::i18n::text("打开项目")).clicked() {
                chosen = Some(String::new());
                ui.close();
            }
        });
        if let Some(path) = chosen {
            if path.is_empty() {
                self.project();
            } else {
                self.select_workspace(path);
            }
        }
    }

    fn jump(&mut self, target: Thread) {
        if self.chat.busy {
            return;
        }
        if target.id.is_empty() {
            self.new_chat(target.cwd);
        } else {
            self.chat.open(target);
            self.page = Page::Chat;
        }
        self.entered = Instant::now();
    }

    pub(super) fn sidebar(&mut self, ctx: &Context) {
        let width = (ctx.content_rect().width() * 0.226).clamp(236.0, 292.0);
        let shown = ease(ctx.animate_bool_with_time(
            Id::new("nav_motion"),
            self.sidebar || self.page.is_settings(),
            ctx.style().animation_time * 1.25,
        ));
        if shown <= 0.0 {
            return;
        }
        SidePanel::left("left")
            .exact_width(width * shown)
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::NONE.fill(ctx.style().visuals.faint_bg_color))
            .show(ctx, |ui| {
                let bounds = ui.max_rect();
                let mut inner = ui.new_child(
                    UiBuilder::new()
                        .max_rect(Rect::from_min_size(
                            pos2(bounds.right() - width + 10.0, bounds.top()),
                            vec2(width - 20.0, bounds.height()),
                        ))
                        .layout(Layout::top_down(Align::Min)),
                );
                inner.set_clip_rect(bounds);
                inner.multiply_opacity(shown.sqrt());
                self.sidebar_inner(&mut inner);
                ui.painter()
                    .vline(bounds.right() - 0.5, bounds.y_range(), line(ui));
            });
    }

    fn settings_navigation(&mut self, ui: &mut Ui) {
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if tool(ui, Icon::ArrowLeft, crate::i18n::text("返回对话")).clicked() {
                self.page = Page::Chat;
            }
            ui.heading(crate::i18n::text("设置"));
        });
        ui.add_space(14.0);
        ScrollArea::vertical()
            .id_salt("settings-nav")
            .show(ui, |ui| {
                for (page, art, label) in [
                    (Page::Settings, Art::Monitor, tr("通用", "General")),
                    (
                        Page::Account,
                        Art::Avatar,
                        tr("账号与引擎", "Account & engine"),
                    ),
                    (
                        Page::Appearance,
                        Art::Star,
                        tr("外观与字体", "Appearance & fonts"),
                    ),
                    (
                        Page::Providers,
                        Art::Network,
                        tr("供应商与模型", "Providers & models"),
                    ),
                    (Page::Log, Art::Files, crate::i18n::text("路由日志")),
                    (Page::Projects, Art::Folder, tr("项目", "Projects")),
                    (
                        Page::Updates,
                        Art::Globe,
                        tr("更新与关于", "Updates & about"),
                    ),
                ] {
                    if row(ui, art, label, self.page == page, None).clicked() {
                        self.page = page;
                        self.notice.clear();
                    }
                }
                ui.add_space(8.0);
                ui.separator();
                if row(
                    ui,
                    Art::Plugin,
                    tr("插件、MCP 与技能", "Plugins, MCP & skills"),
                    false,
                    None,
                )
                .clicked()
                {
                    self.page = Page::Plugins;
                    self.extensions_ui = Default::default();
                    self.extensions();
                }
                if row(ui, Art::Chat, crate::i18n::text("返回对话"), false, None).clicked() {
                    self.page = Page::Chat;
                }
            });
    }

    fn sidebar_inner(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing = vec2(4.0, 2.0);
        if self.page.is_settings() {
            self.settings_navigation(ui);
            return;
        }
        let full = ui.max_rect();
        ui.horizontal_centered_height(38.0, |ui| {
            let (rect, drag) = ui.allocate_exact_size(vec2(106.0, 36.0), Sense::click_and_drag());
            if drag.drag_started() {
                ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
            }
            let font = FontId::monospace(20.0);
            let word = ui.painter().text(
                rect.left_center() + vec2(6.0, 0.0),
                Align2::LEFT_CENTER,
                "codex",
                font.clone(),
                ink(ui),
            );
            let rust = if ui.visuals().dark_mode {
                Color32::from_rgb(255, 124, 78)
            } else {
                Color32::from_rgb(194, 67, 21)
            };
            ui.painter()
                .text(word.right_center(), Align2::LEFT_CENTER, ".rs", font, rust);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if tool(ui, Icon::ArrowRight, crate::i18n::text("前进")).clicked()
                    && !self.chat.busy
                    && let Some(target) = self.nav.forward.pop()
                {
                    self.nav.history.push(self.chat.active.clone());
                    self.jump(target);
                }
                if tool(ui, Icon::ArrowLeft, crate::i18n::text("后退")).clicked() && !self.chat.busy
                {
                    if self.page != Page::Chat {
                        self.page = Page::Chat;
                    } else if let Some(target) = self.nav.history.pop() {
                        self.nav.forward.push(self.chat.active.clone());
                        self.jump(target);
                    }
                }
                if tool(ui, Icon::Menu, crate::i18n::text("收起侧栏")).clicked() {
                    self.sidebar = false;
                }
            });
        });
        ui.painter()
            .hline(full.x_range().expand(10.0), full.top() + 38.0, line(ui));
        ui.add_space(9.0);
        if row(ui, Art::Write, crate::i18n::text("新建对话"), false, None).clicked()
            && !self.chat.busy
        {
            self.nav.history.push(self.chat.active.clone());
            self.nav.forward.clear();
            self.new_chat(self.chat.active.cwd.clone());
        }
        if row(
            ui,
            Art::Search,
            crate::i18n::text("搜索"),
            self.nav.searching,
            None,
        )
        .clicked()
        {
            self.nav.searching = !self.nav.searching;
            self.focus_search = self.nav.searching;
        }
        if row(
            ui,
            Art::Plugin,
            crate::i18n::text("插件"),
            self.page == Page::Plugins,
            None,
        )
        .clicked()
        {
            self.page = Page::Plugins;
            self.extensions_ui = Default::default();
            self.extensions();
        }
        if row(
            ui,
            Art::Bot,
            crate::i18n::text("自动化"),
            self.page == Page::Routines,
            None,
        )
        .clicked()
        {
            self.page = Page::Routines;
        }
        if row(
            ui,
            Art::Network,
            crate::i18n::text("供应商"),
            matches!(self.page, Page::Providers | Page::Log),
            None,
        )
        .clicked()
        {
            self.page = Page::Providers;
        }
        ui.separator();
        if self.nav.searching {
            ui.horizontal(|ui| {
                let field = ui.add(
                    crate::widgets::TextEdit::singleline(&mut self.search)
                        .hint_text(tr("标题、消息或项目", "Title, message or project"))
                        .char_limit(4096)
                        .desired_width(ui.available_width() - 54.0),
                );
                if field.changed() {
                    self.nav.search_time = Some(Instant::now());
                    self.chat.invalidate_search();
                }
                if self.focus_search {
                    field.request_focus();
                    self.focus_search = false;
                }
                if tool(ui, Icon::X, crate::i18n::text("退出搜索")).clicked()
                    || ui.input(|input| input.key_pressed(Key::Escape))
                {
                    self.nav.searching = false;
                    self.search.clear();
                    self.chat.invalidate_search();
                    self.focus_draft = true;
                }
            });
        }
        let library = self.history_modes(ui);
        let available = (ui.available_height() - 61.0).max(70.0);
        let mut open = None;
        let mut pin = None;
        let mut project = None;
        let mut refresh = false;
        let query = if self.nav.searching {
            self.search.to_lowercase()
        } else {
            String::new()
        };
        if library {
            open = self.history_results(ui, available);
        } else {
            ScrollArea::vertical()
                .id_salt("tree")
                .auto_shrink([false, false])
                .max_height(available)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let mut groups: Vec<(String, Vec<&Thread>)> = self
                        .settings
                        .projects
                        .iter()
                        .map(|path| (path.clone(), Vec::new()))
                        .collect();
                    let mut pinned = Vec::new();
                    for thread in &self.chat.history {
                        if !query.is_empty()
                            && !thread.title.to_lowercase().contains(&query)
                            && !thread.cwd.to_lowercase().contains(&query)
                        {
                            continue;
                        }
                        if self.settings.pinned.contains(&thread.id) {
                            pinned.push(thread);
                            continue;
                        }
                        if let Some((_, entries)) =
                            groups.iter_mut().find(|group| group.0 == thread.cwd)
                        {
                            entries.push(thread);
                        } else {
                            groups.push((thread.cwd.clone(), vec![thread]));
                        }
                    }
                    if !pinned.is_empty() {
                        ui.label(
                            RichText::new(crate::i18n::text("  已置顶"))
                                .color(muted(ui))
                                .size(15.0),
                        );
                        for thread in pinned {
                            let response = row(
                                ui,
                                Art::Star,
                                &thread.title,
                                self.chat.active.id == thread.id,
                                None,
                            );
                            if response.clicked() {
                                open = Some(thread.clone());
                            }
                            response.context_menu(|ui| {
                                if ui.pixel_button(crate::i18n::text("取消置顶")).clicked() {
                                    pin = Some(thread.id.clone());
                                    ui.close();
                                }
                            });
                        }
                        ui.separator();
                    }
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(crate::i18n::text("  项目")).size(15.0));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if tool(ui, Icon::FolderPlus, crate::i18n::text("添加项目")).clicked()
                            {
                                project = Some(String::new());
                            }
                            if tool(ui, Icon::RefreshCw, crate::i18n::text("刷新会话")).clicked()
                                && self.chat.ready
                            {
                                refresh = true;
                            }
                        });
                    });
                    if groups.is_empty()
                        && query.is_empty()
                        && row(ui, Art::Folder, crate::i18n::text("打开项目"), false, None)
                            .clicked()
                    {
                        project = Some(String::new());
                    }
                    for (index, (cwd, threads)) in groups.into_iter().enumerate() {
                        if !query.is_empty() && threads.is_empty() {
                            continue;
                        }
                        let expanded = self
                            .nav
                            .expanded
                            .entry(cwd.clone())
                            .or_insert(index == 0 || self.chat.active.cwd == cwd);
                        let visible = *expanded || !query.is_empty();
                        let folder = if cwd.is_empty() {
                            crate::i18n::text("本地")
                        } else {
                            file_name(&cwd)
                        };
                        ui.push_id(&cwd, |ui| {
                            ui.horizontal(|ui| {
                                let (rect, click) =
                                    ui.allocate_exact_size(vec2(15.0, 29.0), Sense::click());
                                let angle = ui.ctx().animate_bool(click.id, visible)
                                    * std::f32::consts::FRAC_PI_2;
                                let rotate = emath::Rot2::from_angle(angle);
                                let points = [vec2(-3.0, -5.0), vec2(4.0, 0.0), vec2(-3.0, 5.0)]
                                    .into_iter()
                                    .map(|point| rect.center() + rotate * point)
                                    .collect();
                                ui.painter().add(Shape::convex_polygon(
                                    points,
                                    ink(ui),
                                    Stroke::NONE,
                                ));
                                let folder_row =
                                    row(ui, Art::Folder, folder, false, None).on_hover_text(&cwd);
                                if click.clicked() {
                                    *expanded = !*expanded;
                                }
                                if folder_row.clicked() {
                                    if threads.is_empty() {
                                        project = Some(cwd.clone());
                                    } else {
                                        *expanded = !*expanded;
                                    }
                                }
                                folder_row.context_menu(|ui| {
                                    if ui.pixel_button(crate::i18n::text("在此新建对话")).clicked()
                                    {
                                        project = Some(cwd.clone());
                                        ui.close();
                                    }
                                });
                            });
                            let amount = ease(ui.ctx().animate_bool(ui.id().with("fold"), visible));
                            if amount > 0.0 && !threads.is_empty() {
                                let height = threads.len() as f32 * 33.0 - 2.0;
                                let (rect, _) = ui.allocate_exact_size(
                                    vec2(ui.available_width(), height * amount),
                                    Sense::hover(),
                                );
                                let mut tree =
                                    ui.new_child(UiBuilder::new().max_rect(Rect::from_min_size(
                                        rect.min + vec2(11.0, 0.0),
                                        vec2(rect.width() - 11.0, height),
                                    )));
                                tree.set_clip_rect(ui.clip_rect().intersect(rect));
                                tree.multiply_opacity(amount);
                                for thread in threads {
                                    let response = row(
                                        &mut tree,
                                        thread_art(&thread.title),
                                        &thread.title,
                                        self.chat.active.id == thread.id && self.page == Page::Chat,
                                        Some(thread.updated),
                                    );
                                    if response.clicked() {
                                        open = Some(thread.clone());
                                    }
                                    response.context_menu(|ui| {
                                        if ui.pixel_button(crate::i18n::text("置顶会话")).clicked()
                                        {
                                            pin = Some(thread.id.clone());
                                            ui.close();
                                        }
                                        if ui.pixel_button(crate::i18n::text("复制目录")).clicked()
                                        {
                                            ui.ctx().copy_text(thread.cwd.clone());
                                            ui.close();
                                        }
                                    });
                                    if response.hovered() {
                                        response.on_hover_text(format!(
                                            "{}\n{}",
                                            thread.title,
                                            age(thread.updated)
                                        ));
                                    }
                                }
                            }
                        });
                    }
                    if self.chat.cursor.is_some()
                        && ui.pixel_button(crate::i18n::text("加载更多")).clicked()
                    {
                        self.chat.list(true);
                    }
                });
        }
        if refresh {
            self.chat.list(false);
        }
        if let Some(id) = pin {
            if self.settings.pinned.contains(&id) {
                self.settings.pinned.retain(|item| *item != id);
            } else {
                self.settings.pinned.push(id);
            }
            self.persist();
        }
        if let Some(cwd) = project {
            if cwd.is_empty() {
                self.project();
            } else {
                self.new_chat(cwd);
            }
        }
        if let Some(thread) = open
            && !self.chat.busy
        {
            self.nav.history.push(self.chat.active.clone());
            self.nav.forward.clear();
            self.jump(thread);
            if library && !self.search.trim().is_empty() {
                self.find.open(self.search.trim());
            }
        }
        ui.separator();
        ui.horizontal_centered_height(46.0, |ui| {
            if pixel::button(ui, Art::Avatar, crate::i18n::text("本地设置")).clicked() {
                self.page = Page::Settings;
            }
            // The project name is also visible above the composer. In a narrow
            // sidebar, keep a distinct folder button with the full path on hover.
            self.workspace_menu(ui, (ui.available_width() - 95.0).max(36.0));
            let (dot, status) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
            status.on_hover_text(self.engine_status());
            ui.painter().circle_filled(
                dot.center(),
                3.0,
                if self.chat.ready {
                    accent(ui)
                } else {
                    muted(ui)
                },
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let settings = tool(ui, Icon::Settings, crate::i18n::text("设置"));
                if matches!(
                    self.updater.state,
                    crate::update::State::Available(_) | crate::update::State::Ready(..)
                ) {
                    ui.painter().rect_filled(
                        Rect::from_center_size(
                            settings.rect.right_top() + vec2(-4.0, 4.0),
                            Vec2::splat(6.0),
                        ),
                        0,
                        accent(ui),
                    );
                }
                if settings.clicked() {
                    self.page = Page::Settings;
                }
                if tool(
                    ui,
                    if ui.visuals().dark_mode {
                        Icon::Sun
                    } else {
                        Icon::Moon
                    },
                    crate::i18n::text("切换深色 / 浅色"),
                )
                .clicked()
                {
                    self.switch_mode();
                }
                ui.separator();
            });
        });
    }
}

pub(super) trait Bar {
    fn horizontal_centered_height(&mut self, height: f32, body: impl FnOnce(&mut Ui));
}
impl Bar for Ui {
    fn horizontal_centered_height(&mut self, height: f32, body: impl FnOnce(&mut Ui)) {
        self.allocate_ui_with_layout(
            vec2(self.available_width(), height),
            Layout::left_to_right(Align::Center),
            body,
        );
    }
}

impl App {
    pub(super) fn header(&mut self, ctx: &Context) {
        let max = ctx.input(|input| input.viewport().maximized.unwrap_or(false));
        TopBottomPanel::top("titlebar")
            .exact_height(39.0)
            .show_separator_line(false)
            .frame(Frame::NONE)
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                ui.horizontal_centered_height(38.0, |ui| {
                    ui.add_space(9.0);
                    if !self.sidebar
                        && !self.page.is_settings()
                        && tool(ui, Icon::Menu, crate::i18n::text("展开侧栏")).clicked()
                    {
                        self.sidebar = true;
                    }
                    if self.page != Page::Chat
                        && !self.page.is_settings()
                        && tool(ui, Icon::ArrowLeft, crate::i18n::text("返回对话")).clicked()
                    {
                        self.page = Page::Chat;
                    }
                    if !self.page.is_settings()
                        && pixel::button(ui, Art::Folder, crate::i18n::text("打开项目")).clicked()
                    {
                        self.project();
                    }
                    let wide = ui.available_width() > 670.0;
                    let title = match self.page {
                        Page::Chat => self.chat.active.title.as_str(),
                        Page::Plugins => crate::i18n::text("插件"),
                        Page::Routines => crate::i18n::text("自动化"),
                        _ => crate::i18n::text("设置"),
                    };
                    let name = file_name(&self.chat.active.cwd);
                    let space = (ui.available_width() - if wide { 387.0 } else { 278.0 })
                        .clamp(44.0, 420.0);
                    let (rect, drag) =
                        ui.allocate_exact_size(vec2(space, 33.0), Sense::click_and_drag());
                    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
                    let project = !name.is_empty() && self.page == Page::Chat && space > 205.0;
                    let width = if project { space * 0.66 } else { space };
                    let label = WidgetText::from(RichText::new(title).size(16.0)).into_galley(
                        ui,
                        Some(TextWrapMode::Truncate),
                        width,
                        TextStyle::Body,
                    );
                    let offset = label.size().x + 10.0;
                    painter.galley(
                        rect.left_center() - vec2(0.0, label.size().y * 0.5),
                        label,
                        ink(ui),
                    );
                    if project {
                        let project =
                            WidgetText::from(RichText::new(format!("/  {name}")).size(14.0))
                                .into_galley(
                                    ui,
                                    Some(TextWrapMode::Truncate),
                                    space - offset,
                                    TextStyle::Body,
                                );
                        painter.galley(
                            rect.left_center() + vec2(offset, -project.size().y * 0.5),
                            project,
                            muted(ui),
                        );
                    }
                    if drag.drag_started() {
                        ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                    }
                    if drag.double_clicked() {
                        ctx.send_viewport_cmd(ViewportCommand::Maximized(!max));
                    }
                    if !self.page.is_settings() {
                        ui.pixel_menu_button(icon(Icon::Ellipsis, 17.0), |ui| {
                            if ui
                                .pixel_button(tr("已归档会话", "Archived chats"))
                                .clicked()
                            {
                                self.browse_archive("");
                                ui.close();
                            }
                            if ui
                                .pixel_button(tr("项目文件  Ctrl+P", "Project files  Ctrl+P"))
                                .clicked()
                            {
                                self.open_files(false, "");
                                ui.close();
                            }
                            if ui
                                .pixel_button(tr(
                                    "搜索项目内容  Ctrl+Shift+F",
                                    "Find in files  Ctrl+Shift+F",
                                ))
                                .clicked()
                            {
                                self.open_files(true, "");
                                ui.close();
                            }
                            if ui
                                .pixel_button(tr(
                                    "Git 文件变更  Ctrl+Shift+G",
                                    "Git changes  Ctrl+Shift+G",
                                ))
                                .clicked()
                            {
                                self.changes.open(ui.ctx(), &self.chat.active.cwd);
                                ui.close();
                            }
                            if ui
                                .pixel_button(tr("草稿  Ctrl+Shift+D", "Drafts  Ctrl+Shift+D"))
                                .clicked()
                            {
                                self.shelf.show(ui.ctx());
                                ui.close();
                            }
                            if ui
                                .pixel_button(tr("保存当前草稿  Ctrl+S", "Save draft  Ctrl+S"))
                                .clicked()
                            {
                                self.save_draft();
                                ui.close();
                            }
                            ui.add_enabled_ui(
                                !self.chat.busy && !self.chat.active.id.is_empty(),
                                |ui| {
                                    if ui.pixel_button(crate::i18n::text("重命名会话")).clicked()
                                    {
                                        self.nav.rename = Some(self.chat.active.title.clone());
                                        ui.close();
                                    }
                                    if ui.pixel_button(crate::i18n::text("分支对话")).clicked()
                                    {
                                        self.chat.fork(&self.chat.active.id.clone(), false);
                                        self.page = Page::Chat;
                                        ui.close();
                                    }
                                    if ui.pixel_button(crate::i18n::text("归档会话")).clicked()
                                    {
                                        self.nav.archive = true;
                                        ui.close();
                                    }
                                },
                            );
                            if ui.pixel_button(crate::i18n::text("切换主题")).clicked() {
                                self.switch_mode();
                                ui.close();
                            }
                            if ui.pixel_button(crate::i18n::text("供应商与路由")).clicked() {
                                self.page = Page::Providers;
                                ui.close();
                            }
                        });
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(3.0);
                        if tool(ui, Icon::X, crate::i18n::text("关闭窗口")).clicked() {
                            ctx.send_viewport_cmd(ViewportCommand::Close);
                        }
                        if tool(
                            ui,
                            if max { Icon::Copy } else { Icon::Square },
                            crate::i18n::text("最大化 / 还原"),
                        )
                        .clicked()
                        {
                            ctx.send_viewport_cmd(ViewportCommand::Maximized(!max));
                        }
                        if tool(ui, Icon::Minus, crate::i18n::text("最小化")).clicked() {
                            ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
                        }
                        if self.page.is_settings() {
                            let drag = ui.allocate_response(
                                vec2(ui.available_width(), 34.0),
                                Sense::click_and_drag(),
                            );
                            if drag.drag_started() {
                                ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                            }
                            if drag.double_clicked() {
                                ctx.send_viewport_cmd(ViewportCommand::Maximized(!max));
                            }
                            return;
                        }
                        ui.separator();
                        if tool(ui, Icon::PanelRight, crate::i18n::text("工作详情")).clicked() {
                            self.page = Page::Chat;
                            self.details = !self.details;
                            self.nav.git = false;
                        }
                        let terminal = pixel::button(ui, Art::Terminal, "PowerShell  ·  Ctrl+`");
                        let energy = ctx.animate_bool(
                            terminal.id.with("terminal"),
                            self.console.open && self.page == Page::Chat,
                        );
                        let center = terminal.rect.center_bottom() + vec2(0.0, 2.0);
                        ui.painter().hline(
                            center.x - 11.0 * energy..=center.x + 11.0 * energy,
                            center.y,
                            Stroke::new(2.0_f32, accent(ui).gamma_multiply(energy)),
                        );
                        if terminal.clicked() {
                            self.toggle_console();
                        }
                        if wide {
                            if ui
                                .add(
                                    crate::widgets::Button::new(if crate::i18n::english() {
                                        format!("Commit  {}", char::from(Icon::ChevronDown))
                                    } else {
                                        format!("提交  {}", char::from(Icon::ChevronDown))
                                    })
                                    .frame_when_inactive(false),
                                )
                                .clicked()
                            {
                                self.open_git();
                            }
                            ui.label(icon(Icon::GitBranch, 17.0).color(accent(ui)));
                            if pixel::button(
                                ui,
                                Art::Monitor,
                                crate::i18n::text("在资源管理器中打开"),
                            )
                            .clicked()
                                && !self.chat.active.cwd.is_empty()
                            {
                                let _ = std::process::Command::new("explorer.exe")
                                    .arg(&self.chat.active.cwd)
                                    .spawn();
                            }
                        } else if tool(ui, Icon::GitBranch, "Git").clicked() {
                            self.open_git();
                        }
                        let (_, drag) = ui.allocate_exact_size(
                            vec2(ui.available_width().max(1.0), 34.0),
                            Sense::click_and_drag(),
                        );
                        if drag.drag_started() {
                            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                        }
                        if drag.double_clicked() {
                            ctx.send_viewport_cmd(ViewportCommand::Maximized(!max));
                        }
                    });
                });
                ui.painter().hline(
                    ui.max_rect().x_range(),
                    ui.max_rect().bottom() - 0.5,
                    line(ui),
                );
            });
    }

    pub(super) fn resize(&self, ctx: &Context) {
        if ctx.input(|input| input.viewport().maximized.unwrap_or(false)) {
            return;
        }
        let Some(pos) = ctx.pointer_hover_pos() else {
            return;
        };
        let area = ctx.content_rect();
        use ResizeDirection::*;
        let edge = match (
            pos.x < 5.0,
            pos.x > area.right() - 5.0,
            pos.y < 5.0,
            pos.y > area.bottom() - 5.0,
        ) {
            (true, _, true, _) => (NorthWest, CursorIcon::ResizeNwSe),
            (_, true, true, _) => (NorthEast, CursorIcon::ResizeNeSw),
            (true, _, _, true) => (SouthWest, CursorIcon::ResizeNeSw),
            (_, true, _, true) => (SouthEast, CursorIcon::ResizeNwSe),
            (true, _, _, _) => (West, CursorIcon::ResizeHorizontal),
            (_, true, _, _) => (East, CursorIcon::ResizeHorizontal),
            (_, _, true, _) => (North, CursorIcon::ResizeVertical),
            (_, _, _, true) => (South, CursorIcon::ResizeVertical),
            _ => return,
        };
        ctx.set_cursor_icon(edge.1);
        if ctx.input(|input| input.pointer.primary_pressed()) {
            ctx.send_viewport_cmd(ViewportCommand::BeginResize(edge.0));
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_menu_deduplicates_current_saved_and_historical_paths() {
        let mut saved = vec![String::from("alpha"), String::from("beta")];
        let history = ["beta", "gamma", "alpha", ""].map(|path| Thread {
            cwd: path.into(),
            ..Default::default()
        });
        assert_eq!(
            workspace_choices("beta", &saved, &history),
            ["beta", "alpha", "gamma"]
        );
        remember_workspace(&mut saved, "beta");
        assert_eq!(saved, ["beta", "alpha"]);
        remember_workspace(&mut saved, "gamma");
        assert_eq!(
            workspace_choices("", &saved, &history),
            ["gamma", "beta", "alpha"]
        );
    }

    #[tokio::test]
    async fn workspace_switch_keeps_draft_and_never_retargets_an_existing_thread() {
        let destination = tempfile::tempdir().unwrap();
        let cwd = destination.path().display().to_string();
        let mut settings = Settings::default();
        // The selected path is already first so no user settings are written.
        settings.projects.push(cwd.clone());
        let gateway = Gateway::new(settings.clone()).unwrap();
        let mut app = App::new(&Context::default(), settings, gateway);
        app.chat.active.id = "old-thread".into();
        app.chat.active.cwd = "old-project".into();
        app.chat.draft = "测试 Hello".into();
        app.chat.images = vec!["sample.png".into()];
        app.chat.effort = "high".into();
        app.chat.model = "example".into();
        app.chat.tier = Some("priority".into());
        app.chat.pool = true;
        app.chat.plan_mode = true;
        app.chat.busy = true;
        app.select_workspace(cwd.clone());
        assert_eq!(app.chat.active.id, "old-thread");
        app.chat.busy = false;
        app.select_workspace("relative".into());
        assert_eq!(app.chat.active.id, "old-thread");
        app.select_workspace(cwd.clone());
        assert_eq!(app.chat.active.cwd, cwd);
        assert!(app.chat.active.id.is_empty());
        assert_eq!(app.chat.draft, "测试 Hello");
        assert_eq!(app.chat.images, ["sample.png"]);
        assert_eq!(app.chat.effort, "high");
        assert_eq!(app.chat.tier.as_deref(), Some("priority"));
        assert_eq!(app.chat.model, "example");
        assert!(app.chat.pool && app.chat.plan_mode);
        assert_eq!(app.nav.history.len(), 1);
        assert_eq!(app.nav.history[0].id, "old-thread");
        app.select_workspace(cwd);
        assert_eq!(app.nav.history.len(), 1);
    }
}
