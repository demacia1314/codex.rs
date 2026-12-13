use super::*;

#[derive(Default)]
pub struct Catalog {
    pub plugins: Vec<Plugin>,
    pub disabled: Vec<(String, String, String)>,
    pub apps: Vec<Value>,
    pub apps_loaded: bool,
    pub servers: Vec<Value>,
    pub hooks: Vec<Value>,
    pub detail: Value,
    pub oauth: String,
    pub tool_result: String,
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
            available: plugin["installPolicy"] != "NOT_AVAILABLE"
                && plugin["availability"] != "DISABLED_BY_ADMIN"
                && plugin["disabledReason"].is_null(),
        }
    }
}

pub fn is_scoped(method: &str) -> bool {
    matches!(
        method,
        "plugin/list"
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
        if self.active.cwd.is_empty() {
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
        self.rpc("mcpServerStatus/list", json!({"limit":100}));
    }

    pub fn refresh_catalog(&mut self) {
        self.catalog.warnings.clear();
        self.catalog.detail = Value::Null;
        self.catalog.apps.clear();
        self.catalog.apps_loaded = false;
        self.pending
            .retain(|_, method| !is_scoped(method) || *method == "mcpServer/oauth/login");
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
                catalog.plugins.clear();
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
            "mcpServer/tool/call" => {
                catalog.tool_result = serde_json::to_string_pretty(result).unwrap_or_default();
                self.busy = false;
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
                    self.rpc(name, json!({"cursor":cursor,"limit":100}));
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
        let remote = Plugin::parse(&json!({"name":"two"}), &item);
        assert_eq!(
            remote.params,
            json!({"pluginName":"docs","remoteMarketplaceName":"two"})
        );
    }
}
