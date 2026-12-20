use super::*;
use codex_link::network::{self, Route};

mod typography;

pub(super) fn shortcuts(ui: &mut Ui) {
    for (name, key) in [
        (tr("新建对话", "New chat"), "Ctrl + N"),
        (tr("设备与好友", "Devices & friends"), "Ctrl + Shift + L"),
        (tr("搜索对话", "Search chats"), "Ctrl + K"),
        (tr("聊天内查找", "Find in chat"), "Ctrl + F"),
        (
            tr("项目文件", "Project files"),
            "Ctrl + P / Ctrl + Shift + E",
        ),
        (tr("搜索项目内容", "Find in files"), "Ctrl + Shift + F"),
        (tr("加密保存草稿", "Save encrypted draft"), "Ctrl + S"),
        (tr("Git 文件变更", "Git changes"), "Ctrl + Shift + G"),
        (tr("打开草稿", "Open drafts"), "Ctrl + Shift + D"),
        (
            tr("聊天开头或末尾", "First or last message"),
            "Ctrl + Home / End",
        ),
        (tr("切换侧栏", "Toggle sidebar"), "Ctrl + B"),
        (tr("归档当前会话", "Archive chat"), "Ctrl + Shift + A"),
        (tr("查看快捷键", "Show shortcuts"), "Ctrl + /"),
        (tr("打开设置", "Open settings"), "Ctrl + ,"),
        (tr("切换终端", "Toggle terminal"), "Ctrl + `"),
        (tr("输入换行", "Insert newline"), "Shift + Enter"),
        (tr("补全或排队", "Complete or queue"), "Tab"),
    ] {
        let width = ui.available_width();
        let parts: Vec<_> = key
            .split(" / ")
            .enumerate()
            .flat_map(|(i, keys)| {
                (i > 0)
                    .then_some(None)
                    .into_iter()
                    .chain(keys.split(" + ").map(Some))
            })
            .map(|part| {
                let label = ui.painter().layout_no_wrap(
                    part.unwrap_or("/").to_owned(),
                    FontId::monospace(13.),
                    ink(ui),
                );
                let w = if part.is_some() {
                    (label.size().x + 16.).max(27.)
                } else {
                    14.
                };
                (label, w, part.is_some())
            })
            .collect();
        let keys_width = parts.iter().map(|(_, w, _)| w + 4.).sum::<f32>() - 4.;
        let caption = ui.painter().layout_no_wrap(
            name.to_owned(),
            TextStyle::Body.resolve(ui.style()),
            ink(ui),
        );
        let caps = |ui: &mut Ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            for (label, w, is_key) in parts {
                let (r, _) = ui.allocate_exact_size(vec2(w, 25.), Sense::hover());
                if !ui.is_rect_visible(r) {
                    continue;
                }
                if is_key {
                    crate::widgets::panel(
                        ui.painter(),
                        r,
                        surface(ui),
                        Stroke::new(1_f32, line(ui).color),
                    );
                }
                ui.painter()
                    .galley(r.center() - label.size() * 0.5, label, ink(ui));
            }
        };
        if caption.size().x + keys_width + 24. > width {
            ui.label(name);
            ui.horizontal_wrapped(caps);
        } else {
            ui.horizontal(|ui| {
                ui.label(caption);
                ui.add_space((ui.available_width() - keys_width).max(0.));
                caps(ui);
            });
        }
    }
}

// Both lists live in the page's ScrollArea. Reserve their full extent once,
// without creating a nested scroll region or measuring every path each pass.
fn visible_rows<T: std::hash::Hash>(
    ui: &mut Ui,
    height: f32,
    rows: impl ExactSizeIterator<Item = T>,
    mut draw: impl FnMut(&mut Ui, T),
) {
    let total = rows.len();
    if total == 0 {
        return;
    }
    let spacing = ui.spacing().item_spacing.y;
    let pitch = height + spacing;
    let (_, bounds) = ui.allocate_space(vec2(ui.available_width(), pitch * total as f32 - spacing));
    let mut list = ui.new_child(UiBuilder::new().max_rect(bounds));
    if !list.is_rect_visible(bounds) {
        return;
    }
    let clip = list.clip_rect().intersect(bounds);
    let start = ((clip.top() - bounds.top()) / pitch).floor() as usize;
    let end = (((clip.bottom() - bounds.top()) / pitch).ceil() as usize).min(total);
    list.skip_ahead_auto_ids(start);
    for (i, row) in rows.enumerate().take(end).skip(start) {
        let rect = Rect::from_min_size(
            bounds.min + vec2(0., pitch * i as f32),
            vec2(bounds.width(), height),
        );
        let mut child = list.new_child(
            UiBuilder::new()
                .max_rect(rect)
                .id_salt(&row)
                .layout(Layout::left_to_right(Align::Center)),
        );
        draw(&mut child, row);
    }
}

