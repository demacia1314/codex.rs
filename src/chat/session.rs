use super::*;
use crate::engine::Access;
use std::path::Path;

fn project_key(cwd: &str) -> Option<String> {
    let path = Path::new(cwd);
    if !path.is_absolute() || !path.is_dir() {
        return None;
    }
    // Resolve junctions and avoid inheriting permissions from a parent folder.
    path.canonicalize()
        .ok()?
        .into_os_string()
        .into_string()
        .ok()
}

impl Chat {
    // Only called for the interactive window. Forks and background jobs
    // start read-only and never opt into the main window's workspace grants.
    pub fn restore_permissions(&mut self, settings: &Settings) {
        self.remembered.clone_from(&settings.workspace_access);
        self.access = self.access_for(&self.active.cwd);
    }

    pub(super) fn access_for(&self, cwd: &str) -> Access {
        if !self.remembered.is_empty()
            && let Some(key) = project_key(cwd)
            && let Some(value) = self.remembered.get(&key)
        {
            return match value.as_str() {
                "danger-full-access" => Access::Full,
                "workspace-write" => Access::Workspace,
                _ => Access::ReadOnly,
            };
        }
        Access::ReadOnly
    }

    pub fn forget_permission(&mut self, key: &str) {
        self.remembered.remove(key);
        if project_key(&self.active.cwd).as_deref() == Some(key) {
            self.access = Access::ReadOnly;
        }
    }

    pub fn remember_permission(&mut self, settings: &mut Settings, remember: bool) -> bool {
        let Some(key) = project_key(&self.active.cwd) else {
            return false;
        };
        let changed = if remember && self.access != Access::ReadOnly {
            let value = self.access.sandbox();
            settings
                .workspace_access
                .insert(key, value.into())
                .as_deref()
                != Some(value)
        } else {
            settings.workspace_access.remove(&key).is_some()
        };
        self.remembered.clone_from(&settings.workspace_access);
        changed
    }

    pub(super) fn apply_turn_settings(&self, params: &mut Value) {
        let mode = if self.temporary {
            Access::ReadOnly
        } else {
            self.access
        };
        params["approvalPolicy"] = json!(mode.approval());
        params["sandboxPolicy"] = json!({"type":match mode {
            Access::ReadOnly => "readOnly",
            Access::Workspace => "workspaceWrite",
            Access::Full => "dangerFullAccess",
        }});
        params["cwd"] = json!(self.active.cwd);
        params["summary"] = json!("auto");
        if !self.model.is_empty() {
            params["model"] = json!(self.model);
        }
        if !self.effort.is_empty() {
            params["effort"] = json!(self.effort);
        }
        if let Some(tier) = &self.tier {
            params["serviceTier"] = json!(tier);
        }
    }

