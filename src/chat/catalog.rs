use super::*;

#[derive(Default)]
pub struct Catalog {
    pub plugins: Vec<Plugin>,
    pub mcp_names: Vec<String>,
    pub control_configured: Option<bool>,
    pub control_error: String,
    pub(super) control_write: Option<u64>,
    pub config_version: Option<String>,
    pub layers: Vec<(String, String, bool)>,
    pub sources: Vec<(String, String)>,
    pub search: String,
    pub matches: Vec<Plugin>,
    pub next_cursor: Option<String>,
    pub disabled: Vec<(String, String, String)>,
    pub apps: Vec<Value>,
    pub apps_loaded: bool,
    pub servers: Vec<Value>,
    pub hooks: Vec<Value>,
    pub detail: Value,
    pub oauth: String,
    pub tool_result: String,
    pub tool_media: Vec<String>,
    pub authorizations: Vec<Value>,
    pub warnings: Vec<String>,
}

#[derive(Clone)]
pub struct Plugin {
    pub id: String,
    pub name: String,
    pub market: String,
    pub params: Value,
    pub description: String,
    pub installed: bool,
    pub enabled: bool,
    pub available: bool,
}

impl Plugin {
    pub fn allowed(summary: &Value) -> bool {
        summary["installPolicy"] != "NOT_AVAILABLE"
            && summary["availability"] != "DISABLED_BY_ADMIN"
            && summary["disabledReason"].is_null()
            && summary["mustShowInstallationInterstitial"] != true
    }

    pub fn activation(&self) -> Option<Value> {
        if !self.installed
            || !self.available
            || !self.params["marketplacePath"].is_string()
            || !self.id.contains('@')
            || !self
                .id
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '@'))
        {
            return None;
        }
        Some(
            json!({"keyPath":format!("plugins.{}.enabled",self.id),"value":!self.enabled,"mergeStrategy":"upsert"}),
        )
    }
    fn parse(market: &Value, plugin: &Value) -> Self {
        let mut params = json!({"pluginName":plugin["name"]});
        if let Some(path) = market["path"].as_str().filter(|path| !path.is_empty()) {
            params["marketplacePath"] = json!(path);
        } else {
            params["remoteMarketplaceName"] = market["name"].clone();
        }
        Self {
            id: text(&plugin["id"]),
            name: text(&plugin["name"]),
            market: text(&market["name"]),
            params,
            description: text(&plugin["interface"]["shortDescription"]),
            installed: plugin["installed"] == true,
            enabled: plugin["enabled"] == true,
            available: Self::allowed(plugin),
        }
    }
}

pub fn is_scoped(method: &str) -> bool {
    matches!(
        method,
        "config/read"
            | "configRequirements/read"
            | "plugin/list"
            | "plugin/search"
            | "plugin/installed"
            | "plugin/read"
            | "app/list"
            | "hooks/list"
            | "skills/list"
            | "mcpServerStatus/list"
            | "mcpServer/oauth/login"
    )
}

impl Chat {
    pub fn waiting(&self, name: &str) -> bool {
        self.pending.values().any(|method| *method == name)
    }

    fn cwds(&self) -> Vec<&str> {
        if !std::path::Path::new(&self.active.cwd).is_absolute() {
            Vec::new()
        } else {
            vec![&self.active.cwd]
        }
    }

    pub fn load_skills(&mut self, reload: bool) {
        self.pending.retain(|_, method| *method != "skills/list");
        self.rpc(
            "skills/list",
            json!({"cwds":self.cwds(),"forceReload":reload}),
        );
    }

    pub fn reload_servers(&mut self) {
        self.catalog.servers.clear();
        self.pending
            .retain(|_, method| *method != "mcpServerStatus/list");
        self.server_page(None);
    }

    fn server_page(&mut self, cursor: Option<&str>) {
        let thread = self.loaded.then_some(&self.active.id);
        self.rpc(
            "mcpServerStatus/list",
            json!({"limit":100,"threadId":thread,"cursor":cursor}),
        );
    }

