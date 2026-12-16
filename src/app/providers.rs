use super::shell::Bar;
use super::*;
use crate::config::{Mapping, Provider, Strategy};
use crate::widgets::TextEdit;
use std::collections::{HashMap, HashSet};

mod accounts;
pub(super) mod controls;
mod peer;
mod transfer;

pub(super) type Discovery = mpsc::Receiver<(Provider, Result<Vec<String>, String>)>;

#[cfg(test)]
#[tokio::test]
async fn discovery_refreshes_the_menu_and_gateway_only_after_save() {
    use axum::{Json, Router, routing::get};
    use serde_json::{Value, json};
    let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", socket.local_addr().unwrap());
    let upstream = Router::new().route("/models", get(|| async {
        Json(json!({"data": (1..=28).map(|index| json!({"id":format!("upstream-{index}")})).collect::<Vec<_>>() }))
    }));
    tokio::spawn(async move { axum::serve(socket, upstream).await.unwrap() });
    let settings = Settings::default();
    let gateway = Gateway::new(settings.clone()).unwrap();
    let mut app = App::new(&Context::default(), settings, gateway.clone());
    let provider = Provider {
        base,
        ..Default::default()
    };
    app.edit.providers.push(provider.clone());
    let result = gateway.discover(provider.clone()).await.unwrap();
    let (send, receive) = mpsc::channel();
    app.discovery = Some(receive);
    send.send((provider, Ok(result))).unwrap();
    app.poll_discovery();
    assert!(app.cache_models.is_empty() && app.providers_changed());
    assert_eq!(app.edit.models().len(), 28);
    app.chat.draft = "/config".into();
    app.submit_draft();
    assert_eq!(app.edit.models().len(), 28);
    app.edit.providers[0].models[0].alias = "coding".into();
    let next = app.settings.provider_changes(&app.edit, None).unwrap();
    app.apply_providers(next);
    assert_eq!(app.cache_models.len(), 28);
    assert!(!app.chat.pool && !app.providers_changed());
    assert!(app.cache_models.contains(&"coding".to_owned()));
    let (address, _server) = gateway.serve().await.unwrap();
    let response = reqwest::Client::builder()
        .no_proxy()
        .build()
        .unwrap()
        .get(format!("{address}/models"))
        .bearer_auth(&gateway.token)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(response["data"].as_array().unwrap().len(), 28);
    assert_eq!(response["data"][0]["id"], "coding");
    app.chat.active.id = "existing".into();
    app.chat.draft = "/model coding".into();
    app.submit_draft();
    assert!(app.chat.pool);
    assert_eq!(app.chat.model, "coding");
    assert_eq!(app.chat.active.id, "existing");
}

#[derive(Default)]
pub(super) struct Editor {
    accounts: accounts::AccountEditor,
    transfer: transfer::Transfer,
    index: usize,
    pub mappings: bool,
    search: String,
    reset_scroll: bool,
    reveal_tab: bool,
    pub import: Option<String>,
    snapshots: HashMap<String, HashSet<String>>,
    filtered: Filtered,
}

#[derive(Default)]
struct Filtered {
    id: String,
    editing: Option<Id>,
    query: String,
    count: usize,
    indices: Vec<usize>,
}
impl Filtered {
    fn rows(&mut self, p: &Provider, query: &str, focus: Option<Id>) -> &[usize] {
        // Removing the last matching character must not remove the editor itself.
        let blurred = self.editing.is_some() && self.editing != focus;
        if blurred || self.id != p.id || self.query != query || self.count != p.models.len() {
            self.editing = None;
            self.id.clone_from(&p.id);
            self.query.clear();
            self.query.push_str(query);
            self.count = p.models.len();
            self.indices.clear();
            self.indices
                .extend(p.models.iter().enumerate().filter_map(|(i, m)| {
                    (query.is_empty()
                        || m.alias.to_lowercase().contains(query)
                        || m.upstream.to_lowercase().contains(query))
                    .then_some(i)
                }));
        }
        &self.indices
    }
}