    pub fn offered_tier(&self, ultra: bool) -> Option<&str> {
        if self.pool {
            return None;
        }
        let tiers = if ultra {
            &self.ultra_tiers
        } else {
            &self.fast_tiers
        };
        tiers.get(self.effective_model()).map(String::as_str)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn streaming_summaries_never_render_private_content_or_cross_turns() {
        let home = tempfile::tempdir().unwrap();
        let settings = Settings::default();
        let gateway = Gateway::new(settings.clone()).unwrap();
        let mut chat = Chat::with_engine(
            Engine::launch(Context::default(), gateway, Some(home.path().into())),
            &settings,
        );
        chat.active.id = "parent".into();
        chat.turn = "turn1".into();
        chat.busy = true;
        let event = |method: &str, mut p: Value| {
            p["threadId"] = json!("parent");
            p["turnId"] = json!("turn1");
            p["itemId"] = json!("same");
            json!({"method": method,"params":p})
        };
        chat.notify(event(
            "item/started",
            json!({"item":{"type":"reasoning","id":"same","content":["private"]}}),
        ));
        chat.notify(event(
            "item/reasoning/textDelta",
            json!({"delta":"private"}),
        ));
        assert!(chat.entries[0].body.is_empty());
        chat.notify(event(
            "error",
            json!({"willRetry":true,"error":{"message":"temporarily unavailable"}}),
        ));
        assert!(chat.busy && !chat.retry_status.is_empty() && chat.error.is_empty());
        chat.notify(event(
            "item/reasoning/summaryTextDelta",
            json!({"summaryIndex":0,"delta":"First"}),
        ));
        chat.notify(event(
            "item/reasoning/summaryPartAdded",
            json!({"summaryIndex":1}),
        ));
        chat.notify(event(
            "item/reasoning/summaryTextDelta",
            json!({"summaryIndex":1,"delta":"Second"}),
        ));
        assert_eq!(chat.entries[0].body, "First\n\nSecond");
        assert!(chat.retry_status.is_empty());
        chat.notify(event("item/completed",json!({"item":{"type":"reasoning","id":"same","summary":["Updated"],"content":["private"]}})));
        assert_eq!(chat.entries[0].body, "Updated");
        assert!(chat.entries[0].summary);
        chat.notify(json!({"method":"item/reasoning/summaryTextDelta","params":{"threadId":"parent","turnId":"turn2","itemId":"same","delta":"Other"}}));
        assert_eq!(chat.entries[1].body, "Other");
        chat.notify(event(
            "turn/completed",
            json!({"turn":{"id":"turn1","status":"failed","error":{"message":"upstream ended"}}}),
        ));
        assert!(!chat.busy);
        assert_eq!(chat.error, "upstream ended");
        assert!(chat.entries.last().unwrap().failed);
    }

    #[tokio::test]
    async fn advertised_tiers_are_forwarded_by_id_and_scoped_to_the_route() {
        let home = tempfile::tempdir().unwrap();
        let settings = Settings::default();
        let gateway = Gateway::new(settings.clone()).unwrap();
        let mut chat = Chat::with_engine(
            Engine::launch(Context::default(), gateway, Some(home.path().into())),
            &settings,
        );
        chat.response(
            "model/list",
            &json!({"data":[{
                "isDefault": true, "model":"test-model", "defaultReasoningEffort":"medium",
                "supportedReasoningEfforts":[{"reasoningEffort":"persistent"}],
                "serviceTiers":[{"id":"priority","name":"Fast"},{"id":"special","name":"Ultrafast"}]
            }]}),
        );
        assert_eq!(chat.offered_tier(true), Some("special"));
        assert_eq!(chat.offered_tier(false), Some("priority"));
        chat.tier = chat.offered_tier(true).map(str::to_owned);
        chat.effort = chat.levels()[0].clone();
        let mut params = json!({});
        chat.apply_turn_settings(&mut params);
        assert_eq!(params["effort"], "persistent");
        assert_eq!(params["serviceTier"], "special");
        assert_eq!(params["summary"], "auto");
        chat.pool = true;
        assert!(chat.offered_tier(true).is_none());
        assert!(!chat.levels().iter().any(|level| level == "persistent"));
    }

    #[tokio::test]
    async fn workspace_grants_are_scoped_and_revocable() {
        let dir = tempfile::tempdir().unwrap();
        let child = dir.path().join("other");
        std::fs::create_dir(&child).unwrap();
        let cwd = dir.path().display().to_string();
        let mut settings = Settings::default();
        let gateway = Gateway::new(settings.clone()).unwrap();
        let make = || {
            Chat::with_engine(
                Engine::launch(Context::default(), gateway.clone(), Some(dir.path().into())),
                &Settings::default(),
            )
        };
        let mut chat = make();
        chat.reset(cwd.clone());
        chat.access = Access::Full;
        assert!(chat.remember_permission(&mut settings, true));
        let settings_json = serde_json::to_vec(&settings).unwrap();
        let mut restored = make();
        restored.reset(cwd.clone());
        assert_eq!(restored.access, Access::ReadOnly);
        restored.restore_permissions(&serde_json::from_slice(&settings_json).unwrap());
        assert_eq!(restored.access, Access::Full);
        restored.reset(child.display().to_string());
        assert_eq!(restored.access, Access::ReadOnly);
        restored.reset(cwd.clone());
        assert_eq!(restored.access, Access::Full);
        for (access, kind, approval) in [
            (Access::Full, "dangerFullAccess", "never"),
            (Access::Workspace, "workspaceWrite", "on-request"),
            (Access::ReadOnly, "readOnly", "on-request"),
        ] {
            restored.access = access;
            restored.remember_permission(&mut settings, true);
            let mut params = json!({});
            restored.apply_turn_settings(&mut params);
            assert_eq!(params["sandboxPolicy"]["type"], kind);
            assert_eq!(params["approvalPolicy"], approval);
            assert_eq!(params["cwd"], cwd);
        }
        assert!(settings.workspace_access.is_empty());
        restored.reset(cwd);
        assert_eq!(restored.access, Access::ReadOnly);
    }
}