impl App {
    pub fn preferences(&mut self, ctx: &Context) {
        self.settings_footer(ctx);
        CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
            // Keep text at full contrast on rapid switches; selection feedback
            // is local to the sidebar so changing tabs never flashes the page.
            ScrollArea::vertical()
                .id_salt(self.page as u8)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let max = (ui.available_width()
                        - if ui.available_width() < 550. {
                            24.
                        } else {
                            52.
                        })
                    .clamp(1., 840.);
                    ui.horizontal_top(|ui| {
                        ui.add_space((ui.available_width() - max) / 2.0 - 6.0);
                        // ScrollArea's salt only scopes its scroll state. Its child
                        // controls need their own page IDs for focus and animation.
                        let content = UiBuilder::new()
                            .id_salt(("settings-content", self.page as u8))
                            .layout(Layout::top_down(Align::Min));
                        ui.scope_builder(content, |ui| {
                            ui.set_width(max);
                            ui.visuals_mut().extreme_bg_color = ui.visuals().faint_bg_color;
                            ui.visuals_mut().widgets.inactive.bg_stroke = line(ui);
                            ui.visuals_mut().widgets.hovered.bg_stroke =
                                Stroke::new(1.0_f32, muted(ui));
                            ui.add_space(16.0);
                            match self.page {
                                Page::Providers => self.providers(ui),
                                Page::Settings => self.settings_page(ui),
                                Page::Shortcuts => {
                                    Self::title(ui, Art::Keyboard, tr("快捷键", "Shortcuts"));
                                    settings_card(ui, shortcuts);
                                }
                                Page::Account => self.account_page(ui),
                                Page::Projects => self.projects_page(ui),
                                Page::Updates => self.update_settings(ui),
                                Page::Log => self.log_page(ui),
                                _ => {}
                            }
                            ui.add_space(24.0);
                        });
                    });
                });
        });
    }

    pub(super) fn title(ui: &mut Ui, art: Art, title: &str) {
        ui.horizontal(|ui| {
            let (slot, _) = ui.allocate_exact_size(Vec2::splat(30.), Sense::hover());
            pixel::paint(ui, art, slot.center(), 28., 0.);
            ui.heading(title);
        });
        ui.add_space(14.0);
    }

    fn settings_footer(&mut self, ctx: &Context) {
        if !matches!(self.page, Page::Settings | Page::Projects | Page::Providers) {
            return;
        }
        TopBottomPanel::bottom(Id::new(("settings-actions", self.page as u8)))
            .frame(Frame::NONE.inner_margin(Margin::symmetric(18, 12)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if self.page == Page::Providers {
                        self.provider_actions(ui);
                        return;
                    }
                    let changed = match self.page {
                        Page::Projects => self.edit.projects != self.settings.projects,
                        Page::Settings => {
                            self.edit.language != self.settings.language
                                || self.edit.dark != self.settings.dark
                                || self.edit.custom_theme != self.settings.custom_theme
                                || self.edit.theme != self.settings.theme
                                || self.edit.reduced_motion != self.settings.reduced_motion
                                || self.edit.typography != self.settings.typography
                        }
                        _ => false,
                    };
                    if changed {
                        ui.colored_label(accent(ui), tr("未保存", "Unsaved"));
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if primary(ui, crate::i18n::text("保存设置")).clicked() {
                            let mut next = self.settings.clone();
                            self.copy_category(&self.edit, &mut next);
                            match next.save() {
                                Ok(()) => {
                                    if next.typography != self.settings.typography {
                                        for entry in &mut self.chat.entries {
                                            entry.size = None;
                                        }
                                        self.cache = CommonMarkCache::default();
                                    }
                                    self.settings = next;
                                    self.notice = crate::i18n::text("设置已保存").into();
                                }
                                Err(error) => self.notice = error.to_string(),
                            }
                        }
                        if tool(ui, Icon::Undo2, crate::i18n::text("撤销未保存修改")).clicked()
                        {
                            let mut draft = self.edit.clone();
                            self.copy_category(&self.settings, &mut draft);
                            self.edit = draft;
                            self.notice.clear();
                        }
                    });
                });
            });
    }

    fn copy_category(&self, source: &Settings, target: &mut Settings) {
        match self.page {
            Page::Projects => target.projects.clone_from(&source.projects),
            Page::Settings => {
                target.language = source.language;
                target.dark = source.dark;
                target.theme.clone_from(&source.theme);
                target.custom_theme = source.custom_theme;
                target.reduced_motion = source.reduced_motion;
                target.typography = source.typography;
            }
            _ => {}
        }
    }

    fn engine_settings(&mut self, ui: &mut Ui) {
        let pending = self.chat.waiting("initialize")
            || self.chat.waiting("account/login/start")
            || self.chat.waiting("account/login/cancel")
            || self.chat.waiting("account/logout")
            || self.chat.external_auth.refreshing()
            || self.chat.waiting("account/read");
        let signed = !self.chat.account.is_empty() || self.chat.external_auth.active().is_some();
        let can_change = !pending && !self.chat.any_busy() && self.chat.login.is_none();
        let mut reconnect = false;
        let mut logout = false;
        settings_card(ui, |ui| {
            let wide = ui.available_width() >= 505.;
            let mut actions = |ui: &mut Ui| {
                ui.add_enabled_ui(!pending && self.chat.login.is_none(), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        reconnect = ui
                            .add_enabled_ui(can_change, |ui| {
                                ui.pixel_button(tr("重连引擎", "Reconnect"))
                                    .on_hover_text(crate::i18n::text("重新连接引擎"))
                                    .clicked()
                            })
                            .inner;
                        if signed && self.chat.ready {
                            logout = ui.pixel_small_button(tr("退出登录", "Sign out")).clicked();
                        }
                    });
                });
            };
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::splat(40.), Sense::hover());
                pixel::paint(ui, Art::Avatar, r.center(), 39., 0.);
                let width = (ui.available_width() - if wide { 212. } else { 0. }).max(36.);
                ui.vertical(|ui| {
                    ui.set_width(width);
                    let account = if !self.chat.account.is_empty() {
                        self.chat.account.as_str()
                    } else if signed {
                        tr("已登录 ChatGPT", "Signed in to ChatGPT")
                    } else {
                        tr("未登录", "Signed out")
                    };
                    ui.add(Label::new(RichText::new(account).strong().size(16.)).truncate())
                        .on_hover_text(account);
                    ui.horizontal_wrapped(|ui| {
                        let color = if self.chat.ready {
                            accent(ui)
                        } else if pending {
                            muted(ui)
                        } else {
                            ui.visuals().error_fg_color
                        };
                        let (dot, _) = ui.allocate_exact_size(Vec2::splat(7.), Sense::hover());
                        ui.painter().rect_filled(dot, 0, color);
                        ui.label(RichText::new(self.engine_status()).size(13.).color(color));
                        ui.label(
                            RichText::new("Codex 0.177.4")
                                .monospace()
                                .size(12.)
                                .color(muted(ui)),
                        )
                        .on_hover_text(r"%LOCALAPPDATA%\codex.rs\home");
                    });
                });
                if wide {
                    actions(ui);
                }
            });
            if !wide {
                actions(ui);
            }
            if !self.chat.error.is_empty() {
                ui.colored_label(ui.visuals().error_fg_color, &self.chat.error);
            }
            if pending {
                ui.spinner();
                if self.chat.requesting_fallback() {
                    ui.small(tr(
                        "无法启动本地回调，正在获取设备码…",
                        "Local callback unavailable. Requesting a device code…",
                    ));
                }
            } else if let Some(login) = &self.chat.login {
                if let Some(code) = &login.code {
                    if login.fallback {
                        ui.small(tr(
                            "本地回调端口不可用，已切换到设备码登录。",
                            "The local callback port is unavailable. Continue with a device code.",
                        ));
                    }
                    ui.label(RichText::new(code).monospace().strong().size(20.));
                    ui.small(tr("仅在自己打开的 OpenAI 登录页输入此码，请勿分享。", "Enter this code only on the OpenAI sign-in page you opened. Do not share it."));
                }
                let cancel = ui
                    .horizontal_wrapped(|ui| {
                        if ui
                            .pixel_button(tr("打开浏览器登录", "Continue in browser"))
                            .clicked()
                        {
                            ui.ctx().open_url(OpenUrl::new_tab(login.url.clone()));
                        }
                        ui.pixel_button(tr("取消登录", "Cancel sign-in")).clicked()
                    })
                    .inner;
                if cancel {
                    self.chat.rpc(
                        "account/login/cancel",
                        serde_json::json!({"loginId":login.id}),
                    );
                }
            } else if self.chat.ready && !signed {
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(
                            !self.chat.any_busy(),
                            crate::widgets::Button::new(tr("登录 ChatGPT", "Sign in with ChatGPT")),
                        )
                        .clicked()
                    {
                        self.chat.start_login(crate::chat::SignIn::Browser);
                    }
                    if ui
                        .add_enabled(
                            !self.chat.any_busy(),
                            crate::widgets::Button::new(tr("设备码登录", "Use device code")),
                        )
                        .clicked()
                    {
                        self.chat.start_login(crate::chat::SignIn::DeviceCode);
                    }
                });
                ui.small(tr(
                    "使用聚合供应商无需登录。",
                    "No sign-in required for pooled providers.",
                ));
            }
        });
        if reconnect {
            self.reconnect(ui.ctx());
        } else if logout {
            self.show_command("logout");
        }
    }

    fn idle_for_network_restart(&self) -> bool {
        self.chat.can_restart_network()
            && self.side.is_none()
            && self.tools.running.is_none()
            && self.tools.job.is_none()
    }

    pub(super) fn apply_pending_proxy(&mut self) {
        if !self.chat.ready {
            return;
        }
        // A worker can span several desktop upgrades, holding the previous
        // binary and its MCP children open. Release it only after all work.
        if self.chat.needs_worker_update() {
            if (self.chat.worker_update == crate::chat::WorkerUpdate::Pending
                || self.chat.proxy_restart_pending)
                && self.idle_for_network_restart()
            {
                self.chat.proxy_restart_pending = false;
                self.chat.restart_network();
            }
            return;
        }
        if !self.chat.proxy_restart_pending {
            return;
        }
        let route = self.settings.network_route();
        if self.chat.core_route.as_ref() == Some(&route) {
            self.chat.proxy_restart_pending = false;
        } else if self.idle_for_network_restart() {
            // Request it once. If the worker sees a newer turn or an approval,
            // it can decline and the user can retry from General.
            self.chat.proxy_restart_pending = false;
            self.chat.restart_network();
        }
    }

    fn set_proxy(&mut self, route: Route) -> bool {
        let mut next = self.settings.clone();
        next.set_network_route(&route);
        if let Err(error) = next.save() {
            self.notice = error.to_string();
            return false;
        }
        self.settings = next;
        self.edit.set_network_route(&route);
        network::set_route(route.clone());
        self.chat.worker_request("network");
        self.chat.proxy_restart_pending = true;
        self.apply_pending_proxy();
        self.devices.refresh(&self.ctx);
        self.notice = if self.chat.core_route.as_ref() != Some(&route) {
            tr(
                "网络设置已保存，等待 Core 切换",
                "Network saved. Waiting for Core.",
            )
        } else {
            match route {
                Route::System => tr("已跟随系统网络设置", "Using system settings"),
                Route::Direct => tr("已关闭代理，直接连接", "Proxy off · Direct connection"),
                Route::Custom(_) => tr("已使用自定义代理", "Using custom proxy"),
            }
        }
        .into();
        true
    }

    fn proxy_controls(&mut self, ui: &mut Ui) {
        let current = self.settings.network_route();
        let id = ui.make_persistent_id("custom-proxy-editor");
        // The draft is deliberately separate from the active settings. A
        // global Save or unrelated preference must not commit a half URL.
        let mut editing = ui.data(|d| d.get_temp::<String>(id));
        let mut mode = match current {
            Route::System => 0,
            Route::Direct => 1,
            Route::Custom(_) => 2,
        };
        if editing.is_some() {
            mode = 2;
        }
        ui.horizontal_wrapped(|ui| {
            for (i, label) in [
                (0, tr("跟随系统", "System")),
                (1, tr("直连", "Direct")),
                (2, tr("自定义代理", "Custom proxy")),
            ] {
                if ui.pixel_selectable_value(&mut mode, i, label).changed() {
                    if i == 2 {
                        editing = Some(self.settings.proxy_address.clone());
                    } else {
                        let route = Route::system(i == 0);
                        if route == current || self.set_proxy(route) {
                            editing = None;
                        }
                    }
                }
            }
        });
        let applied = self.settings.network_route();
        if editing.is_some() || matches!(applied, Route::Custom(_)) {
            let value = editing.get_or_insert_with(|| self.settings.proxy_address.clone());
            let mut submit = false;
            ui.horizontal_wrapped(|ui| {
                let response = ui.add(
                    crate::widgets::TextEdit::singleline(value)
                        .hint_text("127.0.0.1:7890")
                        .desired_width((ui.available_width() - 90.).clamp(110., 350.)),
                );
                let enter = response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                let valid = Route::custom(value).is_some_and(|r| r != applied);
                submit = valid && enter
                    || ui
                        .add_enabled_ui(valid, |ui| ui.pixel_small_button(tr("应用", "Apply")))
                        .inner
                        .clicked();
            });
            let route = Route::custom(value);
            if route.is_none() && !value.trim().is_empty() {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    tr(
                        "请填写 HTTP 代理的主机和端口，不含账号或路径",
                        "Enter an HTTP host and port without credentials or paths",
                    ),
                );
            } else if route.as_ref() == Some(&applied) {
                ui.weak(tr(
                    "已启用 · 代理 HTTP 和 HTTPS 请求",
                    "Active · HTTP and HTTPS traffic",
                ));
            } else {
                ui.weak(tr(
                    "HTTP 代理 · 填入地址和端口后点「应用」",
                    "HTTP proxy · Enter host and port, then Apply",
                ));
            }
            if submit
                && let Some(r) = route
                && self.set_proxy(r)
            {
                editing = None;
            }
        }
        ui.data_mut(|d| {
            if let Some(value) = editing {
                d.insert_temp(id, value)
            } else {
                d.remove::<String>(id)
            }
        });
    }

    fn settings_page(&mut self, ui: &mut Ui) {
        Self::title(ui, Art::Monitor, tr("通用", "General"));
        section(ui, crate::i18n::text("界面语言"), |ui| {
            ui.horizontal_wrapped(|ui| {
                for (language, name) in [
                    (crate::i18n::Language::System, crate::i18n::text("跟随系统")),
                    (
                        crate::i18n::Language::Chinese,
                        crate::i18n::text("简体中文"),
                    ),
                    (crate::i18n::Language::English, "English"),
                ] {
                    if ui
                        .pixel_selectable_value(&mut self.edit.language, language, name)
                        .changed()
                    {
                        crate::i18n::activate(language);
                        ui.ctx().request_repaint();
                    }
                }
            });
        });
        section(ui, tr("网络", "Network"), |ui| {
            self.proxy_controls(ui);
            if self.chat.worker_update != crate::chat::WorkerUpdate::Current
                || self
                    .chat
                    .core_route
                    .as_ref()
                    .is_some_and(|r| *r != self.settings.network_route())
            {
                ui.horizontal_wrapped(|ui| {
                    let idle = self.idle_for_network_restart();
                    if ui
                        .add_enabled_ui(idle, |ui| {
                            ui.pixel_small_button(tr("重启 Core", "Restart Core"))
                        })
                        .inner
                        .clicked()
                    {
                        self.chat.restart_network();
                    }
                    ui.weak(if !self.chat.ready {
                        tr("正在启动…", "Starting…")
                    } else if self.chat.check_terminals {
                        tr(
                            "尚未确认后台终端已结束。可用 /ps 查看，结束后再试。",
                            "Core may still have a background process. Check /ps and retry when idle.",
                        )
                    } else if self.chat.worker_update == crate::chat::WorkerUpdate::Deferred
                        && !self.chat.proxy_restart_pending {
                        tr(
                            "旧版后台仍有任务。空闲后请点「重启 Core」。",
                            "The older worker is still in use. Retry Restart Core when idle.",
                        )
                    } else if self.chat.needs_worker_update() {
                        tr(
                            "后台仍在使用旧版，将在空闲时切换。",
                            "An older worker is still running. Switch when idle.",
                        )
                    } else if self.chat.proxy_restart_pending {
                        tr(
                            "Core 会在任务、排队消息和临时对话结束后切换。",
                            "Core switches after tasks, queued messages and temporary chats finish.",
                        )
                    } else if idle {
                        tr(
                            "重启以切换 Core 和工具的代理。草稿会保留。",
                            "Apply to Core and its tools. Drafts are kept.",
                        )
                    } else {
                        tr(
                            "请先完成任务、处理队列并关闭临时对话。",
                            "Finish jobs, resolve the queue and close temporary chats first.",
                        )
                    });
                });
            } else if self.chat.core_route.is_none() {
                ui.weak(tr(
                    "已运行的 Core 和工具重启后生效。",
                    "Restart active Core and tools to apply.",
                ));
            }
        });
        settings_card(ui, |ui| {
            self.control.show(ui, &mut self.chat, &mut self.settings);
            self.edit.computer_use = self.settings.computer_use;
        });
        ui.add_space(8.);
        settings_card(ui, |ui| self.appearance(ui));
        ui.add_space(8.);
        typography::show(ui, &mut self.edit.typography);
        ui.add_space(8.);
        section(
            ui,
            tr(
                "窗口与状态栏 · 即时生效",
                "Window & status bar · Applied immediately",
            ),
            |ui| {
                let mut branch = !self.settings.hide_branch;
                let mut usage = !self.settings.hide_usage;
                let title = ui
                    .pixel_switch(
                        &mut self.settings.show_chat_title,
                        tr("在窗口标题显示对话名称", "Show chat name in window title"),
                    )
                    .changed();
                let git = ui
                    .pixel_switch(&mut branch, tr("显示 Git 分支", "Show Git branch"))
                    .changed();
                let context = ui
                    .pixel_switch(&mut usage, tr("显示上下文用量", "Show context usage"))
                    .changed();
                if title || git || context {
                    self.settings.hide_branch = !branch;
                    self.settings.hide_usage = !usage;
                    self.persist();
                }
            },
        );
    }

    fn projects_page(&mut self, ui: &mut Ui) {
        Self::title(ui, Art::Folder, tr("项目", "Projects"));
        if !self.settings.workspace_access.is_empty() {
            section(
                ui,
                tr("已记住的工作区权限", "Remembered workspace permissions"),
                |ui| {
                    ui.weak(tr(
                        "撤销后，该目录的新对话将以只读权限启动。",
                        "Revoking a grant returns new chats in that directory to read-only.",
                    ));
                    let mut revoke = None;
                    let can_revoke = !self.chat.any_busy();
                    let height = (ui.text_style_height(&TextStyle::Button) + 13.)
                        .ceil()
                        .max(30.);
                    visible_rows(
                        ui,
                        height,
                        self.settings.workspace_access.iter(),
                        |ui, (path, mode)| {
                            if ui
                                .add_enabled(
                                    can_revoke,
                                    crate::widgets::Button::new(tr("撤销", "Revoke")),
                                )
                                .clicked()
                            {
                                revoke = Some(path.clone());
                            }
                            ui.strong(match mode.as_str() {
                                "danger-full-access" => crate::i18n::text("完全访问"),
                                "workspace-write" => crate::i18n::text("工作区写入"),
                                _ => crate::i18n::text("只读"),
                            });
                            let path = path.strip_prefix(r"\\?\").unwrap_or(path);
                            ui.add(Label::new(path).truncate()).on_hover_text(path);
                        },
                    );
                    if let Some(key) = revoke {
                        let mut next = self.settings.clone();
                        next.workspace_access.remove(&key);
                        match next.save() {
                            Ok(()) => {
                                self.chat.forget_permission(&key);
                                self.edit
                                    .workspace_access
                                    .clone_from(&next.workspace_access);
                                self.settings = next;
                                self.notice =
                                    tr("已撤销工作区权限。", "Workspace permission revoked.")
                                        .into();
                            }
                            Err(error) => self.notice = error.to_string(),
                        }
                    }
                },
            );
        }
        section(ui, tr("侧边栏项目", "Sidebar projects"), |ui| {
            if self.edit.projects.is_empty() {
                ui.weak(tr(
                    "添加文件夹并保存后，就能从侧边栏直接发起对话。",
                    "Add a folder and save to start chats from the sidebar.",
                ));
            }
            let height = (ui.text_style_height(&TextStyle::Body)
                + ui.text_style_height(&TextStyle::Small)
                + ui.spacing().item_spacing.y)
                .ceil()
                .max(30.);
            let mut remove = None;
            visible_rows(
                ui,
                height,
                self.edit.projects.iter().enumerate(),
                |ui, (i, cwd)| {
                    let (slot, _) = ui.allocate_exact_size(Vec2::splat(24.), Sense::hover());
                    pixel::paint(ui, Art::Folder, slot.center(), 22., 0.);
                    let width = (ui.available_width() - 36.).max(40.);
                    ui.allocate_ui_with_layout(
                        vec2(width, height),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_width(width);
                            ui.add(Label::new(RichText::new(file_name(cwd)).strong()).truncate())
                                .on_hover_text(cwd);
                            ui.add(
                                Label::new(RichText::new(cwd).small().color(muted(ui))).truncate(),
                            )
                            .on_hover_text(cwd);
                        },
                    );
                    if tool(ui, Icon::X, crate::i18n::text("移除项目")).clicked() {
                        remove = Some(i);
                    }
                },
            );
            if let Some(i) = remove {
                self.edit.projects.remove(i);
            }
            if primary(ui, tr("+ 添加项目", "+ Add project")).clicked() {
                self.file_dialog(
                    FileAction::Folder,
                    |d| d,
                    |app, folder| {
                        let cwd = folder.display().to_string();
                        if !app.edit.projects.contains(&cwd) {
                            app.edit.projects.push(cwd);
                        }
                    },
                );
            }
        });
    }

    fn account_page(&mut self, ui: &mut Ui) {
        Self::title(ui, Art::Chip, tr("账号与引擎", "Account & engine"));
        self.engine_settings(ui);
        ui.add_space(6.);
        if self.chat.quota.active {
            self.quota_panel(ui);
            ui.add_space(6.);
        }
        self.imported_accounts(ui);
    }

    fn log_page(&mut self, ui: &mut Ui) {
        Self::title(ui, Art::Files, crate::i18n::text("路由日志"));
        ui.horizontal(|ui| {
            if ui.pixel_button(crate::i18n::text("返回供应商")).clicked() {
                self.page = Page::Providers;
            }
            if tool(ui, Icon::Trash2, crate::i18n::text("清空日志")).clicked() {
                self.gateway.clear_events();
                self.chat.worker_request("clearEvents");
                route_stats::invalidate(ui.ctx());
            }
        });
        ui.add_space(10.0);
        let tick = Id::new("worker-telemetry");
        if ui
            .ctx()
            .data(|d| d.get_temp::<Instant>(tick))
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(1))
        {
            self.chat.worker_request("stats");
            ui.ctx().data_mut(|d| d.insert_temp(tick, Instant::now()));
        }
        route_stats::show(ui, &self.gateway, &self.chat);
    }
}