#[test]
fn changing_a_filtered_alias_keeps_it_visible_until_blur() {
    let mut filtered = Filtered::default();
    let mut p = Provider {
        models: vec![
            Mapping::parse("coding=model-1"),
            Mapping::parse("design=art"),
        ],
        ..Default::default()
    };
    let alias = Some(Id::new("alias"));
    assert_eq!(filtered.rows(&p, "coding", alias), [0]);
    p.models[0].alias = "draft".into();
    filtered.editing = alias;
    assert_eq!(filtered.rows(&p, "coding", alias), [0]);
    assert!(filtered.rows(&p, "coding", None).is_empty());
    assert_eq!(filtered.rows(&p, "draft", alias), [0]);
    filtered.editing = alias;
    assert_eq!(filtered.rows(&p, "design", alias), [1]);
    assert_eq!(filtered.editing, None);
}

#[test]
fn mapping_filter_tracks_provider_edits_and_model_count() {
    let mut filtered = Filtered::default();
    let mut p = Provider {
        models: vec![
            Mapping::parse("coding=MODEL-1"),
            Mapping::parse("design=art"),
        ],
        ..Default::default()
    };
    p.models[0].enabled = false;
    assert_eq!(filtered.rows(&p, "model", None), [0]);
    assert_eq!(filtered.rows(&p, "design", None), [1]);
    let mut other = p.clone();
    other.id = "another-provider".into();
    other.models.swap(0, 1);
    assert_eq!(filtered.rows(&other, "design", None), [0]);
    other.models.remove(0);
    assert!(filtered.rows(&other, "design", None).is_empty());
    other.models[0].alias = "Design".into();
    filtered.id.clear();
    assert_eq!(filtered.rows(&other, "design", None), [0]);
}

#[cfg(feature = "ui-smoke")]
impl Editor {
    pub(super) fn preview_folder(&mut self) {
        self.index = 2;
        self.mappings = false;
    }
}

fn label(provider: &Provider) -> String {
    let name = provider.display_name();
    if name.is_empty() {
        tr("新供应商", "New provider").into()
    } else {
        name
    }
}

fn connection(ui: &mut Ui, provider: &mut Provider, weighted: bool) {
    if weighted {
        controls::weight(ui, &mut provider.weight);
    }
    ui.horizontal_wrapped(|ui| {
        ui.strong(tr("接口协议", "Protocol"));
        controls::segments(
            ui,
            "wire-api",
            &mut provider.chat_api,
            ["Responses", "Chat Completions"],
            false,
        );
    });
    if provider.chat_api {
        ui.colored_label(ui.visuals().warn_fg_color, tr("兼容模式支持函数调用，部分内置工具和自定义工具可能不可用。", "Compatibility mode supports function calls. Some built-in and custom tools may be unavailable."));
    }
    ui.add_space(6.0);
    for (name, value, hint) in [
        (
            tr("名称", "Name"),
            &mut provider.name,
            tr("留空使用地址中的域名", "Leave blank to use the host name"),
        ),
        (
            tr("地址", "Base URL"),
            &mut provider.base,
            "https://api.example.com/v1",
        ),
    ] {
        ui.horizontal(|ui| {
            ui.add_sized([84.0, 28.0], Label::new(RichText::new(name).strong()));
            ui.add(
                TextEdit::singleline(value)
                    .hint_text(hint)
                    .desired_width(ui.available_width() - 30.0),
            );
        });
    }
    let mut remove = None;
    for (slot, key) in provider.keys.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            ui.add_sized(
                [84.0, 28.0],
                Label::new(RichText::new(format!("{} {}", tr("密钥", "Key"), slot + 1)).strong()),
            );
            let show = ui.ctx().data(|d| {
                d.get_temp::<bool>(ui.id().with(("key-down", slot)))
                    .unwrap_or(false)
            });
            ui.add(
                TextEdit::singleline(key)
                    .password(!show)
                    .hint_text("API Key")
                    .desired_width(ui.available_width() - if slot > 0 { 98. } else { 62. }),
            );
            let eye = tool(
                ui,
                if show { Icon::EyeOff } else { Icon::Eye },
                tr("按住查看密钥", "Hold to show key"),
            );
            let down = eye.is_pointer_button_down_on() && eye.contains_pointer();
            if show != down {
                ui.ctx()
                    .data_mut(|d| d.insert_temp(ui.id().with(("key-down", slot)), down));
                ui.ctx().request_repaint();
            }
            if slot > 0 && tool(ui, Icon::Trash, crate::i18n::text("移除")).clicked() {
                remove = Some(slot);
            }
        });
    }
    if let Some(slot) = remove {
        provider.keys.remove(slot);
    }
    ui.horizontal_wrapped(|ui| {
        if ui
            .pixel_small_button(tr("+ 添加密钥", "+ Add key"))
            .clicked()
        {
            provider.keys.push(String::new());
        }
        ui.separator();
        ui.label(icon(Icon::Lock, 15.).color(if ui.visuals().dark_mode {
            Color32::from_rgb(255, 196, 70)
        } else {
            Color32::from_rgb(148, 92, 0)
        }));
        ui.weak(tr(
            "使用 Windows DPAPI 加密保存",
            "Encrypted with Windows DPAPI",
        ));
    });
    ui.add_space(8.0);
    ui.separator();
    ui.add_space(8.0);
}