    pub fn read_layers(&mut self) {
        self.pending.retain(|_, method| *method != "config/read");
        self.catalog.control_configured = Some(false);
        self.catalog.control_error.clear();
        self.catalog.layers.clear();
        self.catalog.config_version = None;
        self.catalog.mcp_names.clear();
        self.catalog.sources.clear();
        let cwd = std::path::Path::new(&self.active.cwd)
            .is_absolute()
            .then_some(&self.active.cwd);
        self.rpc("config/read", json!({"includeLayers":true,"cwd":cwd}));
    }

    pub fn search_plugins(&mut self, query: &str, more: bool) {
        if more
            && (self.catalog.search != query
                || self.catalog.next_cursor.is_none()
                || self.waiting("plugin/search"))
        {
            return;
        }
        if !more {
            self.pending.retain(|_, method| *method != "plugin/search");
            self.catalog.matches.clear();
            self.catalog.search = query.into();
            self.catalog.next_cursor = None;
        }
        if !query.is_empty() {
            self.rpc("plugin/search", json!({"cwds":self.cwds(),"searchTerm":query,"limit":50,"cursor":self.catalog.next_cursor}));
        }
    }

    pub fn refresh_catalog(&mut self) {
        self.catalog.warnings.clear();
        self.catalog.plugins.clear();
        self.catalog.search.clear();
        self.catalog.matches.clear();
        self.catalog.next_cursor = None;
        self.catalog.detail = Value::Null;
        self.catalog.apps.clear();
        self.catalog.apps_loaded = false;
        self.pending.retain(|_, method| {
            !is_scoped(method)
                || matches!(*method, "mcpServer/oauth/login" | "configRequirements/read")
        });
        self.read_layers();
        self.load_skills(true);
        self.reload_servers();
        self.rpc("plugin/list", json!({"cwds":self.cwds()}));
        self.rpc("plugin/installed", json!({"cwds":self.cwds()}));
        self.rpc("hooks/list", json!({"cwds":self.cwds()}));
    }

