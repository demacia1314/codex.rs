mod add;
mod list;
mod mcp;
use super::*;
use crate::chat::Plugin;
use serde_json::{Value, json};

#[derive(Default)]
pub(super) struct Browser {
    pub tab: &'static str,
    pub(super) adding: bool,
    creator: add::Creator,
    confirm: Option<Plugin>,
    tool: Option<mcp::Inspection>,
    index: list::Index,
    skill: SkillPreview,
    source: String,
    source_action: Option<(&'static str, String)>,
}

#[derive(Default)]
struct SkillPreview {
    path: String,
    content: String,
    job: Option<mpsc::Receiver<String>>,
}

impl SkillPreview {
    fn show(&mut self, ui: &mut Ui, path: &str) {
        let open = self.path == path && !path.is_empty();
        let file = std::path::Path::new(path);
        let local = file.is_absolute()
            && !path.starts_with(r"\\")
            && !path.starts_with("//")
            && file
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.eq_ignore_ascii_case("skill.md"));
        ui.horizontal_wrapped(|ui| {
            if tool(ui, Icon::Copy, tr("复制路径", "Copy path")).clicked() {
                ui.ctx().copy_text(path.to_owned());
            }
            if local
                && ui
                    .pixel_button(if open {
                        tr("收起", "Collapse")
                    } else {
                        tr("查看 SKILL.md", "View SKILL.md")
                    })
                    .clicked()
            {
                *self = Self::default();
                if open {
                    return;
                }
                let (tx, rx) = mpsc::channel();
                self.job = Some(rx);
                self.path = path.into();
                let file = file.to_owned();
                let ctx = ui.ctx().clone();
                tokio::task::spawn_blocking(move || {
                    let content = match super::instructions::read(&file) {
                        Ok(Some(body)) => body,
                        Ok(None) => "SKILL.md not found".into(),
                        Err(e) => e.to_string(),
                    };
                    let _ = tx.send(content);
                    ctx.request_repaint();
                });
            }
            ui.add(
                Label::new(RichText::new(path).weak().size(13.))
                    .wrap()
                    .selectable(true),
            );
        });
        if self.path != path || path.is_empty() {
            return;
        }
        if let Some(rx) = &self.job {
            match rx.try_recv() {
                Ok(body) => self.content = body,
                Err(mpsc::TryRecvError::Empty) => {
                    ui.spinner();
                    return;
                }
                Err(_) => self.content = tr("无法预览技能", "Could not preview skill").into(),
            }
            self.job = None;
        }
        ui.push_id(("skill", path), |ui| {
            blocks::limited(ui, &self.content, BlockKind::Source, 310.);
        });
    }
}
fn valid_source(source: &str) -> bool {
    let path = std::path::Path::new(source);
    if path.is_absolute() {
        return !source.starts_with(['\\', '/']);
    }
    reqwest::Url::parse(source).is_ok_and(|url| {
        url.scheme() == "https"
            && url.host_str().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
            && url.path().trim_matches('/').contains('/')
    })
}

impl Browser {
    pub(super) fn close_confirmation(&mut self) {
        self.confirm = None;
        self.source_action = None;
    }

