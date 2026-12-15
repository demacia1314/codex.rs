use super::*;
use std::{
    borrow::Cow,
    collections::{BTreeMap, HashSet},
    sync::atomic::{AtomicU64, Ordering},
};

#[derive(Default)]
pub struct Catalog {
    /// Distinct across documents that can be parked and resumed in this UI.
    pub revision: u64,
    requested: HashSet<&'static str>,
    cursors: HashMap<&'static str, HashSet<String>>,
    warnings_by_request: BTreeMap<&'static str, Vec<String>>,
    // A manual refresh can take many pages. Keep the last complete list on
    // screen while reading, but never carry it over an account/context change.
    refreshing_pages: HashMap<&'static str, Vec<Value>>,
    replacing_plugins: bool,
    skills_again: bool,
    server_thread: Option<String>,
    account: String,
    pub plugins: Vec<Plugin>,
    pub mcp_names: Vec<String>,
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

impl Catalog {
    fn changed(&mut self) {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        self.revision = NEXT.fetch_add(1, Ordering::Relaxed);
    }

    pub(super) fn replace_apps(&mut self, apps: Vec<Value>) {
        self.refreshing_pages.remove("app/list");
        self.cursors.remove("app/list");
        if !self.authorizations.is_empty() {
            let accessible: HashSet<_> = apps
                .iter()
                .filter(|app| app["isAccessible"] == true)
                .filter_map(|app| app["id"].as_str())
                .collect();
            self.authorizations.retain(|needed| {
                !needed["id"]
                    .as_str()
                    .is_some_and(|id| accessible.contains(id))
            });
        }
        self.apps = apps;
        self.changed();
    }

    fn warnings<'a>(&mut self, method: &'static str, errors: impl Iterator<Item = &'a Value>) {
        let group = self.warnings_by_request.entry(method).or_default();
        group.clear();
        group.extend(
            errors
                .filter_map(|item| item["message"].as_str())
                .map(str::to_owned),
        );
        self.warnings.clear();
        self.warnings
            .extend(self.warnings_by_request.values().flatten().cloned());
        self.warnings.sort_unstable();
        self.warnings.dedup();
    }

    // A repeated cursor must never turn an idle panel into an RPC loop.
    fn next<'a>(&mut self, method: &'static str, result: &'a Value) -> Option<&'a str> {
        let cursor = result["nextCursor"].as_str().filter(|s| !s.is_empty())?;
        self.cursors
            .entry(method)
            .or_default()
            .insert(cursor.to_owned())
            .then_some(cursor)
    }

