use super::*;
use crate::config::{Provider, Strategy};

impl App {
    pub fn preferences(&mut self, ctx: &Context) {
        CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
            let progress = reveal(ctx, self.entered);
            ui.multiply_opacity(progress);
            ui.add_space((1.0 - progress) * 12.0);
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
                                Page::Log => self.log_page(ui),
                                _ => {}
                            }
                            ui.add_space(24.0);
                        });
                    });
                });
        });
    }

    fn title(ui: &mut Ui, icon_name: Icon, title: &str) {
        ui.horizontal(|ui| {
            ui.label(icon(icon_name, 21.0).color(accent(ui)));
            ui.heading(title);
        });
        ui.add_space(14.0);
    }

    fn providers(&mut self, ui: &mut Ui) {
        Self::title(ui, Icon::Waypoints, crate::i18n::text("供应商与路由"));
        ui.horizontal(|ui| {
            ui.pixel_selectable_value(
                &mut self.edit.pool,
                true,
                if crate::i18n::english() {
                    format!("{}  Aggregate", char::from(Icon::Layers))
                } else {
                    format!("{}  聚合", char::from(Icon::Layers))
                },
            );
            ui.pixel_selectable_value(
                &mut self.edit.pool,
                false,
                if crate::i18n::english() {
                    format!("{}  Codex direct", char::from(Icon::Cloud))
                } else {
                    format!("{}  Codex 直连", char::from(Icon::Cloud))
                },
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if primary(ui, crate::i18n::text("保存设置")).clicked() {
                    self.save_edit(ui.ctx());
                }
                if tool(ui, Icon::Undo2, crate::i18n::text("撤销未保存修改")).clicked() {
                    self.edit = self.settings.clone();
                }
                if tool(ui, Icon::ScrollText, crate::i18n::text("路由日志")).clicked() {
                    self.page = Page::Log;
                }
            });
        });
        ui.add_space(14.0);
        ui.separator();
        ui.horizontal_wrapped(|ui|{
            ui.label(icon(Icon::Route,16.0).color(accent(ui)));ui.label(RichText::new(crate::i18n::text("路由策略")).strong());
            ui.horizontal_wrapped(|ui|{
                for (strategy,label,desc) in [(Strategy::Priority,crate::i18n::text("优先级"),crate::i18n::text("按供应商顺序，失败时切换")),(Strategy::RoundRobin,crate::i18n::text("轮询"),crate::i18n::text("供应商与 Key 均匀分配"))]{
                    let selected=self.edit.strategy==strategy;
                    if ui.pixel_selectable_label(selected,label).on_hover_text(desc).clicked(){self.edit.strategy=strategy;}
                }
                let pinned=self.edit.providers.iter().find(|provider|matches!(&self.edit.strategy,Strategy::Pinned(id) if id==&provider.id)).map(|provider|if crate::i18n::english() { format!("Pinned · {}",short(&provider.name,12)) } else { format!("固定：{}",short(&provider.name,12)) }).unwrap_or_else(||crate::i18n::text("固定一家").into());
                ui.pixel_menu_button(pinned,|ui|{
                    let ids:Vec<_>=self.edit.providers.iter().map(|provider|(provider.id.clone(),provider.name.clone())).collect();
                    for (id,name) in ids {if ui.pixel_selectable_label(matches!(&self.edit.strategy,Strategy::Pinned(value) if value==&id),name).clicked(){self.edit.strategy=Strategy::Pinned(id);ui.close();}}
                });
            });
        });
        ui.separator();
        ui.add_space(14.0);
        let mut remove = None;
        let mut move_up = None;
        let mut move_down = None;
        let mut discover = None;
        for (index, provider) in self.edit.providers.iter_mut().enumerate() {
            let fill = if provider.enabled {
                ui.visuals().panel_fill
            } else {
                ui.visuals().faint_bg_color
            };
            ui.push_id(Id::new(&provider.id), |ui| {
                Frame::NONE
                    .fill(fill)
                    .stroke(line(ui))
                    .corner_radius(0)
                    .inner_margin(12)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.pixel_checkbox(&mut provider.enabled, "");
                            ui.label(icon(Icon::Server, 17.0).color(if provider.enabled {
                                accent(ui)
                            } else {
                                muted(ui)
                            }));
                            ui.add(
                                crate::widgets::TextEdit::singleline(&mut provider.name)
                                    .hint_text(crate::i18n::text("供应商名称"))
                                    .desired_width(
                                        (ui.available_width() - 225.0).clamp(66.0, 250.0),
                                    ),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if tool(ui, Icon::Trash2, crate::i18n::text("删除供应商")).clicked()
                                {
                                    remove = Some(index);
                                }
                                if tool(ui, Icon::ArrowDownToLine, crate::i18n::text("下移"))
                                    .clicked()
                                {
                                    move_down = Some(index);
                                }
                                if tool(ui, Icon::ArrowUp, crate::i18n::text("上移")).clicked() {
                                    move_up = Some(index);
                                }
                                if ui
                                    .add_enabled(
                                        self.discovery.is_none() && !provider.base.is_empty(),
                                        crate::widgets::Button::new({
                                            if crate::i18n::english() {
                                                format!(
                                                    "{}  Fetch models",
                                                    char::from(Icon::RefreshCw)
                                                )
                                            } else {
                                                format!("{}  拉取模型", char::from(Icon::RefreshCw))
                                            }
                                        }),
                                    )
                                    .clicked()
                                {
                                    discover = Some((index, provider.clone()));
                                }
                            });
                        });
                        ui.add_space(7.0);
                        ui.horizontal(|ui| {
                            ui.add_space(27.0);
                            ui.small(crate::i18n::text("协议   "));
                            ui.pixel_selectable_value(&mut provider.chat_api, false, "Responses");
                            ui.pixel_selectable_value(
                                &mut provider.chat_api,
                                true,
                                "Chat Completions",
                            );
                        });
                        if provider.chat_api {
                            ui.colored_label(ui.visuals().warn_fg_color,tr("兼容模式支持普通函数调用。自定义工具和内建工具可能不可用，完整工具链优先使用 Responses。","Compatibility mode supports function calls. Custom and built-in tools may be unavailable. Prefer Responses for full tool support."));
                        }
                        ui.horizontal(|ui| {
                            ui.add_space(27.0);
                            ui.small(crate::i18n::text("地址   "));
                            ui.add(
                                crate::widgets::TextEdit::singleline(&mut provider.base)
                                    .hint_text("https://api.example.com/v1")
                                    .desired_width(ui.available_width() - 39.0),
                            );
                        });
                        ui.add_space(7.0);
                        let mut remove_key = None;
                        let mut add = false;
                        for (slot, key) in provider.keys.iter_mut().enumerate() {
                            ui.horizontal(|ui| {
                                ui.add_space(27.0);
                                ui.label(
                                    RichText::new(format!("Key {}", slot + 1))
                                        .small()
                                        .color(muted(ui)),
                                );
                                ui.add(
                                    crate::widgets::TextEdit::singleline(key)
                                        .password(true)
                                        .hint_text("API Key")
                                        .desired_width(ui.available_width() - 39.0),
                                );
                                if slot > 0
                                    && tool(ui, Icon::Trash, crate::i18n::text("移除")).clicked()
                                {
                                    remove_key = Some(slot);
                                }
                            });
                        }
                        ui.horizontal(|ui| {
                            ui.add_space(27.0);
                            if ui
                                .pixel_small_button(if crate::i18n::english() {
                                    format!("{} Add key", char::from(Icon::Plus))
                                } else {
                                    format!("{} 添加 Key", char::from(Icon::Plus))
                                })
                                .clicked()
                            {
                                add = true;
                            }
                        });
                        if let Some(slot) = remove_key {
                            provider.keys.remove(slot);
                        }
                        if add {
                            provider.keys.push(String::new());
                        }
                        ui.horizontal(|ui| {
                            ui.add_space(27.0);
                            ui.label(
                                RichText::new(crate::i18n::text("模型映射"))
                                    .small()
                                    .color(muted(ui)),
                            );
                        });
                        ui.horizontal_top(|ui| {
                            ui.add_space(27.0);
                            ScrollArea::vertical()
                                .id_salt("ids")
                                .max_height(106.0)
                                .show(ui, |ui| {
                                    ui.add(
                                        crate::widgets::TextEdit::multiline(&mut provider.models)
                                            .hint_text(crate::i18n::text(
                                                "模型 ID 或 别名=上游模型，每行一个",
                                            ))
                                            .desired_rows(3)
                                            .desired_width(ui.available_width()),
                                    );
                                });
                        });
                        ui.horizontal(|ui| {
                            ui.add_space(27.0);
                            ui.small({
                                if crate::i18n::english() {
                                    format!(
                                        "{} model mappings · {} keys",
                                        provider.mappings().count(),
                                        provider.keys.len()
                                    )
                                } else {
                                    format!(
                                        "{} 个模型映射 · {} 个 Key",
                                        provider.mappings().count(),
                                        provider.keys.len()
                                    )
                                }
                            });
                        });
                    })
            });
            ui.add_space(8.0);
        }
        if let Some(index) = remove {
            let id = self.edit.providers[index].id.clone();
            self.edit.providers.remove(index);
            if matches!(&self.edit.strategy,Strategy::Pinned(value) if value==&id) {
                self.edit.strategy = Strategy::Priority;
            }
        }
        if let Some(index) = move_up
            && index > 0
        {
            self.edit.providers.swap(index, index - 1);
        }
        if let Some(index) = move_down
            && index + 1 < self.edit.providers.len()
        {
            self.edit.providers.swap(index, index + 1);
        }
        if let Some((_, provider)) = discover {
            self.discover(ui.ctx().clone(), provider);
        }
        if ui
            .add(
                crate::widgets::Button::new(if crate::i18n::english() {
                    format!("{}  Add provider", char::from(Icon::CirclePlus))
                } else {
                    format!("{}  添加供应商", char::from(Icon::CirclePlus))
                })
                .fill(ui.visuals().faint_bg_color)
                .min_size(vec2(ui.available_width(), 36.0)),
            )
            .clicked()
        {
            self.edit.providers.push(Provider::default());
        }
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            ui.label(icon(Icon::Shield, 14.0).color(accent(ui)));
            ui.small("Windows DPAPI  ·  127.0.0.1");
        });
    }

    fn settings_page(&mut self, ui: &mut Ui) {
        Self::title(ui, Icon::Settings, crate::i18n::text("应用设置"));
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
        self.appearance(ui);
        ui.separator();
        self.update_settings(ui);
        section(ui, crate::i18n::text("Codex 引擎"), |ui| {
            ui.horizontal(|ui| {
                ui.label(crate::i18n::text("可执行文件"));
                ui.add(
                    crate::widgets::TextEdit::singleline(&mut self.edit.engine)
                        .hint_text(crate::i18n::text("留空自动查找"))
                        .desired_width(ui.available_width() - 105.0),
                );
                if tool(ui, Icon::FolderOpen, crate::i18n::text("选择 codex.exe")).clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .add_filter("codex.exe", &["exe"])
                        .pick_file()
                {
                    self.edit.engine = path.display().to_string();
                }
            });
            ui.add_space(5.0);
            ui.small(if self.chat.ready {
                crate::i18n::text("app-server 已连接")
            } else {
                crate::i18n::text("app-server 未连接")
            });
        });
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
                && let Some(folder) = rfd::FileDialog::new().pick_folder()
            {
                let cwd = folder.display().to_string();
                if !self.edit.projects.contains(&cwd) {
                    self.edit.projects.push(cwd);
                }
            }
        });
        if primary(ui, crate::i18n::text("保存设置")).clicked() {
            self.save_edit(ui.ctx());
        }
        if ui
            .add_enabled(
                !self.chat.busy,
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
            }
        });
        ui.add_space(10.0);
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

    fn save_edit(&mut self, ctx: &Context) {
        let mut next = self.settings.clone();
        if self.page == Page::Providers {
            if self.chat.busy && self.chat.pool || self.tools.running.is_some() {
                self.notice = crate::i18n::text("请等聚合任务完成再保存").into();
                return;
            }
            next.providers = self.edit.providers.clone();
            next.strategy = self.edit.strategy.clone();
            next.pool = self.edit.pool;
            let models = next.models();
            if next.pool && models.is_empty() {
                self.notice = crate::i18n::text("聚合模式需要至少一个已启用的模型").into();
                return;
            }
            if next.pool && (!self.settings.pool || !models.contains(&next.model)) {
                next.model = models[0].clone();
            }
            if !next.pool && self.settings.pool {
                next.model.clear();
            }
        } else {
            next.language = self.edit.language;
            next.dark = self.edit.dark;
            if self.edit.custom_theme {
                next.theme = self.edit.theme.clone();
            }
            next.custom_theme = self.edit.custom_theme;
            next.reduced_motion = self.edit.reduced_motion;
            next.projects = self.edit.projects.clone();
            next.engine = self.edit.engine.trim().to_owned();
        }
        if let Err(error) = next.save() {
            self.notice = error.to_string();
            return;
        }
        if self.page == Page::Providers {
            self.cache_models = next.models();
            self.gateway.configure(next.clone());
            if self.chat.active.id.is_empty() && !self.chat.busy {
                self.chat.pool = next.pool;
                self.chat.model = next.model.clone();
            }
        }
        let reconnect = next.engine != self.settings.engine;
        self.settings = next;
        if reconnect && !self.chat.busy {
            self.reconnect(ctx);
        }
        self.notice = crate::i18n::text("设置已保存").into();
    }

    fn discover(&mut self, ctx: Context, provider: Provider) {
        let gateway = self.gateway.clone();
        let (send, receive) = mpsc::channel();
        self.discovery = Some(receive);
        self.notice = crate::i18n::text("正在拉取模型…").into();
        tokio::spawn(async move {
            let id = provider.id.clone();
            let result = gateway
                .discover(provider)
                .await
                .map_err(|error| error.to_string());
            let _ = send.send((id, result));
            ctx.request_repaint();
        });
    }

    pub(super) fn poll_discovery(&mut self) {
        if let Some(receive) = &self.discovery
            && let Ok((id, result)) = receive.try_recv()
        {
            self.discovery = None;
            match result {
                Ok(models) => {
                    if let Some(provider) =
                        self.edit.providers.iter_mut().find(|item| item.id == id)
                    {
                        let added: Vec<_> = models
                            .into_iter()
                            .filter(|model| !provider.mappings().any(|(alias, _)| alias == model))
                            .collect();
                        self.notice = if crate::i18n::english() {
                            format!("Added {} models. Save to apply", added.len())
                        } else {
                            format!("新增 {} 个模型，尚未保存", added.len())
                        };
                        provider.models = format!("{}\n{}", provider.models, added.join("\n"))
                            .trim()
                            .to_owned();
                    }
                }
                Err(error) => {
                    self.notice = if crate::i18n::english() {
                        format!("Failed to fetch models · {error}")
                    } else {
                        format!("拉取模型失败：{error}")
                    }
                }
            }
        }
    }
}

pub(super) fn section(ui: &mut Ui, title: &str, content: impl FnOnce(&mut Ui)) {
    ui.add_space(10.0);
    ui.label(RichText::new(title).strong());
    ui.add_space(6.0);
    content(ui);
    ui.add_space(10.0);
    ui.separator();
}