    fn source_panel(
        &mut self,
        ui: &mut Ui,
        sources: &[(String, String)],
        pick_source: &mut bool,
    ) -> Option<(&'static str, Value)> {
        ui.weak(tr(
            "仅添加可信来源。修改将影响共享当前 Codex 配置的客户端。",
            "Only add trusted sources. Changes apply to clients sharing this Codex configuration.",
        ));
        let mut request = None;
        if let Some((method, target)) = &self.source_action {
            ui.strong(match *method {
                "marketplace/remove" => tr("确认移除此来源？", "Remove this source?"),
                "marketplace/upgrade" => tr(
                    "确认从 Git 更新此市场？",
                    "Update this marketplace from Git?",
                ),
                _ => tr("确认添加此来源？", "Add this source?"),
            });
            ui.add(Label::new(target.as_str()).wrap());
            let confirmed = ui.pixel_button(tr("确认", "Confirm")).clicked();
            if confirmed {
                let params = if *method == "marketplace/add" {
                    json!({"source":target})
                } else {
                    json!({"marketplaceName":target})
                };
                request = Some((*method, params));
            }
            if confirmed || ui.pixel_button(tr("取消", "Cancel")).clicked() {
                self.source_action = None;
            }
            return request;
        }
        ui.add(
            crate::widgets::TextEdit::singleline(&mut self.source)
                .hint_text(tr(
                    "本地目录或 HTTPS Git 仓库地址",
                    "Local directory or HTTPS Git repository URL",
                ))
                .desired_width(f32::INFINITY),
        );
        ui.horizontal_wrapped(|ui| {
            if ui.pixel_button(tr("选择文件夹", "Choose folder")).clicked() {
                *pick_source = true;
            }
            let source = self.source.trim();
            let valid = !source.is_empty() && valid_source(source);
            if ui.add_enabled(valid,crate::widgets::Button::new(tr("添加来源", "Add source"))).clicked() {
                self.source_action = Some(("marketplace/add",source.to_owned()));
            }
            if !source.is_empty() && !valid {
                ui.weak(tr("请选择本机绝对路径或不含凭据与查询参数的 HTTPS 仓库地址。", "Use an absolute local path or an HTTPS repository URL without credentials or query parameters."));
            }
        });
        for (name, kind) in sources {
            ui.horizontal_wrapped(|ui| {
                ui.strong(name);
                ui.small(kind);
                if kind == "git" && ui.pixel_button(tr("更新", "Update")).clicked() {
                    self.source_action = Some(("marketplace/upgrade", name.clone()));
                }
                if ui.pixel_button(tr("移除", "Remove")).clicked() {
                    self.source_action = Some(("marketplace/remove", name.clone()));
                }
            });
        }
        request
    }
}

