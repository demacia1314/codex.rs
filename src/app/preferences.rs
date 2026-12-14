use super::*;

pub(super) fn shortcuts(ui: &mut Ui) {
    for (name, key) in [
        (tr("新建对话", "New chat"), "Ctrl + N"),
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
        ui.horizontal(|ui| {
            ui.label(name);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.monospace(key));
        });
    }
}

impl App {
    pub fn preferences(&mut self, ctx: &Context) {
        self.settings_footer(ctx);
        CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
            let progress = reveal(ctx, self.entered);
            ui.multiply_opacity(0.92 + progress * 0.08);
            ui.add_space((1.0 - progress) * 3.0);
            ScrollArea::vertical()
                .id_salt(self.page as u8)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let max = (ui.available_width() - 56.0).min(820.0);
                    ui.horizontal_top(|ui| {
                        ui.add_space((ui.available_width() - max) / 2.0 - 6.0);
                        ui.vertical(|ui| {
                            ui.set_width(max);
                            ui.visuals_mut().extreme_bg_color = ui.visuals().faint_bg_color;
                            ui.visuals_mut().widgets.inactive.bg_stroke = line(ui);
                            ui.visuals_mut().widgets.hovered.bg_stroke =
                                Stroke::new(1.0_f32, muted(ui));
                            ui.add_space(16.0);
                            match self.page {
                                Page::Providers => self.providers(ui),
                                Page::Settings => self.settings_page(ui),
                                Page::Appearance => {
                                    Self::title(ui, Icon::Palette, crate::i18n::text("外观"));
                                    self.typography(ui);
                                    self.appearance(ui);
                                }
                                Page::Account => self.account_page(ui),
                                Page::Control => self.control.show(ui, &mut self.chat),
                                Page::Devices => self.devices.show(ui, crate::i18n::english()),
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

    pub(super) fn title(ui: &mut Ui, icon_name: Icon, title: &str) {
        ui.horizontal(|ui| {
            ui.label(icon(icon_name, 21.0).color(accent(ui)));
            ui.heading(title);
        });
        ui.add_space(14.0);
    }

    fn settings_footer(&mut self, ctx: &Context) {
        if !matches!(
            self.page,
            Page::Settings | Page::Projects | Page::Appearance | Page::Providers
        ) {
            return;
        }
        TopBottomPanel::bottom("settings-actions")
            .frame(Frame::NONE.inner_margin(Margin::symmetric(18, 12)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if self.page == Page::Providers {
                        self.provider_actions(ui);
                        return;
                    }
                    let changed = match self.page {
                        Page::Projects => self.edit.projects != self.settings.projects,
                        Page::Appearance => {
                            self.edit.dark != self.settings.dark
                                || self.edit.custom_theme != self.settings.custom_theme
                                || self.edit.theme != self.settings.theme
                                || self.edit.reduced_motion != self.settings.reduced_motion
                                || self.edit.typography != self.settings.typography
                        }
                        _ => self.edit.language != self.settings.language,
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
            Page::Appearance => {
                target.dark = source.dark;
                target.theme.clone_from(&source.theme);
                target.custom_theme = source.custom_theme;
                target.reduced_motion = source.reduced_motion;
                target.typography = source.typography;
            }
            _ => target.language = source.language,
        }
    }

    fn typography(&mut self, ui: &mut Ui) {
        section(ui, tr("字体与输入框", "Fonts & composer"), |ui| {
            let fonts = &mut self.edit.typography;
            ui.horizontal_wrapped(|ui| {
                ui.weak(tr("微软雅黑 · 实时预览", "Microsoft YaHei · Live preview"));
                if ui
                    .pixel_small_button(tr("恢复默认", "Restore defaults"))
                    .clicked()
                {
                    *fonts = Default::default();
                }
            });
            for (label, value, low, high) in [
                (
                    tr("界面字号", "Interface size"),
                    &mut fonts.interface,
                    12,
                    19,
                ),
                (
                    tr("聊天和输入字号", "Chat & input size"),
                    &mut fonts.chat,
                    12,
                    24,
                ),
                (tr("代码字号", "Code size"), &mut fonts.code, 11, 22),
                (tr("终端字号", "Terminal size"), &mut fonts.terminal, 11, 22),
                (
                    tr("输入框起始行数", "Initial input rows"),
                    &mut fonts.draft_rows,
                    1,
                    10,
                ),
            ] {
                ui.horizontal(|ui| {
                    ui.label(label);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if tool(ui, Icon::Plus, tr("增大", "Increase")).clicked() {
                            *value = (*value + 1).min(high);
                        }
                        ui.add_sized([40.0, 26.0], Label::new(value.to_string()));
                        if tool(ui, Icon::Minus, tr("减小", "Decrease")).clicked() {
                            *value = (*value - 1).max(low);
                        }
                    });
                });
            }
            ui.add_space(6.0);
            Frame::NONE
                .fill(ui.visuals().faint_bg_color)
                .inner_margin(12)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new(tr(
                            "检查输入框的最后一行。",
                            "Check the last line of the composer.",
                        ))
                        .size(fonts.chat.into()),
                    );
                    ui.monospace("fn main() { println!(\"codex.rs\"); }");
                    ui.label(
                        RichText::new("PS > cargo run")
                            .font(FontId::monospace(fonts.terminal.into()))
                            .color(accent(ui)),
                    );
                });
        });
    }

    fn engine_settings(&mut self, ui: &mut Ui) {
        section(
            ui,
            tr("内置引擎与账号", "Built-in engine & account"),
            |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.strong(format!("Rust  0.177.4  ·  {}", self.engine_status()));
                    if !self.chat.account.is_empty() {
                        ui.label(&self.chat.account);
                    }
                });
                if !self.chat.error.is_empty() {
                    ui.colored_label(ui.visuals().error_fg_color, &self.chat.error);
                }
                if self.chat.waiting("initialize")
                    || self.chat.waiting("account/login/start")
                    || self.chat.waiting("account/login/cancel")
                    || self.chat.waiting("account/logout")
                    || self.chat.external_auth.refreshing()
                    || self.chat.waiting("account/read")
                {
                    ui.spinner();
                } else if let Some(login) = &self.chat.login {
                    if let Some(code) = &login.code {
                        ui.monospace(code);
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
                } else if self.chat.ready
                    && self.chat.account.is_empty()
                    && self.chat.external_auth.active().is_none()
                {
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add_enabled(
                                !self.chat.any_busy(),
                                crate::widgets::Button::new(tr(
                                    "登录 ChatGPT",
                                    "Sign in with ChatGPT",
                                )),
                            )
                            .clicked()
                        {
                            self.chat.error.clear();
                            self.chat
                                .rpc("account/login/start", serde_json::json!({"type":"chatgpt"}));
                        }
                        if ui
                            .add_enabled(
                                !self.chat.any_busy(),
                                crate::widgets::Button::new(tr("设备码登录", "Use device code")),
                            )
                            .clicked()
                        {
                            self.chat.error.clear();
                            self.chat.rpc(
                                "account/login/start",
                                serde_json::json!({"type":"chatgptDeviceCode"}),
                            );
                        }
                    });
                    ui.small(tr(
                        "使用聚合供应商无需登录。",
                        "No sign-in required for pooled providers.",
                    ));
                } else if self.chat.ready
                    && !self.chat.any_busy()
                    && ui.pixel_button(tr("退出登录", "Sign out")).clicked()
                {
                    self.show_command("logout");
                }
                ui.small(r"%LOCALAPPDATA%\codex.rs\home");
            },
        );
    }

    fn settings_page(&mut self, ui: &mut Ui) {
        Self::title(ui, Icon::Settings, tr("通用", "General"));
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
                    .pixel_checkbox(
                        &mut self.settings.show_chat_title,
                        tr("在窗口标题显示对话名称", "Show chat name in window title"),
                    )
                    .changed();
                let git = ui
                    .pixel_checkbox(&mut branch, tr("显示 Git 分支", "Show Git branch"))
                    .changed();
                let context = ui
                    .pixel_checkbox(&mut usage, tr("显示上下文用量", "Show context usage"))
                    .changed();
                if title || git || context {
                    self.settings.hide_branch = !branch;
                    self.settings.hide_usage = !usage;
                    self.persist();
                }
            },
        );
        section(ui, tr("快捷键", "Shortcuts"), |ui| {
            shortcuts(ui);
        });
    }

    fn projects_page(&mut self, ui: &mut Ui) {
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
                    for (path, mode) in &self.settings.workspace_access {
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .add_enabled(
                                    !self.chat.any_busy(),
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
                            ui.label(path.strip_prefix(r"\\?\").unwrap_or(path));
                        });
                    }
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
        section(ui, crate::i18n::text("项目列表"), |ui| {
            for cwd in self.edit.projects.clone() {
                ui.horizontal(|ui| {
                    ui.label(icon(Icon::Folder, 15.0));
                    ui.label(&cwd);
                    if tool(ui, Icon::X, crate::i18n::text("移除项目")).clicked() {
                        self.edit.projects.retain(|item| item != &cwd);
                    }
                });
            }
            if ui
                .pixel_button(if crate::i18n::english() {
                    format!("{} Add project", char::from(Icon::FolderPlus))
                } else {
                    format!("{} 添加项目", char::from(Icon::FolderPlus))
                })
                .clicked()
            {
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
        self.engine_settings(ui);
        if self.chat.quota.active {
            ui.add_space(9.);
            settings_card(ui, |ui| self.quota_panel(ui));
            ui.add_space(9.);
        }
        self.imported_accounts(ui);
        if ui
            .add_enabled(
                !self.chat.any_busy()
                    && !self.chat.waiting("initialize")
                    && !self.chat.waiting("account/login/start")
                    && !self.chat.waiting("account/logout")
                    && !self.chat.external_auth.refreshing(),
                crate::widgets::Button::new(crate::i18n::text("重新连接引擎")),
            )
            .clicked()
        {
            self.reconnect(ui.ctx());
        }
    }

    fn log_page(&mut self, ui: &mut Ui) {
        Self::title(ui, Icon::ScrollText, crate::i18n::text("路由日志"));
        ui.horizontal(|ui| {
            if ui.pixel_button(crate::i18n::text("返回供应商")).clicked() {
                self.page = Page::Providers;
            }
            if tool(ui, Icon::Trash2, crate::i18n::text("清空日志")).clicked() {
                self.gateway.clear_events();
                self.chat.worker_request("clearEvents");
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
        let events = self.gateway.events();
        if events.is_empty() {
            ui.centered_and_justified(|ui| {
                ui.label(RichText::new(crate::i18n::text("尚无请求记录")).color(muted(ui)))
            });
        } else {
            for event in events {
                ui.horizontal(|ui| {
                    ui.label(icon(Icon::CircleDot, 13.0).color(accent(ui)));
                    ui.label(RichText::new(event).font(FontId::monospace(12.5)));
                });
            }
        }
    }
}

pub(super) fn section(ui: &mut Ui, title: &str, content: impl FnOnce(&mut Ui)) {
    settings_card(ui, |ui| {
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(3., 15.), Sense::hover());
            ui.painter().rect_filled(r, 1, accent(ui));
            ui.label(RichText::new(title).strong().size(16.));
        });
        ui.add_space(8.);
        content(ui);
    });
    ui.add_space(10.0);
}
pub(super) fn settings_card<R>(ui: &mut Ui, content: impl FnOnce(&mut Ui) -> R) -> R {
    Frame::NONE
        .fill(ink(ui).gamma_multiply(if ui.visuals().dark_mode { 0.058 } else { 0.035 }))
        .corner_radius(2)
        .stroke(Stroke::new(1_f32, ink(ui).gamma_multiply(0.16)))
        .inner_margin(Margin::symmetric(16, 13))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            content(ui)
        })
        .inner
}
