use super::*;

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
        settings_card(ui, |ui| {
            self.control.show(ui, &mut self.chat, &mut self.settings);
            self.edit.computer_use = self.settings.computer_use;
        });
        ui.add_space(8.);
        settings_card(ui, |ui| self.appearance(ui));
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
        self.typography(ui);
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
        Self::title(ui, Art::Avatar, tr("账号与引擎", "Account & engine"));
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
        Self::title(ui, Art::Files, crate::i18n::text("路由日志"));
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
            settings_card(ui, |ui| {
                ui.horizontal(|ui| {
                    let (slot, _) = ui.allocate_exact_size(Vec2::splat(28.), Sense::hover());
                    pixel::paint(ui, Art::Files, slot.center(), 25., 0.);
                    ui.weak(tr("当前日志为空", "The request log is empty"));
                });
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