fn mappings(ui: &mut Ui, provider: &mut Provider, editor: &mut Editor) {
    let snapshot = editor.snapshots.get(&provider.id);
    ui.horizontal_wrapped(|ui| {
        if ui
            .add(
                TextEdit::singleline(&mut editor.search)
                    .desired_width((ui.available_width() - 240.0).clamp(110.0, 390.0))
                    .hint_text(tr("搜索别名或模型 ID", "Search alias or model ID")),
            )
            .changed()
        {
            editor.reset_scroll = true;
        }
        if !editor.search.is_empty() && tool(ui, Icon::X, tr("清空搜索", "Clear search")).clicked()
        {
            editor.search.clear();
            editor.reset_scroll = true;
        }
        if ui.pixel_small_button(tr("批量添加", "Bulk add")).clicked() {
            editor.import = Some(String::new());
        }
    });
    let query = editor.search.trim().to_lowercase();
    let visible = editor
        .filtered
        .rows(provider, &query, ui.memory(|m| m.focused()));
    if visible.is_empty() {
        ui.weak(if provider.models.is_empty() {
            tr(
                "拉取供应商的模型列表，或手动添加模型 ID。",
                "Fetch the provider's models or add a model ID.",
            )
        } else {
            tr("没有匹配的模型", "No matching models")
        });
        return;
    }
    let mut all = visible.iter().all(|&index| provider.models[index].enabled);
    ui.horizontal_wrapped(|ui| {
        if ui
            .pixel_checkbox(&mut all, tr("全选筛选结果", "Select filtered"))
            .changed()
        {
            for &index in visible {
                provider.models[index].enabled = all;
            }
        }
        ui.small(format!("{} {}", visible.len(), tr("项", "matches")));
        ui.small(tr("点星标设为默认", "Star to set the default"));
    });
    let preferred = provider
        .models
        .iter()
        .position(|row| row.enabled && row.preferred)
        .or_else(|| provider.models.iter().position(|row| row.enabled));
    let narrow = ui.available_width() < 445.;
    let width = if narrow {
        (ui.available_width() - 126.).max(60.)
    } else {
        ((ui.available_width() - 174.) * 0.5).max(60.)
    };
    ui.horizontal(|ui| {
        if narrow {
            ui.small(tr("显示别名 → 上游模型 ID", "Alias → Upstream model ID"));
            return;
        }
        ui.add_space(60.0);
        ui.add_sized(
            [width + 20.0, 24.0],
            Label::new(tr("显示别名", "Model alias")),
        )
        .on_hover_text(tr(
            "多家供应商使用同一别名时按路由策略分配。",
            "Identical aliases share a routing strategy across providers.",
        ));
        ui.add_space(18.);
        ui.add_sized(
            [width + 20.0, 24.0],
            Label::new(tr("上游模型 ID", "Upstream model ID")),
        );
    });
    let mut star = None;
    let mut remove = None;
    let line_height = (ui.text_style_height(&TextStyle::Body) + 14.0).max(36.0);
    let height = if narrow {
        line_height * 2. + ui.spacing().item_spacing.y
    } else {
        line_height
    };
    let mut changed = false;
    let mut list = ScrollArea::vertical()
        .id_salt("model-rows")
        .max_height((ui.ctx().content_rect().height() - 490.0).clamp(175.0, 520.0));
    if std::mem::take(&mut editor.reset_scroll) {
        list = list.vertical_scroll_offset(0.0);
    }
    list.show_rows(ui, height, visible.len(), |ui, range| {
        for &index in &visible[range] {
            let row = &mut provider.models[index];
            ui.push_id(index, |ui| {
                let draw_upstream = |ui: &mut Ui, row: &mut Mapping| {
                    let upstream = ui.add(
                        TextEdit::singleline(&mut row.upstream)
                            .desired_width(width)
                            .hint_text("model-id"),
                    );
                    let edited = upstream.changed();
                    if snapshot.is_some_and(|ids| {
                        !row.upstream.is_empty() && !ids.contains(row.upstream.trim())
                    }) {
                        ui.painter().hline(
                            upstream.rect.x_range(),
                            upstream.rect.bottom(),
                            Stroke::new(2.0_f32, ui.visuals().warn_fg_color),
                        );
                        upstream.on_hover_text(tr(
                            "上游未返回此模型，已保留手动配置。",
                            "Not returned by upstream. Manual mapping retained.",
                        ));
                    }
                    edited
                };
                ui.horizontal_centered_height(line_height, |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ui.pixel_checkbox(&mut row.enabled, "")
                        .on_hover_text(tr("启用模型", "Enable model"));
                    let selected = preferred == Some(index);
                    let response = ui
                        .scope(|ui| {
                            if !selected {
                                ui.multiply_opacity(0.32);
                            }
                            pixel::button(ui, Art::Star, tr("设为默认模型", "Set as default"))
                        })
                        .inner;
                    if response.clicked() {
                        star = Some(index);
                    }
                    changed |= ui
                        .add(
                            TextEdit::singleline(&mut row.alias)
                                .desired_width(width)
                                .hint_text(tr("默认使用模型 ID", "Use model ID")),
                        )
                        .changed();
                    if !narrow {
                        ui.label(icon(Icon::ArrowRight, 15.).color(if row.enabled {
                            accent(ui)
                        } else {
                            muted(ui)
                        }));
                        changed |= draw_upstream(ui, row);
                    }
                    if tool(ui, Icon::Trash2, tr("删除映射", "Remove mapping")).clicked() {
                        remove = Some(index);
                    }
                });
                if narrow {
                    ui.horizontal_centered_height(line_height, |ui| {
                        ui.spacing_mut().item_spacing.x = 4.;
                        ui.add_space(39.);
                        ui.label(icon(Icon::ArrowRight, 15.).color(if row.enabled {
                            accent(ui)
                        } else {
                            muted(ui)
                        }));
                        changed |= draw_upstream(ui, row);
                    });
                }
            });
        }
    });
    if changed && !query.is_empty() {
        if let Some(focus) = ui.memory(|m| m.focused()) {
            editor.filtered.editing = Some(focus);
        } else {
            editor.filtered = Filtered::default();
        }
    }
    if let Some(index) = star {
        for row in &mut provider.models {
            row.preferred = false;
        }
        provider.models[index].enabled = true;
        provider.models[index].preferred = true;
    }
    if let Some(index) = remove {
        provider.models.remove(index);
    }
}