    fn merge_plugins(&mut self, result: &Value, installed: bool) {
        if std::mem::take(&mut self.replacing_plugins) {
            self.plugins.clear();
        }
        // Either request can finish first. Merge once by ID; the installed
        // snapshot wins over marketplace metadata regardless of arrival order.
        let mut ids: HashMap<_, _> = self
            .plugins
            .iter()
            .enumerate()
            .map(|(index, plugin)| (plugin.id.clone(), index))
            .collect();
        for market in result["marketplaces"].as_array().into_iter().flatten() {
            for item in market["plugins"].as_array().into_iter().flatten() {
                let Some(id) = item["id"].as_str().filter(|s| !s.is_empty()) else {
                    continue;
                };
                if let Some(&index) = ids.get(id) {
                    let old = &mut self.plugins[index];
                    if installed || (!old.installed && item["installed"] == true) {
                        *old = Plugin::parse(market, item);
                        if installed {
                            old.installed = item["installed"] != false;
                        }
                    }
                } else {
                    let mut plugin = Plugin::parse(market, item);
                    if installed {
                        plugin.installed = item["installed"] != false;
                    }
                    ids.insert(plugin.id.clone(), self.plugins.len());
                    self.plugins.push(plugin);
                }
            }
        }
        self.plugins.sort_unstable_by(|left, right| {
            right
                .installed
                .cmp(&left.installed)
                .then_with(|| left.name.cmp(&right.name))
                .then_with(|| left.id.cmp(&right.id))
        });
        self.changed();
    }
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
    /// Mark all fixture tabs as loaded so a smoke test never fetches over them.
    #[cfg(feature = "ui-smoke")]
    pub fn finish_catalog_fixture(&mut self) {
        self.ready = true;
        self.pending.clear();
        self.catalog.account.clone_from(&self.account);
        self.catalog.requested.extend([
            "plugin/installed",
            "plugin/list",
            "config/read",
            "skills/list",
            "mcpServerStatus/list",
            "app/list",
            "hooks/list",
        ]);
        self.catalog.apps_loaded = true;
        self.catalog.server_thread = self.loaded.then(|| self.active.id.clone());
        self.catalog.changed();
    }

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
        if self.waiting("skills/list") {
            // Coalesce filesystem notifications, but don't accept a scan that
            // began before the last change as the final answer.
            self.catalog.skills_again |= reload;
            return;
        }
        self.catalog.skills_again = false;
        self.catalog.requested.insert("skills/list");
        self.rpc(
            "skills/list",
            json!({"cwds":self.cwds(),"forceReload":reload}),
        );
    }

    pub(super) fn catalog_failed(&mut self, method: &str) {
        self.catalog.refreshing_pages.remove(method);
        // A tab is marked requested even on failure. Only explicit refreshes
        // or a later change may retry it, never the next paint pass.
        if method == "skills/list" && self.catalog.skills_again {
            self.load_skills(true);
        }
    }

    pub fn reload_servers(&mut self) {
        self.list_servers(false);
    }

    fn list_servers(&mut self, manual: bool) {
        let same_thread =
            self.catalog.server_thread.as_ref() == self.loaded.then_some(&self.active.id);
        self.catalog.server_thread = self.loaded.then(|| self.active.id.clone());
        self.catalog.requested.insert("mcpServerStatus/list");
        self.catalog.cursors.remove("mcpServerStatus/list");
        if manual && same_thread && !self.catalog.servers.is_empty() {
            self.catalog
                .refreshing_pages
                .insert("mcpServerStatus/list", Vec::new());
        } else {
            self.catalog.refreshing_pages.remove("mcpServerStatus/list");
            self.catalog.servers.clear();
            self.catalog.changed();
        }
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
        self.catalog.requested.insert("config/read");
        self.pending.retain(|_, method| *method != "config/read");
        // Keep the last confirmed state during a background configuration refresh.
        self.control.error.clear();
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
        let query = query.trim();
        if self.waiting("plugin/search") && self.catalog.search == query {
            return;
        }
        if more {
            if self.catalog.search != query || self.catalog.next_cursor.is_none() {
                return;
            }
        } else {
            self.pending.retain(|_, method| *method != "plugin/search");
            self.catalog.cursors.remove("plugin/search");
            self.catalog.matches.clear();
            self.catalog.search = query.into();
            self.catalog.next_cursor = None;
            self.catalog.changed();
        }
        if !query.is_empty() {
            self.rpc("plugin/search", json!({"cwds":self.cwds(),"searchTerm":query,"limit":50,"cursor":self.catalog.next_cursor}));
        }
    }

    /// Called on entry and paint. Remember empty lists too, so switching back
    /// to an empty tab or encountering a transport error doesn't start a scan.
    pub fn ensure_catalog(&mut self, tab: &str) {
        if !self.ready {
            return;
        }
        if self.catalog.account != self.account {
            self.catalog.account.clone_from(&self.account);
            self.invalidate_plugins(false);
            self.invalidate_apps();
            self.catalog.refreshing_pages.clear();
            self.pending
                .retain(|_, method| *method != "mcpServerStatus/list");
            self.catalog.servers.clear();
            self.catalog.authorizations.clear();
            self.catalog.oauth.clear();
            self.catalog.requested.remove("mcpServerStatus/list");
        }
        if matches!(tab, "market" | "mcp") && !self.catalog.requested.contains("config/read") {
            self.read_layers();
        }
        let method = match tab {
            "market" => "plugin/list",
            "skills" => "skills/list",
            "hooks" => "hooks/list",
            "mcp" => "mcpServerStatus/list",
            "apps" => "app/list",
            "" | "plugins" => "plugin/installed",
            _ => return,
        };
        if self.catalog.requested.contains(method)
            && !(tab == "mcp"
                && self.catalog.server_thread.as_ref() != self.loaded.then_some(&self.active.id))
        {
            return;
        }
        match method {
            "skills/list" => self.load_skills(false),
            "mcpServerStatus/list" => {
                if !self.waiting("config/mcpServer/reload") {
                    self.reload_servers();
                }
            }
            "app/list" => {
                self.catalog.requested.insert(method);
                self.catalog.apps_loaded = true;
                self.rpc(method, json!({"limit":100}));
            }
            _ => {
                self.catalog.requested.insert(method);
                self.rpc(method, json!({"cwds":self.cwds()}));
            }
        }
    }

    fn invalidate_plugins(&mut self, manual: bool) {
        self.pending.retain(|_, method| {
            !matches!(*method, "plugin/list" | "plugin/installed" | "plugin/read")
        });
        self.catalog.requested.remove("plugin/list");
        self.catalog.requested.remove("plugin/installed");
        self.catalog.replacing_plugins = manual && !self.catalog.plugins.is_empty();
        if !manual {
            self.catalog.plugins.clear();
        }
        self.catalog.detail = Value::Null;
        if !manual || !self.catalog.search.is_empty() || !self.catalog.matches.is_empty() {
            self.search_plugins("", false);
        }
    }

    fn invalidate_apps(&mut self) {
        self.pending.retain(|_, method| *method != "app/list");
        self.catalog.requested.remove("app/list");
        self.catalog.cursors.remove("app/list");
        self.catalog.refreshing_pages.remove("app/list");
        self.catalog.apps.clear();
        self.catalog.apps_loaded = false;
        self.catalog.changed();
    }

    pub fn refresh_catalog(&mut self, tab: &str) {
        if !self.ready {
            return;
        }
        if self.catalog.account != self.account {
            self.ensure_catalog(tab);
            return;
        }
        match tab {
            "skills" if !self.waiting("skills/list") => self.load_skills(true),
            "mcp"
                if !self.waiting("config/mcpServer/reload")
                    && !self.waiting("mcpServerStatus/list") =>
            {
                self.read_layers();
                self.list_servers(true);
            }
            "apps" if !self.waiting("app/list") => {
                self.catalog.requested.remove("app/list");
                self.catalog.cursors.remove("app/list");
                if !self.catalog.apps.is_empty() {
                    self.catalog.refreshing_pages.insert("app/list", Vec::new());
                }
            }
            "hooks" if !self.waiting("hooks/list") => {
                self.catalog.requested.remove("hooks/list");
            }
            "market" if !self.waiting("plugin/list") => {
                self.invalidate_plugins(true);
                self.read_layers();
            }
            "" | "plugins" if !self.waiting("plugin/installed") => self.invalidate_plugins(true),
            _ => return,
        }
        self.ensure_catalog(tab);
    }

    fn after_catalog_write(&mut self, method: &str) {
        let marketplace = method.starts_with("marketplace/");
        let plugins = method != "config/value/write"
            || self.catalog.requested.contains("plugin/list")
            || self.catalog.requested.contains("plugin/installed");
        self.read_layers();
        if plugins {
            self.invalidate_plugins(false);
            self.ensure_catalog("plugins");
            self.ensure_catalog("market");
            self.load_skills(true);
            self.invalidate_apps();
            self.pending.retain(|_, name| *name != "hooks/list");
            self.catalog.hooks.clear();
            self.catalog.requested.remove("hooks/list");
        }
        if !marketplace {
            // Reload once, then list only if the user has opened MCP. Issuing
            // the list before reload completes used to race the new settings.
            self.pending.retain(|_, name| {
                !matches!(*name, "mcpServerStatus/list" | "config/mcpServer/reload")
            });
            self.rpc("config/mcpServer/reload", json!({}));
        }
    }

    pub(super) fn catalog_response(&mut self, method: &str, result: &mut Cow<'_, Value>) -> bool {
        let data = result["data"].as_array().into_iter().flatten();
        let media_project = matches!(method, "mcpServer/tool/call" | "mcpServer/resource/read")
            .then(|| self.media_project().to_owned());
        let catalog = &mut self.catalog;
        match method {
            "config/read" => {
                self.control.configured = Some(crate::control::configured(result));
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
                let mut ids: HashSet<_> =
                    catalog.matches.iter().map(|item| item.id.clone()).collect();
                for hit in data {
                    let Some(id) = hit["plugin"]["id"].as_str().filter(|s| !s.is_empty()) else {
                        continue;
                    };
                    if !ids.insert(id.to_owned()) {
                        continue;
                    }
                    let market =
                        json!({"name":hit["marketplaceName"],"path":hit["marketplacePath"]});
                    catalog.matches.push(Plugin::parse(&market, &hit["plugin"]));
                }
                catalog.next_cursor = catalog.next("plugin/search", result).map(str::to_owned);
                catalog.changed();
            }
            "marketplace/add" | "marketplace/remove" | "marketplace/upgrade" => {
                catalog.warnings(
                    "marketplace",
                    result["errors"].as_array().into_iter().flatten(),
                );
                self.after_catalog_write(method);
            }
            "skills/list" => {
                if catalog.skills_again {
                    self.load_skills(true);
                    return true;
                }
                self.skills.clear();
                catalog.disabled.clear();
                catalog.warnings(
                    "skills/list",
                    data.clone()
                        .flat_map(|group| group["errors"].as_array().into_iter().flatten()),
                );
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
                }
                catalog.changed();
            }
            "plugin/list" | "plugin/installed" => {
                if !result["marketplaces"].is_array() {
                    return true;
                }
                let installed = method == "plugin/installed";
                catalog.merge_plugins(result, installed);
                catalog.warnings(
                    if installed {
                        "plugin/installed"
                    } else {
                        "plugin/list"
                    },
                    result["marketplaceLoadErrors"]
                        .as_array()
                        .into_iter()
                        .flatten(),
                );
            }
            "plugin/read" => {
                catalog.detail = result
                    .to_mut()
                    .get_mut("plugin")
                    .map(Value::take)
                    .unwrap_or_default()
            }
            "plugin/install" | "plugin/uninstall" | "config/value/write" => {
                catalog.authorizations = take_array(result.to_mut(), "appsNeedingAuth");
                self.after_catalog_write(method);
            }
            "skills/config/write" => self.load_skills(true),
            "hooks/list" => {
                catalog.hooks = take_array(result.to_mut(), "data")
                    .into_iter()
                    .flat_map(|mut group| take_array(&mut group, "hooks"))
                    .collect();
                catalog.changed();
            }
            "mcpServer/oauth/login" => catalog.oauth = text(&result["authorizationUrl"]),
            "mcpServer/tool/call" | "mcpServer/resource/read" => {
                catalog.tool_media.clear();
                crate::media::tool_images(
                    result.to_mut(),
                    &mut catalog.tool_media,
                    media_project.as_deref().unwrap_or_default(),
                );
                let mut output = serde_json::to_string_pretty(result.as_ref()).unwrap_or_default();
                if let Some((boundary, _)) = output.char_indices().nth(65536) {
                    output.truncate(boundary);
                    output.push_str(crate::i18n::text("\n… 输出已截断"));
                }
                catalog.tool_result = output;
                self.busy = !self.turn.is_empty();
            }
            "config/mcpServer/reload" => {
                if catalog.requested.contains("mcpServerStatus/list") {
                    self.reload_servers();
                }
            }
            "app/list" | "mcpServerStatus/list" => {
                let name = if method == "app/list" {
                    "app/list"
                } else {
                    "mcpServerStatus/list"
                };
                if !result["data"].is_array() {
                    catalog.refreshing_pages.remove(name);
                    return true;
                }
                let rows = take_array(result.to_mut(), "data");
                let cursor = catalog.next(name, result);
                let target = if name == "app/list" {
                    &mut catalog.apps
                } else {
                    &mut catalog.servers
                };
                if let Some(mut refresh) = catalog.refreshing_pages.remove(name) {
                    if refresh.is_empty() {
                        refresh = rows;
                    } else {
                        refresh.extend(rows);
                    }
                    if cursor.is_some() {
                        catalog.refreshing_pages.insert(name, refresh);
                    } else if result["nextCursor"].as_str().is_none_or(str::is_empty) {
                        *target = refresh;
                        catalog.changed();
                    }
                } else {
                    if target.is_empty() {
                        *target = rows;
                    } else {
                        target.extend(rows);
                    }
                    catalog.changed();
                }
                if let Some(cursor) = cursor {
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

fn take_array(value: &mut Value, field: &str) -> Vec<Value> {
    value
        .get_mut(field)
        .and_then(Value::as_array_mut)
        .map(std::mem::take)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (Chat, tokio::sync::mpsc::UnboundedReceiver<Value>) {
        let (engine, wire) = Engine::test_channel();
        let mut chat = Chat::with_engine(engine, &Settings::default());
        chat.pending.clear();
        chat.ready = true;
        (chat, wire)
    }

    fn reply(chat: &mut Chat, request: &Value, result: Value) {
        chat.receive_packet(
            &Context::default(),
            json!({"id":request["id"],"result":result}),
        );
    }

    #[tokio::test]
    async fn paint_reuses_pending_empty_and_failed_lists_until_refresh() {
        let (mut chat, mut wire) = fixture();
        for _ in 0..50 {
            chat.ensure_catalog("market");
        }
        let config = wire.try_recv().unwrap();
        let list = wire.try_recv().unwrap();
        assert_eq!(config["method"], "config/read");
        assert_eq!(list["method"], "plugin/list");
        reply(&mut chat, &list, json!({"marketplaces":[]}));
        chat.ensure_catalog("skills");
        let skill = wire.try_recv().unwrap();
        assert_eq!(skill["method"], "skills/list");
        assert_eq!(skill["params"]["forceReload"], false);
        chat.receive_packet(
            &Context::default(),
            json!({"id":skill["id"],"error":{"message":"offline"}}),
        );
        for _ in 0..80 {
            chat.ensure_catalog("market");
            chat.ensure_catalog("skills");
        }
        assert!(wire.try_recv().is_err());
        for _ in 0..20 {
            chat.refresh_catalog("skills");
        }
        assert_eq!(wire.try_recv().unwrap()["params"]["forceReload"], true);
        assert!(wire.try_recv().is_err());
    }

    #[tokio::test]
    async fn skill_notifications_merge_without_accepting_a_stale_project_scan() {
        let (mut chat, mut wire) = fixture();
        chat.load_skills(false);
        let first = wire.try_recv().unwrap();
        for _ in 0..32 {
            chat.load_skills(true);
        }
        assert!(wire.try_recv().is_err());
        let stale = json!({"data":[{"skills":[{"name":"stale"}]}]});
        reply(&mut chat, &first, stale.clone());
        assert!(chat.skills.is_empty());
        let next = wire.try_recv().unwrap();
        assert_eq!(next["params"]["forceReload"], true);
        assert!(wire.try_recv().is_err());
        chat.reset(r"C:\second".into());
        let current = wire.try_recv().unwrap();
        reply(
            &mut chat,
            &current,
            json!({"data":[{"skills":[{"name":"current"}]}]}),
        );
        reply(&mut chat, &next, stale);
        assert_eq!(chat.skills[0].0, "current");
    }

    #[tokio::test]
    async fn manual_refresh_keeps_complete_pages_until_replacement_and_discards_stale_data() {
        for (tab, method) in [("apps", "app/list"), ("mcp", "mcpServerStatus/list")] {
            let (mut chat, mut wire) = fixture();
            let request = |wire: &mut tokio::sync::mpsc::UnboundedReceiver<Value>| {
                std::iter::from_fn(|| wire.try_recv().ok())
                    .find(|v| v["method"] == method)
                    .unwrap()
            };
            let rows = |c: &Chat| {
                if tab == "apps" {
                    c.catalog.apps.clone()
                } else {
                    c.catalog.servers.clone()
                }
            };
            let old = json!({"id":"old","name":"Old"});
            chat.ensure_catalog(tab);
            reply(&mut chat, &request(&mut wire), json!({"data":[old]}));
            for _ in 0..30 {
                chat.refresh_catalog(tab);
            }
            let first = request(&mut wire);
            assert!(wire.try_recv().is_err());
            assert_eq!(rows(&chat), std::slice::from_ref(&old));
            let rev = chat.catalog.revision;
            reply(
                &mut chat,
                &first,
                json!({"data":[{"id":"new"}],"nextCursor":"2"}),
            );
            assert_eq!(chat.catalog.revision, rev);
            assert_eq!(rows(&chat), std::slice::from_ref(&old));
            let second = request(&mut wire);
            chat.receive_packet(
                &Context::default(),
                json!({"id":second["id"],"error":{"message":"offline"}}),
            );
            assert_eq!(rows(&chat), [old]);
            assert!(chat.catalog.refreshing_pages.is_empty());
            chat.refresh_catalog(tab);
            reply(
                &mut chat,
                &request(&mut wire),
                json!({"data":[{"id":"one"}],"nextCursor":"2"}),
            );
            reply(
                &mut chat,
                &request(&mut wire),
                json!({"data":[{"id":"two"}]}),
            );
            assert_eq!(rows(&chat), [json!({"id":"one"}), json!({"id":"two"})]);
            chat.refresh_catalog(tab);
            let stale = request(&mut wire);
            chat.account = "another".into();
            chat.ensure_catalog(tab);
            reply(&mut chat, &stale, json!({"data":[{"id":"stale"}]}));
            assert!(rows(&chat).is_empty() && chat.catalog.refreshing_pages.is_empty());
        }
    }

    #[tokio::test]
    async fn plugin_refresh_replaces_the_old_catalog_without_a_blank_frame() {
        let (mut chat, mut wire) = fixture();
        let batch = |id: &str| json!({"marketplaces":[{"name":"demo","plugins":[{"id":id,"name":id,"installed":true}]}]});
        chat.ensure_catalog("plugins");
        reply(&mut chat, &wire.try_recv().unwrap(), batch("first"));
        for _ in 0..10 {
            chat.refresh_catalog("plugins");
        }
        let fresh = wire.try_recv().unwrap();
        assert!(wire.try_recv().is_err());
        assert_eq!(chat.catalog.plugins[0].id, "first");
        reply(&mut chat, &fresh, batch("second"));
        assert_eq!(chat.catalog.plugins.len(), 1);
        assert_eq!(chat.catalog.plugins[0].id, "second");
        chat.refresh_catalog("plugins");
        let lost = wire.try_recv().unwrap();
        chat.receive_packet(
            &Context::default(),
            json!({"id":lost["id"],"error":{"message":"offline"}}),
        );
        assert_eq!(chat.catalog.plugins[0].id, "second");
        chat.refresh_catalog("plugins");
        reply(
            &mut chat,
            &wire.try_recv().unwrap(),
            json!({"marketplaces":[]}),
        );
        assert!(chat.catalog.plugins.is_empty());
    }

    #[tokio::test]
    async fn app_push_supersedes_pending_page_and_same_length_results_change_revision() {
        let (mut chat, mut wire) = fixture();
        chat.ensure_catalog("apps");
        let first = wire.try_recv().unwrap();
        let mut packet =
            json!({"id":first["id"],"result":{"data":[{"id":"one"}],"nextCursor":"next"}});
        let ptr = packet["result"]["data"].as_array().unwrap().as_ptr();
        chat.receive_packet(&Context::default(), std::mem::take(&mut packet));
        assert_eq!(
            ptr,
            chat.catalog.apps.as_ptr(),
            "the live path must move large lists"
        );
        let page = wire.try_recv().unwrap();
        let revision = chat.catalog.revision;
        chat.notify(json!({"method":"app/list/updated","params":{"data":[{"id":"current"}]}}));
        reply(&mut chat, &page, json!({"data":[{"id":"stale"}]}));
        assert_eq!(chat.catalog.apps, [json!({"id":"current"})]);
        assert_ne!(revision, chat.catalog.revision);
        chat.account = "other".into();
        chat.ensure_catalog("apps");
        assert!(chat.catalog.apps.is_empty());
        assert_eq!(wire.try_recv().unwrap()["method"], "app/list");
    }

    #[tokio::test]
    async fn mcp_waits_for_reload_and_stops_on_a_repeated_cursor() {
        let (mut chat, mut wire) = fixture();
        chat.ensure_catalog("mcp");
        assert_eq!(wire.try_recv().unwrap()["method"], "config/read");
        let stale = wire.try_recv().unwrap();
        chat.response("config/value/write", &json!({}));
        assert_eq!(wire.try_recv().unwrap()["method"], "config/read");
        let reload = wire.try_recv().unwrap();
        assert_eq!(reload["method"], "config/mcpServer/reload");
        chat.ensure_catalog("mcp");
        reply(&mut chat, &stale, json!({"data":[{"name":"stale"}]}));
        assert!(wire.try_recv().is_err());
        reply(&mut chat, &reload, json!({}));
        for name in ["one", "two"] {
            let request = wire.try_recv().unwrap();
            assert_eq!(request["method"], "mcpServerStatus/list");
            reply(
                &mut chat,
                &request,
                json!({"data":[{"name":name}],"nextCursor":"repeat"}),
            );
        }
        assert!(wire.try_recv().is_err());
        assert_eq!(chat.catalog.servers.len(), 2);
        chat.loaded = true;
        chat.active.id = "thread".into();
        chat.ensure_catalog("mcp");
        assert_eq!(wire.try_recv().unwrap()["params"]["threadId"], "thread");
    }

    #[test]
    fn marketplace_merge_is_order_independent_and_preserves_installed_state() {
        let plugins: Vec<_> = (0..1500)
            .map(|i| json!({"id":format!("p{i}@x"),"name":format!("p{i}")}))
            .collect();
        let all = json!({"marketplaces":[{"name":"x","plugins":plugins}]});
        let installed = json!({"marketplaces":[{"name":"x","plugins":[{"id":"p14@x","name":"p14","enabled":true}]}]});
        for first in [true, false] {
            let mut catalog = Catalog::default();
            for local in [first, !first] {
                catalog.merge_plugins(if local { &installed } else { &all }, local);
            }
            assert_eq!(catalog.plugins.len(), 1500);
            assert_eq!(catalog.plugins[0].id, "p14@x");
            assert!(catalog.plugins[0].installed && catalog.plugins[0].enabled);
        }
    }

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