fn label(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

pub(super) fn web_link(ui: &mut Ui, url: &str, caption: &str) {
    if let Ok(parsed) = reqwest::Url::parse(url)
        && parsed.scheme() == "https"
        && let Some(host) = parsed.host_str()
    {
        let label = format!("{caption} · {host}");
        let response = ui.link(label.as_str());
        files::links::interact(&response, &label, url);
        response.on_hover_text(url);
    }
}

fn insert_button(ui: &mut Ui) -> bool {
    ui.add(crate::widgets::Button::new(tr("插入对话", "Use in chat")).selected(true))
        .on_hover_text(tr(
            "将引用添加到当前草稿",
            "Insert a reference into your draft",
        ))
        .clicked()
}

fn toggle(ui: &mut Ui, expanded: bool) -> bool {
    ui.pixel_button(if expanded {
        tr("收起", "Collapse")
    } else {
        tr("查看详情", "View details")
    })
    .clicked()
}

impl App {
    pub(super) fn extension_panel(&mut self, ui: &mut Ui) {
        if self.chat.waiting("initialize") {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(self.engine_status());
            });
            return;
        }
        let browser = &mut self.extensions_ui;
        if browser.tab.is_empty() {
            browser.tab = "plugins";
        }
        ui.add_space(12.);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(5., 6.);
            for (key, title, art) in [
                ("plugins", tr("已安装", "Installed"), Art::Plugin),
                ("market", tr("插件市场", "Marketplace"), Art::Globe),
                ("skills", tr("技能", "Skills"), Art::Star),
                ("mcp", "MCP", Art::Network),
                ("agents.md", "AGENTS.md", Art::Files),
                ("apps", tr("连接器", "Apps"), Art::MintFolder),
                ("hooks", "Hooks", Art::Terminal),
            ] {
                if add::tab(ui, key, title, art, browser.tab == key).navigated()
                    && browser.tab != key
                {
                    browser.tab = key;
                    browser.close_confirmation();
                    browser.adding = false;
                    self.tools.filter.clear();
                }
            }
        });
        ui.add_space(4.);
        browser
            .creator
            .poll(&mut self.chat, browser.tab, &mut browser.adding);
        let tab = browser.tab;
        self.chat.ensure_catalog(tab);
        let mut area = ScrollArea::vertical()
            .id_salt(("extensions", tab))
            .auto_shrink([false, false]);
        if tab != "agents.md" && browser.index.new_filter(self.tools.filter.trim()) {
            browser.confirm = None;
            area = area.vertical_scroll_offset(0.);
        }
        area.show(ui, |ui| {
            ui.push_id(("extension-content", tab), |ui| {
                if tab == "agents.md" {
                    self.instructions.show(ui, &self.chat);
                } else {
                    self.extension_content(ui, tab);
                }
            });
        });
    }

    fn extension_content(&mut self, ui: &mut Ui, tab: &'static str) {
        let browser = &mut self.extensions_ui;
        let query = self.tools.filter.trim();
        let details_anchor = ui.separator();
        let mut rpc = None;
        let mut pick_source = false;
        let mut mention = None;
        let pending = self.chat.waiting("plugin/install")
            || self.chat.waiting("config/value/write")
            || self.chat.waiting("plugin/uninstall")
            || self.chat.waiting("marketplace/add")
            || self.chat.waiting("marketplace/remove")
            || self.chat.waiting("marketplace/upgrade")
            || self.chat.waiting("plugin/read")
            || self.chat.waiting("skills/config/write")
            || self.chat.waiting("mcpServer/oauth/login");
        let calling = self.chat.waiting("mcpServer/tool/call")
            || self.chat.waiting("mcpServer/resource/read");
        let loading = self.chat.waiting(match tab {
            "skills" => "skills/list",
            "mcp" => "mcpServerStatus/list",
            "apps" => "app/list",
            "hooks" => "hooks/list",
            "market" => "plugin/list",
            _ => "plugin/installed",
        });
        let searching = tab == "market" && self.chat.waiting("plugin/search");
        if pending || loading || searching || calling {
            let slot = Rect::from_center_size(details_anchor.rect.center(), Vec2::splat(14.));
            Spinner::new().paint_at(ui, slot);
        }
        if matches!(tab, "skills" | "mcp") {
            let skill = tab == "skills";
            ui.horizontal_wrapped(|ui| {
                let n = if skill {
                    self.chat.skills.len() + self.chat.catalog.disabled.len()
                } else {
                    self.chat.catalog.servers.len()
                };
                let title = if skill {
                    tr("技能库", "Skill library")
                } else {
                    tr("MCP 服务", "MCP servers")
                };
                ui.label(RichText::new(title).strong().size(18.));
                ui.colored_label(accent(ui), format!("{n:02}"));
                ui.separator();
                let action = if browser.adding {
                    tr("收起", "Collapse")
                } else if skill {
                    tr("+ 新建技能", "+ New skill")
                } else {
                    tr("+ 添加服务", "+ Add server")
                };
                if primary(ui, action).clicked() {
                    browser.adding = !browser.adding;
                }
                if !skill
                    && !self.chat.waiting("config/mcpServer/reload")
                    && tool(
                        ui,
                        Icon::RefreshCw,
                        tr("重新载入 MCP 配置", "Reload MCP configuration"),
                    )
                    .clicked()
                {
                    rpc = Some(("config/mcpServer/reload", json!({})));
                }
            });
            if browser.adding {
                ui.add_space(6.);
                super::preferences::settings_card(ui, |ui| {
                    browser.creator.form(ui, skill, &mut self.chat, pending);
                });
            }
            browser.creator.feedback(ui, skill);
            ui.add_space(6.);
        }
        if tab == "market" {
            let term = self.tools.filter.trim();
            if !term.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(
                            !pending && (!searching || term != self.chat.catalog.search),
                            crate::widgets::Button::new(tr(
                                "通过引擎搜索市场",
                                "Search marketplace via engine",
                            )),
                        )
                        .clicked()
                    {
                        browser.confirm = None;
                        self.chat.error.clear();
                        self.chat.search_plugins(term, false);
                    }
                    if term == self.chat.catalog.search
                        && ui
                            .pixel_button(tr("返回本地筛选", "Filter locally"))
                            .clicked()
                    {
                        browser.confirm = None;
                        self.chat.search_plugins("", false);
                    }
                });
            }
            let locked =
                pending || self.chat.waiting("config/read") || !self.chat.ready || self.chat.busy;
            ui.collapsing(
                tr("管理市场来源", "Manage marketplace sources"),
                |ui| {
                    ui.add_enabled_ui(!locked, |ui| {
                        rpc =
                            browser.source_panel(ui, &self.chat.catalog.sources, &mut pick_source);
                    });
                },
            );
            if rpc.is_some() {
                browser.confirm = None;
            }
        }
        let catalog = &self.chat.catalog;
        let remote = tab == "market" && !query.is_empty() && catalog.search == query;
        if browser.index.update(&self.chat, tab, query, remote) {
            browser.tool = None;
        }
        for warning in &catalog.warnings {
            ui.colored_label(ui.visuals().warn_fg_color, warning);
        }
        for app in &catalog.authorizations {
            ui.label(format!(
                "{} · {}",
                tr("需要授权", "Authorization required"),
                label(&app["name"])
            ));
            web_link(ui, label(&app["installUrl"]), tr("连接", "Connect"));
        }
        let count;
        match tab {
            "skills" => {
                count = browser.index.rows.len() + browser.index.disabled.len();
                for (enabled, skills, filtered) in [
                    (true, &self.chat.skills, &browser.index.rows),
                    (false, &catalog.disabled, &browser.index.disabled),
                ] {
                    let n = filtered.len();
                    if n == 0 {
                        continue;
                    }
                    let section = if enabled {
                        tr("已启用", "Enabled")
                    } else {
                        tr("已停用", "Disabled")
                    };
                    let key = ("skills", enabled, !query.is_empty());
                    CollapsingHeader::new(RichText::new(format!("{section} · {n}")).strong())
                        .id_salt(key)
                        .default_open(enabled || !query.is_empty())
                        .show(ui, |ui| {
                            let active = browser
                                .index
                                .expanded
                                .filter(|(on, _)| *on == enabled)
                                .map(|(_, i)| i);
                            list::rows(
                                ui,
                                if enabled { "enabled" } else { "disabled" },
                                n,
                                active,
                                |ui, layout, i, expanded| {
                                    let (name, description, path) = &skills[filtered[i]];
                                    let source = std::path::Path::new(path)
                                        .parent()
                                        .and_then(|p| p.to_str())
                                        .unwrap_or(path);
                                    list::Card {
                                        art: Art::Star,
                                        title: &format!("${name}"),
                                        status: section,
                                        tint: if enabled { accent(ui) } else { muted(ui) },
                                        source,
                                        description,
                                    }
                                    .show(ui, layout, |ui| {
                                        if toggle(ui, expanded) {
                                            browser.index.expanded =
                                                (!expanded).then_some((enabled, i));
                                        }
                                        if enabled && !path.is_empty() && insert_button(ui) {
                                            mention = Some(format!("[${name}]({path}) "));
                                        }
                                    });
                                    if expanded {
                                        crate::widgets::card(ui, |ui| {
                                            ui.add(Label::new(description).wrap().selectable(true));
                                            browser.skill.show(ui, path);
                                            if ui
                                                .add_enabled(
                                                    !pending && !path.is_empty(),
                                                    crate::widgets::Button::new(if enabled {
                                                        tr("停用技能", "Disable skill")
                                                    } else {
                                                        tr("启用技能", "Enable skill")
                                                    }),
                                                )
                                                .clicked()
                                            {
                                                rpc = Some((
                                                    "skills/config/write",
                                                    json!({"path":path,"enabled":!enabled}),
                                                ));
                                            }
                                        });
                                    }
                                },
                            );
                        });
                    ui.separator();
                }
            }
            "mcp" => {
                if !self.chat.loaded {
                    ui.weak(tr(
                        "在此引擎中开始或继续对话后，即可手动调用工具。",
                        "Start or continue a chat in this engine to run tools manually.",
                    ));
                }
                if !catalog.tool_result.is_empty() {
                    ui.collapsing(
                        tr("上次调用或读取结果", "Last tool or resource result"),
                        |ui| {
                            for path in &catalog.tool_media {
                                super::attachments::inline(ui, &mut self.chat.media, path);
                            }
                            blocks::limited(ui, &catalog.tool_result, BlockKind::Output, 310.);
                        },
                    );
                }
                if !catalog.oauth.is_empty() {
                    web_link(
                        ui,
                        &catalog.oauth,
                        tr("在浏览器中授权", "Authorize in browser"),
                    );
                }
                count = browser.index.servers.len();
                if let Some(action) = mcp::show(
                    ui,
                    &self.chat,
                    &mut browser.index,
                    &mut browser.tool,
                    pending || loading,
                    calling,
                    &details_anchor,
                ) {
                    rpc = Some(action);
                }
            }
            "apps" => {
                count = browser.index.rows.len();
                let active = browser.index.expanded.map(|(_, i)| i);
                list::rows(ui, "apps", count, active, |ui, layout, i, expanded| {
                    let app = &catalog.apps[browser.index.rows[i]];
                    let name = label(&app["name"]);
                    let enabled = app["isAccessible"] == true && app["isEnabled"] != false;
                    let description = label(&app["description"]);
                    list::Card {
                        art: Art::MintFolder,
                        title: name,
                        description,
                        source: tr("连接器", "App"),
                        status: if enabled {
                            tr("已连接", "Connected")
                        } else {
                            tr("未连接", "Not connected")
                        },
                        tint: if enabled { accent(ui) } else { muted(ui) },
                    }
                    .show(ui, layout, |ui| {
                        if toggle(ui, expanded) {
                            browser.index.expanded = (!expanded).then_some((true, i));
                        }
                        if enabled && insert_button(ui) {
                            mention = Some(format!("[${name}](app://{}) ", label(&app["id"])));
                        }
                    });
                    if expanded {
                        crate::widgets::card(ui, |ui| {
                            ui.strong(name);
                            ui.add(Label::new(description).wrap().selectable(true));
                            if !enabled {
                                web_link(ui, label(&app["installUrl"]), tr("连接", "Connect"));
                            }
                        });
                    }
                });
            }
            "hooks" => {
                count = browser.index.rows.len();
                let active = browser.index.expanded.map(|(_, i)| i);
                list::rows(ui, "hooks", count, active, |ui, layout, i, expanded| {
                    let hook = &catalog.hooks[browser.index.rows[i]];
                    let path = label(&hook["sourcePath"]);
                    let message = label(&hook["statusMessage"]);
                    list::Card {
                        art: Art::Terminal,
                        title: label(&hook["eventName"]),
                        description: message,
                        source: path,
                        status: hook["trustStatus"].as_str().unwrap_or("Hook"),
                        tint: muted(ui),
                    }
                    .show(ui, layout, |ui| {
                        if toggle(ui, expanded) {
                            browser.index.expanded = (!expanded).then_some((true, i));
                        }
                        if !path.is_empty()
                            && ui.pixel_button(tr("复制路径", "Copy path")).clicked()
                        {
                            ui.ctx().copy_text(path.to_owned());
                        }
                    });
                    if expanded {
                        crate::widgets::card(ui, |ui| {
                            ui.add(Label::new(path).wrap().selectable(true));
                            ui.add(Label::new(message).wrap().selectable(true));
                        });
                    }
                });
            }
            _ => {
                if let Some(plugin) = &browser.confirm {
                    let detail = &catalog.detail;
                    ui.strong(format!("{} · {}", plugin.name, plugin.market));
                    ui.label(label(&detail["description"]));
                    for key in ["skills", "apps", "mcpServers", "hooks"] {
                        let names = detail[key]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|item| {
                                item.as_str()
                                    .or(item["name"].as_str())
                                    .or(item["eventName"].as_str())
                            })
                            .collect::<Vec<_>>();
                        if !names.is_empty() {
                            ui.label(format!("{key} · {}", names.join(", ")));
                        }
                    }
                    let verified = !plugin.id.is_empty()
                        && detail["summary"]["id"] == plugin.id
                        && detail["marketplaceName"] == plugin.market
                        && detail["summary"]["installed"] == plugin.installed
                        && detail["summary"]["enabled"] == plugin.enabled;
                    let allowed = plugin.available && Plugin::allowed(&detail["summary"]);
                    if verified {
                        let summary = &detail["summary"];
                        if let Some(version) = summary["localVersion"]
                            .as_str()
                            .or(summary["version"].as_str())
                        {
                            ui.small(format!("{} · {version}", tr("版本", "Version")));
                        }
                        if let Some(path) = plugin.params["marketplacePath"].as_str() {
                            ui.add(Label::new(path).wrap());
                        }
                        if let Some(reason) = summary["disabledReason"].as_str() {
                            ui.colored_label(ui.visuals().warn_fg_color, reason);
                        }
                        if !plugin.installed && summary["mustShowInstallationInterstitial"] == true
                        {
                            ui.label(tr("暂不支持此插件要求的额外确认，已阻止安装。", "Installation blocked because this plugin requires an unsupported confirmation step."));
                        }
                        for app in detail["apps"].as_array().into_iter().flatten() {
                            web_link(ui, label(&app["installUrl"]), label(&app["name"]));
                        }
                    } else if !pending {
                        ui.weak(tr(
                            "详情已过期，请刷新后重试。",
                            "Details are out of date. Refresh and try again.",
                        ));
                    }
                    ui.label(tr(
                        "插件可能包含可执行的工具和钩子，请确认来源可信。",
                        "Plugins may run tools and hooks. Check the source before installing.",
                    ));
                    let caption = if plugin.installed {
                        tr("确认卸载", "Confirm uninstall")
                    } else {
                        tr("确认安装", "Confirm install")
                    };
                    let mut close = false;
                    if let Some(change) = plugin.activation() {
                        let caption = if plugin.enabled {
                            tr("停用此插件", "Disable plugin")
                        } else {
                            tr("启用此插件", "Enable plugin")
                        };
                        if ui
                            .add_enabled(
                                verified && !pending && allowed && !self.chat.busy,
                                crate::widgets::Button::new(caption),
                            )
                            .on_hover_text(tr(
                                "修改 Codex 用户配置",
                                "Update your Codex user configuration",
                            ))
                            .clicked()
                        {
                            rpc = Some(("config/value/write", change));
                            close = true;
                        }
                    }
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(
                                verified
                                    && !pending
                                    && !self.chat.busy
                                    && (plugin.installed || allowed),
                                crate::widgets::Button::new(caption),
                            )
                            .clicked()
                        {
                            rpc = Some(if plugin.installed {
                                ("plugin/uninstall", json!({"pluginId":plugin.id}))
                            } else {
                                ("plugin/install", plugin.params.clone())
                            });
                            close = true;
                        }
                        close |= ui.pixel_button(tr("返回", "Back")).clicked();
                    });
                    if close {
                        browser.confirm = None;
                    }
                    ui.separator();
                }
                let plugins = if remote {
                    &catalog.matches
                } else {
                    &catalog.plugins
                };
                count = browser.index.rows.len();
                list::rows(ui, tab, count, None, |ui, layout, i, _| {
                    let plugin = &plugins[browser.index.rows[i]];
                    let (status, tint) = match (plugin.installed, plugin.enabled, plugin.available)
                    {
                        (true, true, _) => (tr("已启用", "Enabled"), accent(ui)),
                        (true, false, _) => (tr("已停用", "Disabled"), muted(ui)),
                        (false, _, false) => {
                            (tr("不可安装", "Unavailable"), ui.visuals().warn_fg_color)
                        }
                        _ => (tr("可安装", "Available"), accent(ui)),
                    };
                    let source = if plugin.market.is_empty() {
                        tr("未知来源", "Unknown source").to_owned()
                    } else {
                        format!("{} · {}", tr("来源", "Source"), short(&plugin.market, 180))
                    };
                    list::Card {
                        art: if plugin.installed {
                            Art::Plugin
                        } else {
                            Art::Globe
                        },
                        title: &plugin.name,
                        status,
                        tint,
                        source: &source,
                        description: &plugin.description,
                    }
                    .show(ui, layout, |ui| {
                        if ui
                            .add_enabled(
                                !pending && !loading && rpc.is_none(),
                                crate::widgets::Button::new(
                                    if !plugin.installed && plugin.available {
                                        tr("查看并安装", "View & install")
                                    } else {
                                        tr("查看详情", "View details")
                                    },
                                ),
                            )
                            .clicked()
                        {
                            browser.confirm = Some(plugin.clone());
                            rpc = Some(("plugin/read", plugin.params.clone()));
                            details_anchor.scroll_to_me(Some(Align::Min));
                        }
                        if plugin.installed && plugin.enabled && insert_button(ui) {
                            mention = Some(format!("[@{}](plugin://{}) ", plugin.name, plugin.id));
                        }
                    });
                });
                if remote
                    && catalog.next_cursor.is_some()
                    && !searching
                    && !pending
                    && ui.pixel_button(tr("加载更多", "Load more")).clicked()
                {
                    self.chat.search_plugins(self.tools.filter.trim(), true);
                }
            }
        }
        if count == 0 && !loading && !searching && !browser.adding {
            let filtered = !query.is_empty();
            let (art, message) = if filtered {
                (Art::Search, tr("没有匹配的项目", "No matching items"))
            } else {
                match tab {
                    "plugins" => (Art::Plugin, tr("还没有安装插件", "No plugins installed")),
                    "market" => (
                        Art::Globe,
                        tr(
                            "添加市场来源后可在这里发现插件",
                            "Add a marketplace source to discover plugins",
                        ),
                    ),
                    "apps" => (
                        Art::MintFolder,
                        tr(
                            "此账号没有可用的连接器",
                            "No apps available for this account",
                        ),
                    ),
                    "hooks" => (Art::Terminal, tr("还没有配置 Hooks", "No hooks configured")),
                    "skills" => (
                        Art::Star,
                        tr(
                            "点上方「新建技能」开始",
                            "Use New skill to create your first skill",
                        ),
                    ),
                    "mcp" => (
                        Art::Network,
                        tr(
                            "点上方「添加服务」连接第一个服务器",
                            "Use Add server to connect your first MCP server",
                        ),
                    ),
                    _ => (Art::Search, tr("没有匹配的项目", "No matching items")),
                }
            };
            ui.add_space(9.);
            crate::widgets::card(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let (slot, _) = ui.allocate_exact_size(Vec2::splat(39.), Sense::hover());
                    pixel::paint(ui, art, slot.center(), 34., 0.);
                    ui.label(message);
                    if filtered && ui.pixel_button(tr("清除搜索", "Clear search")).clicked() {
                        self.tools.filter.clear();
                    } else if tab == "plugins"
                        && !filtered
                        && ui
                            .pixel_button(tr("浏览市场", "Browse marketplace"))
                            .clicked()
                    {
                        browser.tab = "market";
                        browser.close_confirmation();
                    }
                });
            });
        }
        if pick_source {
            self.file_dialog(
                FileAction::Folder,
                |d| d,
                |app, path| {
                    app.extensions_ui.source = path.display().to_string();
                },
            );
        }
        if let Some((method, params)) = rpc {
            self.chat.error.clear();
            if matches!(method, "mcpServer/tool/call" | "mcpServer/resource/read") {
                self.chat.busy = true;
                self.chat.since = Instant::now();
                self.chat.catalog.tool_result.clear();
            }
            if method == "plugin/read" {
                self.chat.catalog.detail = Value::Null;
            }
            self.chat.rpc(method, params);
        }
        if let Some(value) = mention {
            if !self.chat.draft.is_empty() && !self.chat.draft.ends_with(char::is_whitespace) {
                self.chat.draft.push(' ');
            }
            self.chat.draft.push_str(&value);
            self.page = Page::Chat;
            self.focus_draft = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_local_paths_and_clean_https_sources() {
        assert!(valid_source(r"C:\Example\Demo"));
        assert!(valid_source("https://example.org/test/market.git"));
        for source in [
            "",
            "../demo",
            "file:///folder",
            "http://example.org/test/market",
            "https://user@example.org/test/market",
            "https://example.org/test/market?key=test",
            r"\\host\share\dir",
        ] {
            assert!(!valid_source(source), "{source}");
        }
    }
}