impl App {
    pub(super) fn import_mappings(&mut self, ctx: &Context) {
        self.poll_provider_transfer(ctx);
        let Some(text) = &mut self.provider_ui.import else {
            return;
        };
        let Some(provider) = self.edit.providers.get_mut(self.provider_ui.index) else {
            self.provider_ui.import = None;
            return;
        };
        let mut close = false;
        let dialog = crate::app::overlay(ctx, Id::new("import-models")).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 64.).clamp(120., 460.));
            ui.heading(tr("批量添加模型", "Add models in bulk"));
            ui.label(crate::i18n::text("模型 ID 或 别名=上游模型，每行一个"));
            ScrollArea::vertical().max_height(210.0).show(ui, |ui| {
                ui.add(
                    TextEdit::multiline(text)
                        .desired_width((ui.available_width() - 30.).max(60.))
                        .desired_rows(6)
                        .hint_text("coding=example-01\nexample-02"),
                );
            });
            let mut names = provider
                .models
                .iter()
                .map(|row| row.alias.trim())
                .collect::<HashSet<_>>();
            let rows = Mapping::parse_rows(text).collect::<Vec<_>>();
            let problem = rows.iter().position(|row| {
                row.alias.is_empty()
                    || row.upstream.is_empty()
                    || row.upstream.contains('=')
                    || !names.insert(&row.alias)
            });
            if let Some(index) = problem {
                let number = index + 1;
                let message = if crate::i18n::english() {
                    format!("Entry {number} has a duplicate alias or invalid mapping.")
                } else {
                    format!("第 {number} 项的别名重复或格式错误。")
                };
                ui.colored_label(ui.visuals().error_fg_color, message);
            }
            ui.horizontal(|ui| {
                if ui.pixel_button(tr("取消", "Cancel")).clicked() {
                    close = true;
                }
                if problem.is_none()
                    && !rows.is_empty()
                    && primary(ui, tr("添加到列表", "Add to list")).clicked()
                {
                    provider.models.splice(0..0, rows);
                    self.provider_ui.reset_scroll = true;
                    self.provider_ui.search.clear();
                    close = true;
                }
            });
        });
        if close || dialog.should_close() {
            self.provider_ui.import = None;
        }
    }

    pub(super) fn providers_changed(&self) -> bool {
        self.edit.pool != self.settings.pool
            || self.edit.providers != self.settings.providers
            || self.edit.strategy != self.settings.strategy
    }

    pub(super) fn provider_actions(&mut self, ui: &mut Ui) {
        let selected = self.edit.providers.get(self.provider_ui.index);
        let activate = selected.map(|provider| provider.id.clone());
        if self.providers_changed() {
            ui.colored_label(accent(ui), tr("未保存", "Unsaved"));
        } else if ui.available_width() > 520.0 {
            ui.weak(format!(
                "{} · {}",
                tr("可用模型", "Available models"),
                self.cache_models.len()
            ));
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if let Some(id) = activate
                && primary(ui, tr("保存并使用", "Save & use"))
                    .on_hover_text(tr(
                        "新对话固定使用此供应商及其默认模型。",
                        "Use this provider and its default model for new chats.",
                    ))
                    .clicked()
            {
                self.save_providers(Some(&id));
            }
            if ui.pixel_button(tr("保存", "Save")).clicked() {
                self.save_providers(None);
            }
            if tool(ui, Icon::Undo2, crate::i18n::text("撤销未保存修改")).clicked() {
                self.edit.providers.clone_from(&self.settings.providers);
                self.edit.strategy = self.settings.strategy.clone();
                self.edit.pool = self.settings.pool;
                self.provider_ui = Editor::default();
                self.discovery = None;
                self.notice.clear();
            }
        });
    }

    fn provider_busy(&self) -> bool {
        self.chat.busy && self.chat.pool
            || self.chat.background.iter().any(|s| s.busy && s.pool)
            || self.tools.running.is_some()
            || self
                .side
                .as_ref()
                .is_some_and(|chat| chat.busy && chat.pool)
    }

    fn save_providers(&mut self, activate: Option<&str>) {
        if self.provider_busy() {
            self.notice = crate::i18n::text("请等聚合任务完成再保存").into();
            return;
        }
        if self.discovery.is_some() {
            self.notice = crate::i18n::text("正在拉取模型…").into();
            return;
        }
        let result = self
            .settings
            .provider_changes(&self.edit, activate)
            .and_then(|mut next| {
                next.save()?;
                Ok(next)
            });
        let next = match result {
            Ok(next) => next,
            Err(error) => {
                self.notice = error.to_string();
                return;
            }
        };
        self.apply_providers(next);
    }

    pub(super) fn apply_providers(&mut self, next: Settings) {
        self.provider_ui.filtered = Filtered::default();
        route_stats::invalidate(&self.ctx);
        self.cache_models = next.models();
        self.gateway.configure(next.clone());
        self.chat.worker_request("configure");
        self.edit.providers.clone_from(&next.providers);
        self.edit.strategy = next.strategy.clone();
        self.edit.pool = next.pool;
        if self.chat.active.id.is_empty()
            && !self.chat.busy
            && (self.chat.pool != next.pool || self.chat.model != next.model)
        {
            self.chat.use_model(next.pool, &next.model);
        }
        self.settings = next;
        self.notice = format!(
            "{} · {} {}",
            crate::i18n::text("设置已保存"),
            self.cache_models.len(),
            tr(
                "个聚合模型可在新对话选择",
                "aggregate models available in new chats"
            )
        );
    }

    pub(super) fn providers(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            let (slot, _) = ui.allocate_exact_size(Vec2::splat(29.), Sense::hover());
            pixel::paint(ui, Art::Network, slot.center(), 28., 0.);
            ui.label(
                RichText::new(tr("供应商与模型", "Providers & models"))
                    .size(25.)
                    .strong(),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.pixel_menu_button(
                    format!(
                        "{}  {}",
                        tr("导入与备份", "Import & backup"),
                        char::from(Icon::ChevronDown)
                    ),
                    |ui| {
                        ui.set_min_width(204.);
                        self.provider_transfer_controls(ui);
                    },
                );
            });
        });
        ui.add_space(12.);
        if self.settings.recovered {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                tr(
                    "主配置不可用，已从本机加密备份恢复。请检查供应商配置并保存。",
                    "Recovered from an encrypted backup. Review your providers and save.",
                ),
            );
        }
        ui.separator();
        ui.add_space(6.);
        ui.scope(|ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(tr("路由策略", "Routing strategy"))
                        .size(16.)
                        .strong(),
                );
                ui.add_space(4.);
                ui.pixel_menu_button(
                    format!(
                        "{}  {}",
                        match &self.edit.strategy {
                            Strategy::Priority => crate::i18n::text("优先级").to_owned(),
                            Strategy::RoundRobin => crate::i18n::text("轮询").to_owned(),
                            Strategy::WeightedRoundRobin => {
                                tr("加权轮询", "Weighted round robin").to_owned()
                            }
                            Strategy::Pinned(id) => format!(
                                "{} · {}",
                                tr("固定", "Pinned"),
                                self.edit
                                    .providers
                                    .iter()
                                    .find(|provider| &provider.id == id)
                                    .map(|provider| short(&label(provider), 16))
                                    .unwrap_or_default()
                            ),
                        },
                        char::from(Icon::ChevronDown)
                    ),
                    |ui| {
                        ui.pixel_selectable_value(
                            &mut self.edit.strategy,
                            Strategy::Priority,
                            crate::i18n::text("优先级"),
                        )
                        .on_hover_text(crate::i18n::text("按供应商顺序，失败时切换"));
                        ui.pixel_selectable_value(
                            &mut self.edit.strategy,
                            Strategy::RoundRobin,
                            crate::i18n::text("轮询"),
                        )
                        .on_hover_text(crate::i18n::text("供应商与 Key 均匀分配"));
                        ui.pixel_selectable_value(
                            &mut self.edit.strategy,
                            Strategy::WeightedRoundRobin,
                            tr("加权轮询", "Weighted round robin"),
                        )
                        .on_hover_text(tr(
                            "在连接设置中为每家供应商指定权重",
                            "Set each weight under Connection",
                        ));
                        for provider in &self.edit.providers {
                            ui.pixel_selectable_value(
                                &mut self.edit.strategy,
                                Strategy::Pinned(provider.id.clone()),
                                format!(
                                    "{} · {}",
                                    tr("仅使用", "Only use"),
                                    short(&label(provider), 26)
                                ),
                            );
                        }
                    },
                );
                if ui
                    .pixel_small_button(tr("路由日志", "Routing logs"))
                    .clicked()
                {
                    self.page = Page::Log;
                    self.notice.clear();
                }
            });
            if matches!(self.edit.strategy, Strategy::Pinned(_)) {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    tr(
                        "固定路由只显示并使用指定供应商的模型。",
                        "Only the pinned provider's models appear and receive requests.",
                    ),
                );
            }
        });
        ui.add_space(5.);
        ui.separator();
        ui.add_space(12.);
        let editor = &mut self.provider_ui;
        let providers = &mut self.edit.providers;
        controls::folders(ui, providers, editor);
        if providers.is_empty() {
            ui.add_space(12.0);
            ui.weak(tr(
                "添加供应商后，可拉取模型或手动填写模型 ID。",
                "Add a provider to fetch models or enter model IDs manually.",
            ));
            return;
        }
        editor.index = editor.index.min(providers.len() - 1);
        let index = editor.index;
        let mut remove = false;
        let fetch = preferences::settings_card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                controls::segments(
                    ui,
                    "provider-page",
                    &mut editor.mappings,
                    [tr("连接设置", "Connection"), crate::i18n::text("模型映射")],
                    true,
                );
                let icons = 1 + usize::from(index > 0) + usize::from(index + 1 < providers.len());
                let toolbar =
                    (if crate::i18n::english() { 121. } else { 97. }) + icons as f32 * 39.;
                let gap = ui.available_rect_before_wrap().width() - toolbar;
                if gap > 0. {
                    ui.add_space(gap);
                }
                ui.allocate_ui_with_layout(
                    vec2(toolbar - 8., 36.),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        controls::switch(ui, &mut providers[index].enabled);
                        if index > 0 && tool(ui, Icon::ChevronsUp, tr("上移", "Move up")).clicked()
                        {
                            editor.index -= 1;
                        }
                        if index + 1 < providers.len()
                            && tool(ui, Icon::ChevronsDown, tr("下移", "Move down")).clicked()
                        {
                            editor.index += 1;
                        }
                        remove =
                            tool(ui, Icon::Trash2, tr("移除供应商", "Remove provider")).clicked();
                    },
                );
            });
            if remove {
                let id = providers.remove(index).id;
                editor.snapshots.remove(&id);
                editor.index = index.saturating_sub(1);
                editor.search.clear();
                if matches!(&self.edit.strategy, Strategy::Pinned(value) if value == &id) {
                    self.edit.strategy = Strategy::Priority;
                }
                return false;
            }
            if index != editor.index {
                editor.reveal_tab = true;
            }
            providers.swap(index, editor.index);
            let provider = &mut providers[editor.index];
            ui.add_space(10.);
            ui.push_id(provider.id.clone(), |ui| {
                controls::summary(ui, provider);
                ui.add_space(4.);
                if !editor.mappings {
                    connection(
                        ui,
                        provider,
                        self.edit.strategy == Strategy::WeightedRoundRobin,
                    );
                }
                let mut fetch = false;
                ui.horizontal_wrapped(|ui| {
                    if self.discovery.is_some() {
                        ui.spinner();
                    } else {
                        fetch = ui.pixel_button(tr("拉取模型", "Fetch models")).clicked();
                    }
                    if ui.pixel_button(tr("+ 添加模型", "+ Add model")).clicked() {
                        editor.mappings = true;
                        editor.reset_scroll = true;
                        editor.search.clear();
                        if !provider
                            .models
                            .iter()
                            .any(|row| row.alias.is_empty() && row.upstream.is_empty())
                        {
                            provider.models.insert(0, Mapping::parse(""));
                        }
                    }
                });
                if editor.mappings {
                    mappings(ui, provider, editor);
                }
                fetch
            })
            .inner
        });
        if fetch {
            let provider = &providers[editor.index];
            let mut request = provider.clone();
            request.keys.truncate(1);
            if let Some(key) = request.keys.first_mut() {
                *key = key.trim().to_owned();
            }
            request.models.clear();
            if let Err(error) = request.endpoint("models") {
                self.notice = error.to_string();
                return;
            }
            let gateway = self.gateway.clone();
            let (send, receive) = mpsc::channel();
            self.discovery = Some(receive);
            self.notice.clear();
            let ctx = ui.ctx().clone();
            tokio::spawn(async move {
                let result = gateway
                    .discover(request.clone())
                    .await
                    .map_err(|error| error.to_string());
                let _ = send.send((request, result));
                ctx.request_repaint();
            });
        }
    }

    pub(super) fn poll_discovery(&mut self) {
        let Some(receive) = &self.discovery else {
            return;
        };
        let (request, result) = match receive.try_recv() {
            Ok(message) => message,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(_) => {
                self.discovery = None;
                self.notice = tr("拉取已中断", "Fetch interrupted").into();
                return;
            }
        };
        self.discovery = None;
        let Some((index, provider)) = self
            .edit
            .providers
            .iter_mut()
            .enumerate()
            .find(|(_, item)| item.id == request.id)
        else {
            return;
        };
        if request.base != provider.base
            || request.keys.first().map(String::as_str)
                != provider.keys.first().map(|key| key.trim())
        {
            self.notice = tr(
                "连接信息已更改，请重新拉取。",
                "Connection changed. Fetch models again.",
            )
            .into();
            return;
        }
        match result {
            Ok(models) => {
                let count = models.len();
                let added = provider.sync_models(&models);
                self.provider_ui
                    .snapshots
                    .insert(provider.id.clone(), models.into_iter().collect());
                if self.provider_ui.index == index {
                    self.provider_ui.mappings = true;
                    self.provider_ui.reset_scroll = true;
                    self.provider_ui.filtered = Filtered::default();
                    self.provider_ui.search.clear();
                }
                self.notice = if crate::i18n::english() {
                    format!("Fetched {count} · {added} new. Review selections and save to apply.")
                } else {
                    format!("已拉取 {count} 个模型，新增 {added} 个。请核对勾选项并保存。")
                };
            }
            Err(error) => self.notice = format!("{} · {error}", tr("拉取模型失败", "Fetch failed")),
        }
    }
}
