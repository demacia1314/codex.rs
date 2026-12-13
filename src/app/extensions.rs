use super::*;
use crate::chat::Plugin;
use serde_json::{Value, json};

#[derive(Default)]
pub(super) struct Browser {
    pub tab: &'static str,
    confirm: Option<Plugin>,
    tool: Option<(String, String)>,
    arguments: String,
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
        let browser = &mut self.extensions_ui;
        if browser.tab.is_empty() {
            browser.tab = "plugins";
        }
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            for (key, title) in [
                ("plugins", tr("已安装", "Installed")),
                ("market", tr("插件市场", "Marketplace")),
                ("skills", tr("技能", "Skills")),
                ("mcp", "MCP"),
                ("apps", tr("连接器", "Apps")),
                ("hooks", "Hooks"),
            ] {
                if ui
                    .pixel_selectable_label(browser.tab == key, title)
                    .clicked()
                {
                    browser.tab = key;
                    browser.confirm = None;
                }
            }
        });
        let tab = browser.tab;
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
        let mut mention = None;
        let pending = self.chat.waiting("plugin/install")
            || self.chat.waiting("config/value/write")
            || self.chat.waiting("plugin/uninstall")
            || self.chat.waiting("plugin/read")
            || self.chat.waiting("skills/config/write")
            || self.chat.waiting("mcpServer/oauth/login");
        let calling = self.chat.waiting("mcpServer/tool/call");
        let loading = self.chat.waiting(match tab {
            "skills" => "skills/list",
            "mcp" => "mcpServerStatus/list",
            "apps" => "app/list",
            "hooks" => "hooks/list",
            "market" => "plugin/list",
            _ => "plugin/installed",
        });
        if pending || loading {
            ui.spinner();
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
                    for (name, description, path) in skills {
                        if !matches(name) && !matches(description) {
                            continue;
                        }
                        count += 1;
                        ui.horizontal(|ui| {
                            if enabled
                                && tool(ui, Icon::Plus, tr("加入对话", "Insert into chat"))
                                    .clicked()
                            {
                                mention = Some(format!("[${name}]({path}) "));
                            }
                            if ui
                                .add_enabled(
                                    !pending && !path.is_empty(),
                                    crate::widgets::Button::new(if enabled {
                                        tr("停用", "Disable")
                                    } else {
                                        tr("启用", "Enable")
                                    }),
                                )
                                .clicked()
                            {
                                rpc = Some((
                                    "skills/config/write",
                                    json!({"path":path,"enabled":!enabled}),
                                ));
                            }
                            ui.label(name).on_hover_text(path);
                            ui.add(Label::new(RichText::new(description).weak()).truncate())
                                .on_hover_text(description);
                        });
                    }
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
                    ui.collapsing(tr("上次调用结果", "Last tool result"), |ui| {
                        ui.add(
                            Label::new(RichText::new(&catalog.tool_result).monospace())
                                .wrap()
                                .selectable(true),
                        );
                    });
                }
                if ui
                    .pixel_button(tr("重新载入 MCP 配置", "Reload MCP configuration"))
                    .clicked()
                {
                    rpc = Some(("config/mcpServer/reload", json!({})));
                }
                web_link(
                    ui,
                    &catalog.oauth,
                    tr("在浏览器中授权", "Authorize in browser"),
                );
                for server in &catalog.servers {
                    let name = label(&server["name"]);
                    let tools = server["tools"].as_object();
                    let show_all = matches(name);
                    let visible = tools.into_iter().flatten().filter(|(key, tool)| {
                        show_all || matches(key) || matches(label(&tool["description"]))
                    });
                    if !show_all && visible.clone().next().is_none() {
                        continue;
                    }
                    count += 1;
                    ui.horizontal_wrapped(|ui| {
                        ui.label(icon(Icon::Network, 16.0));
                        ui.strong(name);
                        ui.small(label(&server["authStatus"]));
                        if server["authStatus"] == "notLoggedIn"
                            && !pending
                            && ui.pixel_button(tr("授权", "Authorize")).clicked()
                        {
                            rpc = Some(("mcpServer/oauth/login", json!({"name":name})));
                        }
                    });
                    if let Some(error) = server["toolsError"].as_str() {
                        ui.colored_label(ui.visuals().error_fg_color, error);
                    }
                    CollapsingHeader::new(format!(
                        "{} · {}",
                        tr("工具", "Tools"),
                        tools.map_or(0, |tools| tools.len())
                    ))
                    .id_salt((name, count))
                    .default_open(!query.is_empty())
                    .show(ui, |ui| {
                        for (key, tool) in visible {
                            ui.horizontal_wrapped(|ui|{
                                ui.strong(key);
                                if self.chat.loaded&&!self.chat.busy&&!calling&&ui.pixel_button(tr("查看参数","Inspect arguments")).clicked(){
                                    browser.tool=Some((name.into(),key.clone()));browser.arguments="{}".into();
                                }
                            });
                            ui.add(Label::new(label(&tool["description"])).wrap());
                            if browser.tool.as_ref().is_some_and(|(server,selected)|server==name&&selected==key){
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
                    ui.separator();
                }
            }
            "apps" => {
                for app in &catalog.apps {
                    let name = label(&app["name"]);
                    if !matches(name) {
                        continue;
                    }
                    count += 1;
                    ui.horizontal_wrapped(|ui| {
                        if app["isAccessible"] == true && app["isEnabled"] != false {
                            if tool(ui, Icon::Plus, tr("加入对话", "Insert into chat")).clicked()
                            {
                                mention = Some(format!("[${name}](app://{}) ", label(&app["id"])));
                            }
                        } else {
                            web_link(ui, label(&app["installUrl"]), tr("连接", "Connect"));
                        }
                        ui.strong(name);
                    });
                    ui.small(label(&app["description"]));
                    ui.separator();
                }
            }
            "hooks" => {
                for hook in &catalog.hooks {
                    if !matches(label(&hook["eventName"])) && !matches(label(&hook["sourcePath"])) {
                        continue;
                    }
                    count += 1;
                    ui.strong(format!(
                        "{} · {}",
                        label(&hook["eventName"]),
                        label(&hook["trustStatus"])
                    ));
                    ui.label(label(&hook["sourcePath"]));
                    ui.small(label(&hook["statusMessage"]));
                    ui.separator();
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
                    let verified = detail["summary"]["id"] == plugin.id;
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
                            .add_enabled(verified && !pending, crate::widgets::Button::new(caption))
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
                                verified && !pending && (plugin.installed || plugin.available),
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
                for plugin in &catalog.plugins {
                    if (tab == "plugins" && !plugin.installed)
                        || !(matches(&plugin.name)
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
                                !pending,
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
            }
        }
        if count == 0 && !loading {
            ui.weak(tr("没有匹配的项目", "No matching items"));
        }
        if let Some((method, params)) = rpc {
            if method == "mcpServer/tool/call" {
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
            self.chat.draft.push_str(&value);
            self.page = Page::Chat;
            self.focus_draft = true;
        }
    }
}