pub(super) fn section(ui: &mut Ui, title: &str, content: impl FnOnce(&mut Ui)) {
    settings_card(ui, |ui| {
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(3., 15.), Sense::hover());
            ui.painter().rect_filled(r, 1, accent(ui));
            ui.label(RichText::new(title).strong().size(16.));
        });
        ui.add_space(5.);
        content(ui);
    });
    ui.add_space(7.0);
}
pub(super) fn settings_card<R>(ui: &mut Ui, content: impl FnOnce(&mut Ui) -> R) -> R {
    crate::widgets::card(ui, content)
}

#[test]
fn settings_rows_keep_offsets_and_ids_when_scrolled() {
    let ctx = Context::default();
    let frame = |offset: f32| {
        let mut rendered = Vec::new();
        let _ = ctx.run(RawInput::default(), |ctx| {
            CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                let mut list = ui.new_child(
                    UiBuilder::new()
                        .max_rect(Rect::from_min_size(pos2(0., -offset), vec2(470., 400_000.))),
                );
                list.set_clip_rect(Rect::from_min_size(Pos2::ZERO, vec2(470., 135.)));
                list.spacing_mut().item_spacing.y = 5.;
                visible_rows(&mut list, 31., 0..10_000usize, |ui, row| {
                    rendered.push((row, ui.next_auto_id()));
                    assert_eq!(ui.max_rect().top(), 36. * row as f32 - offset);
                });
                assert_eq!(list.next_widget_position().y, 360_000. - offset);
            });
        });
        rendered
    };
    let first = frame(0.);
    let next = frame(36.);
    assert_eq!(first.len(), 4);
    assert_eq!(first[1..], next[..3]);
    let last = frame(360_000. - 135.);
    assert_eq!(last.last().unwrap().0, 9_999);
    assert_eq!(last.len(), 4);
}