    pub(super) fn catalog_response(&mut self, method: &str, result: &Value) -> bool {
        let data = result["data"].as_array().into_iter().flatten();
        let catalog = &mut self.catalog;
        match method {
            "config/read" => {
                catalog.control_configured = Some(crate::control::configured(result));
                for layer in result["layers"].as_array().into_iter().flatten() {
                    let source = &layer["name"];
                    if let Some(servers) = layer["config"]["mcp_servers"].as_object() {
                        catalog.mcp_names.extend(servers.keys().cloned());
                    }
                    catalog.layers.push((
                        text(&source["type"]),
                        text(&source["file"]),
                        layer["disabledReason"].is_null(),
                    ));
                    if source["type"] == "user" && layer["disabledReason"].is_null() {
                        catalog.config_version = layer["version"].as_str().map(str::to_owned);
                        for (name, entry) in layer["config"]["marketplaces"]
                            .as_object()
                            .into_iter()
                            .flatten()
                        {
                            catalog
                                .sources
                                .push((name.clone(), text(&entry["source_type"])));
                        }
                    }
                }
            }
            "plugin/search" => {
                for hit in data {
                    let market =
                        json!({"name":hit["marketplaceName"],"path":hit["marketplacePath"]});
                    let plugin = Plugin::parse(&market, &hit["plugin"]);
                    if !plugin.id.is_empty()
                        && !catalog.matches.iter().any(|item| item.id == plugin.id)
                    {
                        catalog.matches.push(plugin);
                    }
                }
                catalog.next_cursor = result["nextCursor"]
                    .as_str()
                    .filter(|cursor| !cursor.is_empty())
                    .map(str::to_owned);
            }
            "marketplace/add" | "marketplace/remove" | "marketplace/upgrade" => {
                self.refresh_catalog();
                self.catalog.warnings.extend(
                    result["errors"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|item| text(&item["message"])),
                );
            }
            "skills/list" => {
                self.skills.clear();
                catalog.disabled.clear();
                for group in data {
                    for skill in group["skills"].as_array().into_iter().flatten() {
                        let target = if skill["enabled"] == false {
                            &mut catalog.disabled
                        } else {
                            &mut self.skills
                        };
                        target.push((
                            text(&skill["name"]),
                            text(&skill["description"]),
                            text(&skill["path"]),
                        ));
                    }
                    catalog.warnings.extend(
                        group["errors"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .map(|error| text(&error["message"])),
                    );
                }
            }
            "plugin/list" | "plugin/installed" => {
                if method == "plugin/list" {
                    catalog.plugins.retain(|plugin| plugin.installed);
                }
                for market in result["marketplaces"].as_array().into_iter().flatten() {
                    for item in market["plugins"].as_array().into_iter().flatten() {
                        let mut plugin = Plugin::parse(market, item);
                        if method == "plugin/installed" {
                            plugin.installed = item["installed"] != false;
                        }
                        if let Some(existing) =
                            catalog.plugins.iter_mut().find(|old| old.id == plugin.id)
                        {
                            if plugin.installed {
                                *existing = plugin;
                            }
                        } else {
                            catalog.plugins.push(plugin);
                        }
                    }
                }
                catalog.plugins.sort_by(|left, right| {
                    right
                        .installed
                        .cmp(&left.installed)
                        .then(left.name.cmp(&right.name))
                });
                catalog.warnings.extend(
                    result["marketplaceLoadErrors"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|error| text(&error["message"])),
                );
            }
            "plugin/read" => catalog.detail = result["plugin"].clone(),
            "plugin/install" | "plugin/uninstall" | "config/value/write" => {
                catalog.authorizations = result["appsNeedingAuth"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                self.rpc("config/mcpServer/reload", json!({}));
                self.refresh_catalog();
            }
            "skills/config/write" => self.load_skills(true),
            "hooks/list" => {
                catalog.hooks = data
                    .flat_map(|group| group["hooks"].as_array().into_iter().flatten())
                    .cloned()
                    .collect()
            }
            "mcpServer/oauth/login" => catalog.oauth = text(&result["authorizationUrl"]),
            "mcpServer/tool/call" | "mcpServer/resource/read" => {
                let mut result = result.clone();
                catalog.tool_media.clear();
                crate::media::tool_images(&mut result, &mut catalog.tool_media);
                let mut output = serde_json::to_string_pretty(&result).unwrap_or_default();
                if let Some((boundary, _)) = output.char_indices().nth(65536) {
                    output.truncate(boundary);
                    output.push_str(crate::i18n::text("\n… 输出已截断"));
                }
                catalog.tool_result = output;
                self.busy = !self.turn.is_empty();
            }
            "config/mcpServer/reload" => self.reload_servers(),
            "app/list" | "mcpServerStatus/list" => {
                let (target, name) = if method == "app/list" {
                    (&mut catalog.apps, "app/list")
                } else {
                    (&mut catalog.servers, "mcpServerStatus/list")
                };
                target.extend(data.cloned());
                if let Some(cursor) = result["nextCursor"]
                    .as_str()
                    .filter(|value| !value.is_empty())
                {
                    if name == "mcpServerStatus/list" {
                        self.server_page(Some(cursor));
                    } else {
                        self.rpc(name, json!({"cursor":cursor,"limit":100}));
                    }
                }
            }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plugin_source_and_policy_are_preserved() {
        let item = json!({"name":"docs","id":"docs@one","availability":"DISABLED_BY_ADMIN"});
        let local = Plugin::parse(&json!({"path":"C:/one","name":"one"}), &item);
        assert_eq!(
            local.params,
            json!({"pluginName":"docs","marketplacePath":"C:/one"})
        );
        assert!(!local.available);
        assert!(!Plugin::allowed(
            &json!({"mustShowInstallationInterstitial":true})
        ));
        assert!(!Plugin::allowed(
            &json!({"disabledReason":"plan_not_eligible"})
        ));
        let remote = Plugin::parse(&json!({"name":"two"}), &item);
        assert_eq!(
            remote.params,
            json!({"pluginName":"docs","remoteMarketplaceName":"two"})
        );
    }
}
