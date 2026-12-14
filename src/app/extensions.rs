mod add;
use super::*;
use crate::chat::Plugin;
use serde_json::{Value, json};

#[derive(Default)]
pub(super) struct Browser {
    pub tab: &'static str,
    pub(super) adding: bool,
    creator: add::Creator,
    confirm: Option<Plugin>,
    tool: Option<(String, String, String)>,
    arguments: String,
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
        ScrollArea::vertical()
            .id_salt(("skill", path))
            .max_height(310.)
            .show(ui, |ui| {
                ui.add(
                    Label::new(RichText::new(&self.content).monospace())
                        .wrap()
                        .selectable(true),
                );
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
            if ui.add_enabled(valid_source(source),crate::widgets::Button::new(tr("添加来源", "Add source"))).clicked() {
                self.source_action = Some(("marketplace/add",source.to_owned()));
            }
            if !source.is_empty() && !valid_source(source) {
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
        ui.hyperlink_to(format!("{caption} · {host}"), url);
    }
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
                if add::tab(ui, key, title, art, browser.tab == key).clicked() {
                    browser.tab = key;
                    browser.confirm = None;
                    browser.source_action = None;
                    browser.adding = false;
                    self.tools.filter.clear();
                }
            }
        });
        ui.add_space(4.);
        browser.creator.poll(&mut self.chat, &mut browser.adding);
        let tab = browser.tab;
        if tab == "agents.md" {
            self.instructions.show(ui, &self.chat);
            return;
        }
        if tab == "apps"
            && self.chat.ready
            && !self.chat.catalog.apps_loaded
            && !self.chat.waiting("app/list")
        {
            self.chat.catalog.apps_loaded = true;
            self.chat.rpc("app/list", json!({"limit":100}));
        }
        let query = self.tools.filter.trim().to_lowercase();
        let matches = |value: &str| query.is_empty() || value.to_lowercase().contains(&query);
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
        let searching = self.chat.waiting("plugin/search");
        if pending || loading || searching {
            ui.spinner();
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
            browser.creator.feedback(ui);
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
        let mut count = 0;
        match tab {
            "skills" => {
                for (enabled, skills) in [(true, &self.chat.skills), (false, &catalog.disabled)] {
                    let filtered = skills.iter().filter(|(name, description, path)| {
                        matches(name) || matches(description) || matches(path)
                    });
                    let n = filtered.clone().count();
                    if n == 0 {
                        continue;
                    }
                    count += n;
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
                            for (name, description, path) in filtered {
                                ui.push_id((path, name), |ui| {
                                    let preview = short(
                                        description.lines().next().unwrap_or(""),
                                        (ui.available_width() / 15.).max(4.) as usize,
                                    );
                                    let title = if preview.is_empty() {
                                        format!("${name}")
                                    } else {
                                        format!("${name}    ·    {preview}")
                                    };
                                    add::card(ui, Art::Star, |ui| {
                                        ui.horizontal_top(|ui| {
                                            if enabled
                                                && !path.is_empty()
                                                && tool(
                                                    ui,
                                                    Icon::Plus,
                                                    tr("加入对话", "Insert into chat"),
                                                )
                                                .clicked()
                                            {
                                                mention = Some(format!("[${name}]({path}) "));
                                            }
                                            ui.vertical(|ui| {
                                                CollapsingHeader::new(RichText::new(title).color(
                                                    if enabled { ink(ui) } else { muted(ui) },
                                                ))
                                                .id_salt("details")
                                                .show(ui, |ui| {
                                                    ui.add(
                                                        Label::new(description)
                                                            .wrap()
                                                            .selectable(true),
                                                    );
                                                    browser.skill.show(ui, path);
                                                    if ui
                                                        .add_enabled(
                                                            !pending && !path.is_empty(),
                                                            crate::widgets::Button::new(
                                                                if enabled {
                                                                    tr("停用技能", "Disable skill")
                                                                } else {
                                                                    tr("启用技能", "Enable skill")
                                                                },
                                                            ),
                                                        )
                                                        .clicked()
                                                    {
                                                        rpc = Some((
                                                            "skills/config/write",
                                                            json!({"path":path,"enabled":!enabled}),
                                                        ));
                                                    }
                                                });
                                            });
                                        });
                                    });
                                });
                            }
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
                if calling {
                    ui.spinner();
                }
                if !catalog.tool_result.is_empty() {
                    ui.collapsing(
                        tr("上次调用或读取结果", "Last tool or resource result"),
                        |ui| {
                            for path in &catalog.tool_media {
                                super::attachments::inline(ui, &mut self.chat.media, path);
                            }
                            ui.add(
                                Label::new(RichText::new(&catalog.tool_result).monospace())
                                    .wrap()
                                    .selectable(true),
                            );
                        },
                    );
                }
                web_link(
                    ui,
                    &catalog.oauth,
                    tr("在浏览器中授权", "Authorize in browser"),
                );
                for server in &catalog.servers {
                    let name = label(&server["name"]);
                    let environment = label(&server["environmentId"]);
                    let tools = server["tools"].as_object();
                    let show_all = matches(name);
                    let visible = tools.into_iter().flatten().filter(|(key, tool)| {
                        show_all || matches(key) || matches(label(&tool["description"]))
                    });
                    let resources =
                        server["resources"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter(|item| {
                                show_all
                                    || matches(label(&item["name"]))
                                    || matches(label(&item["uri"]))
                            });
                    let templates = server["resourceTemplates"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|item| {
                            show_all
                                || matches(label(&item["name"]))
                                || matches(label(&item["uriTemplate"]))
                        });
                    if !show_all
                        && visible.clone().next().is_none()
                        && resources.clone().next().is_none()
                        && templates.clone().next().is_none()
                    {
                        continue;
                    }
                    count += 1;
                    let resources_count = resources.clone().count() + templates.clone().count();
                    let tools_count = visible.clone().count();
                    let status = server["toolsError"].as_str();
                    let header = if crate::i18n::english() {
                        format!(
                            "{name}    ·    {tools_count} tools    ·    {resources_count} resources"
                        )
                    } else {
                        format!(
                            "{name}    ·    {tools_count} 个工具    ·    {resources_count} 个资源"
                        )
                    };
                    let key = (name, environment, !query.is_empty());
                    let auth = match label(&server["authStatus"]) {
                        "notLoggedIn" => tr("未授权", "Sign in required"),
                        "bearerToken" => tr("令牌", "Token"),
                        "oAuth" | "oauth" => "OAuth",
                        _ => "",
                    };
                    let summary = RichText::new(format!("{header}    {environment}    {auth}"))
                        .strong()
                        .color(if status.is_some() {
                            ui.visuals().error_fg_color
                        } else {
                            ink(ui)
                        });
                    ui.add_space(5.);
                    add::card(ui, Art::Network, |ui| {
                        CollapsingHeader::new(summary).id_salt(key)
                        .default_open(!query.is_empty() || status.is_some()).show(ui, |ui| {
                        if server["authStatus"]=="notLoggedIn" && !pending && ui.pixel_button(tr("授权","Authorize")).clicked(){
                            rpc = Some(("mcpServer/oauth/login", json!({"name":name})));
                        }
                    if let Some(error) = status {
                        ui.colored_label(ui.visuals().error_fg_color, error);
                    }
                    let resource_count = resources_count;
                    if resource_count > 0 {
                        CollapsingHeader::new(format!("{} · {resource_count}",tr("资源与模板", "Resources and templates")))
                            .id_salt((key,"resources")).default_open(!query.is_empty()).show(ui,|ui| {
                                for item in resources {
                                    let uri = label(&item["uri"]);
                                    ui.strong(label(&item["name"]));
                                    ui.add(Label::new(uri).wrap());
                                    let can_read = self.chat.loaded && !self.chat.busy && !calling && !uri.is_empty();
                                    if ui.add_enabled(can_read,crate::widgets::Button::new(tr("读取资源", "Read resource"))).clicked() {
                                        let mut params = json!({"server":name,"uri":uri,"threadId":self.chat.active.id});
                                        if !environment.is_empty() {params["environmentId"]=json!(environment);}
                                        rpc = Some(("mcpServer/resource/read",params));
                                        details_anchor.scroll_to_me(Some(Align::Min));
                                    }
                                }
                                for item in templates {
                                    ui.strong(label(&item["name"]));
                                    ui.add(Label::new(label(&item["uriTemplate"])).wrap());
                                }
                            });
                    }
                    CollapsingHeader::new(format!(
                        "{} · {}",
                        tr("工具", "Tools"),
                        tools.map_or(0, |tools| tools.len())
                    ))
                    .id_salt((key, "tools"))
                    .default_open(!query.is_empty())
                    .show(ui, |ui| {
                        for (key, tool) in visible {
                            ui.horizontal_wrapped(|ui|{
                                ui.strong(key);
                                if self.chat.loaded&&!self.chat.busy&&!calling&&ui.pixel_button(tr("查看参数","Inspect arguments")).clicked(){
                                    browser.tool=Some((name.into(),environment.into(),key.clone()));browser.arguments="{}".into();
                                }
                            });
                            ui.add(Label::new(label(&tool["description"])).wrap());
                            if browser.tool.as_ref().is_some_and(|(server,scope,selected)|server==name&&scope==environment&&selected==key){
                                ui.monospace(serde_json::to_string_pretty(&tool["inputSchema"]).unwrap_or_default());
                                ui.add(crate::widgets::TextEdit::multiline(&mut browser.arguments).desired_rows(3).desired_width(f32::INFINITY));
                                ui.label(tr("直接调用可能修改外部数据，使用该服务已授予的权限。","Direct calls use the service’s granted permissions and may change external data."));
                                let args=serde_json::from_str::<serde_json::Map<String,Value>>(&browser.arguments);
                                if let Err(error)=&args {ui.colored_label(ui.visuals().error_fg_color,error.to_string());}
                                ui.horizontal(|ui|{
                                    if ui.pixel_button(tr("取消","Cancel")).clicked(){browser.tool=None;}
                                    if ui.add_enabled(self.chat.loaded&&!self.chat.busy&&args.is_ok(),crate::widgets::Button::new(tr("确认调用","Confirm call"))).clicked(){
                                        let mut params=json!({"server":name,"tool":key,"threadId":self.chat.active.id,"arguments":args.unwrap()});
                                        if let Some(environment)=server["environmentId"].as_str(){params["environmentId"]=json!(environment);}
                                        rpc=Some(("mcpServer/tool/call",params));browser.tool=None;details_anchor.scroll_to_me(Some(Align::Min));
                                    }
                                });
                            }
                        }
                    });
                    });
                    });
                }
            }
            "apps" => {
                for app in &catalog.apps {
                    let name = label(&app["name"]);
                    if !matches(name) {
                        continue;
                    }
                    count += 1;
                    add::card(ui, Art::MintFolder, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            if app["isAccessible"] == true && app["isEnabled"] != false {
                                if tool(ui, Icon::Plus, tr("加入对话", "Insert into chat"))
                                    .clicked()
                                {
                                    mention =
                                        Some(format!("[${name}](app://{}) ", label(&app["id"])));
                                }
                            } else {
                                web_link(ui, label(&app["installUrl"]), tr("连接", "Connect"));
                            }
                            ui.strong(name);
                        });
                        ui.small(label(&app["description"]));
                    });
                }
            }
            "hooks" => {
                for hook in &catalog.hooks {
                    if !matches(label(&hook["eventName"])) && !matches(label(&hook["sourcePath"])) {
                        continue;
                    }
                    count += 1;
                    add::card(ui, Art::Terminal, |ui| {
                        ui.strong(format!(
                            "{} · {}",
                            label(&hook["eventName"]),
                            label(&hook["trustStatus"])
                        ));
                        ui.label(label(&hook["sourcePath"]));
                        ui.small(label(&hook["statusMessage"]));
                    });
                }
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
                let remote = tab == "market"
                    && !query.is_empty()
                    && catalog.search == self.tools.filter.trim();
                let plugins = if remote {
                    &catalog.matches
                } else {
                    &catalog.plugins
                };
                for plugin in plugins {
                    if (tab == "plugins" && !plugin.installed)
                        || !(remote
                            || matches(&plugin.name)
                            || matches(&plugin.description)
                            || matches(&plugin.market))
                    {
                        continue;
                    }
                    count += 1;
                    ui.horizontal_wrapped(|ui| {
                        if plugin.installed
                            && plugin.enabled
                            && tool(ui, Icon::Plus, tr("加入对话", "Insert into chat")).clicked()
                        {
                            mention = Some(format!("[@{}](plugin://{}) ", plugin.name, plugin.id));
                        }
                        if ui
                            .add_enabled(
                                !pending && rpc.is_none(),
                                crate::widgets::Button::new(tr("详情", "Details")),
                            )
                            .clicked()
                        {
                            browser.confirm = Some(plugin.clone());
                            rpc = Some(("plugin/read", plugin.params.clone()));
                            details_anchor.scroll_to_me(Some(Align::Min));
                        }
                        ui.strong(&plugin.name);
                        ui.small(&plugin.market);
                        if plugin.installed {
                            ui.small(if plugin.enabled {
                                tr("已启用", "Enabled")
                            } else {
                                tr("未启用", "Disabled")
                            });
                        } else if !plugin.available {
                            ui.small(tr("不可安装", "Unavailable"));
                        }
                    });
                    if !plugin.description.is_empty() {
                        ui.add(Label::new(RichText::new(&plugin.description).weak()).truncate())
                            .on_hover_text(&plugin.description);
                    }
                    ui.separator();
                }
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
            let (art, message) = if !query.is_empty() {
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
                    if !query.is_empty()
                        && ui.pixel_button(tr("清除搜索", "Clear search")).clicked()
                    {
                        self.tools.filter.clear();
                    } else if tab == "plugins"
                        && query.is_empty()
                        && ui
                            .pixel_button(tr("浏览市场", "Browse marketplace"))
                            .clicked()
                    {
                        browser.tab = "market";
                        browser.confirm = None;
                        browser.source_action = None;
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