// CPU + tessellation only. No display or live chat required. Keep timing out
// of correctness tests because host load and graphics drivers differ.
#[cfg(test)]
#[tokio::test]
#[ignore = "manual timing of fast tab switches at 200% DPI"]
async fn settings_switch_perf() {
    use crate::config::{Mapping, Provider};
    let pages = [
        ("General", Page::Settings),
        ("Shortcuts", Page::Shortcuts),
        ("Account", Page::Account),
        ("Providers", Page::Providers),
        ("Log", Page::Log),
        ("Projects", Page::Projects),
        ("Updates", Page::Updates),
    ];
    for count in [6, 300] {
        let ctx = Context::default();
        let settings = Settings {
            projects: (0..count)
                .map(|i| format!(r"C:\work\示例项目-{i:03}"))
                .collect(),
            providers: (0..4)
                .map(|i| Provider {
                    name: format!("Provider {i}"),
                    models: (0..60)
                        .map(|j| Mapping::parse(&format!("model-{j}")))
                        .collect(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        let gateway = Gateway::new(settings.clone()).unwrap();
        let mut app = App::new(&ctx, settings, gateway);
        app.provider_ui.mappings = true;
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1190., 780.))),
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(2.);
        let mut times = vec![Vec::new(); pages.len()];
        let mut uploads = vec![0; pages.len()];
        for round in 0..45 {
            for (index, (name, page)) in pages.iter().enumerate() {
                app.page = *page;
                let start = Instant::now();
                let output = ctx.run(input.clone(), |ctx| {
                    app.sidebar(ctx);
                    app.header(ctx);
                    app.preferences(ctx);
                });
                let layout = start.elapsed().as_micros();
                let size: usize = output
                    .textures_delta
                    .set
                    .iter()
                    .map(|(_, delta)| delta.image.width() * delta.image.height() * 4)
                    .sum();
                let shapes = output.shapes.len();
                let meshes = ctx.tessellate(output.shapes, output.pixels_per_point);
                let frame = start.elapsed().as_micros();
                if round == 0 {
                    eprintln!(
                        "{count} {name}: cold {layout}/{frame} us, {shapes} shapes, {} meshes, {} KB upload",
                        meshes.len(),
                        size / 1024
                    );
                } else if round > 4 {
                    times[index].push((frame, layout));
                    uploads[index] += size;
                }
            }
        }
        for (i, (name, _)) in pages.iter().enumerate() {
            times[i].sort_unstable();
            let (frame, layout) = times[i][20];
            eprintln!(
                "{count} {name}: p50 {layout}/{frame} us, p95 {} us, {} KB upload",
                times[i][38].0,
                uploads[i] / 1024
            );
        }
    }
}

#[cfg(test)]
#[tokio::test]
#[ignore = "requires a freshly built worker executable and an isolated LOCALAPPDATA directory"]
async fn general_proxy_applies_once_and_a_failed_save_keeps_the_previous_route() {
    let local = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap());
    assert!(
        local
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("isolated-worker")
    );
    let mut settings = Settings::default();
    settings.save().unwrap();
    let gateway = Gateway::new(settings.clone()).unwrap();
    let ctx = Context::default();
    let mut app = App::new(&ctx, settings.clone(), gateway.clone());
    app.chat = Chat::with_engine(
        crate::engine::Engine::transport(ctx.clone(), gateway, None, true),
        &settings,
    );
    async fn settled(app: &mut App, expecting: Route) {
        tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                app.chat.poll(&app.ctx);
                app.apply_pending_proxy();
                assert!(app.chat.error.is_empty(), "{}", app.chat.error);
                if app.chat.core_route.as_ref() == Some(&expecting)
                    && app.idle_for_network_restart()
                {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(12)).await;
            }
        })
        .await
        .unwrap();
    }
    settled(&mut app, Route::System).await;
    app.edit.dark = !settings.dark;
    app.chat.draft = "private unsent draft".into();
    app.chat.temporary = true;
    app.set_proxy(Route::Direct);
    assert!(app.chat.proxy_restart_pending && app.chat.ready);
    app.chat.send();
    assert!(!app.chat.error.is_empty());
    assert!(!app.chat.busy && app.chat.entries.is_empty());
    assert_eq!(app.chat.draft, "private unsent draft");
    app.chat.error.clear();
    assert!(!network::route().is_system());
    assert!(Settings::load().unwrap().disable_proxy);
    assert_eq!(Settings::load().unwrap().dark, settings.dark);
    assert_ne!(app.edit.dark, settings.dark);
    app.chat.temporary = false;
    settled(&mut app, Route::Direct).await;
    assert!(!app.chat.proxy_restart_pending);
    assert_eq!(app.chat.draft, "private unsent draft");
    for address in ["127.0.0.1:17234", "127.0.0.1:18346"] {
        let route = Route::custom(address).unwrap();
        assert!(app.set_proxy(route.clone()));
        settled(&mut app, route.clone()).await;
        assert_eq!(Settings::load().unwrap().network_route(), route);
        assert_eq!(app.chat.draft, "private unsent draft");
    }
    app.set_proxy(Route::System);
    settled(&mut app, Route::System).await;
    assert!(network::route().is_system());
    assert!(!Settings::load().unwrap().disable_proxy);
    let mut other = Settings::load().unwrap();
    other.reduced_motion = !settings.reduced_motion;
    other.save().unwrap();
    app.set_proxy(Route::Direct);
    assert!(!app.notice.is_empty());
    assert!(
        !app.settings.disable_proxy && !app.edit.disable_proxy && !app.chat.proxy_restart_pending
    );
    assert!(network::route().is_system());
    assert_eq!(
        Settings::load().unwrap().reduced_motion,
        other.reduced_motion
    );
}
