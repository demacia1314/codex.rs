use super::*;
use crate::config::{ModelChoice, Speed};
use crate::engine::Access;
use std::path::Path;

#[derive(Default)]
pub struct Tuning {
    pending: Option<u64>,
    dirty: bool,
    pub synced: Option<bool>,
}

impl Chat {
    // Only the interactive desktop opts in. Background routines and temporary
    // side chats must not silently acquire a paid service tier.
    pub fn load_model_choices(&mut self, settings: &Settings) {
        self.choices.clone_from(&settings.reasoning);
        self.fill_model_choice();
    }

    pub fn use_model(&mut self, pool: bool, model: &str) {
        self.pool = pool;
        model.clone_into(&mut self.model);
        self.effort.clear();
        self.tier = None;
        self.fill_model_choice();
    }

    pub(super) fn fill_model_choice(&mut self) {
        let Some(saved) = self
            .choices
            .iter()
            .find(|c| self.pool == c.pool && self.effective_model() == c.model)
        else {
            return;
        };
        if self.effort.is_empty()
            && !saved.effort.is_empty()
            && self.levels().contains(&saved.effort)
        {
            self.effort.clone_from(&saved.effort);
        }
        if !self.pool && self.tier.is_none() {
            self.tier = match saved.speed {
                Some(Speed::Standard) => Some("default"),
                Some(Speed::Fast) => self.offered_tier(false),
                Some(Speed::Ultrafast) => self.offered_tier(true),
                None => None,
            }
            .map(str::to_owned);
        }
    }

    pub fn remember_model_choice(&mut self, settings: &mut Settings) -> bool {
        let model = self.effective_model();
        if model.is_empty() || self.temporary {
            return false;
        }
        let speed = match self.tier.as_deref() {
            _ if self.pool => None,
            Some("default") => Some(Speed::Standard),
            Some(t) if Some(t) == self.offered_tier(false) => Some(Speed::Fast),
            Some(t) if Some(t) == self.offered_tier(true) => Some(Speed::Ultrafast),
            _ => None,
        };
        let choice = ModelChoice {
            pool: self.pool,
            model: model.into(),
            effort: self.effort.clone(),
            speed,
        };
        let choices = &mut settings.reasoning;
        if choices.contains(&choice) {
            return false;
        }
        choices.retain(|c| c.pool != choice.pool || c.model != choice.model);
        choices.insert(0, choice);
        choices.truncate(128);
        self.choices.clone_from(choices);
        true
    }

    pub fn adjustable(&self) -> bool {
        self.loading.is_none()
            && (!self.busy || (!self.turn.is_empty() && !self.active.id.is_empty()))
    }

    pub fn tuning_pending(&self) -> bool {
        self.tuning.pending.is_some()
    }

    // A slider can cross several stops before a reply arrives. Only send the
    // final snapshot after each acknowledgement, with one request per session.
    pub fn adjust_live(&mut self) {
        if !self.busy || !self.adjustable() || !self.ready || self.switching_route() {
            return;
        }
        if self.tuning.pending.is_some() {
            self.tuning.dirty = true;
            return;
        }
        let mut params = json!({"threadId": self.active.id});
        self.apply_turn_settings(&mut params);
        params.as_object_mut().unwrap().remove("cwd");
        params["serviceTier"] = json!(self.tier);
        let model = self.effective_model();
        if !model.is_empty() {
            let effort = if self.effort.is_empty() {
                self.default_efforts
                    .get(model)
                    .map(String::as_str)
                    .unwrap_or_default()
            } else {
                &self.effort
            };
            params["model"] = json!(model);
            params["collaborationMode"] = engine::collaboration(self.plan_mode, model, effort);
        }
        self.rpc("thread/settings/update", params);
        if let Some(method) = self.pending.get_mut(&self.serial) {
            // Normal settings acknowledgements resume a pending submission.
            // This one must never dispatch a second turn or finish this one.
            *method = "thread/live-settings";
            self.tuning.pending = Some(self.serial);
            self.tuning.synced = None;
        }
    }

    pub(super) fn complete_tuning(&mut self, id: u64, packet: &Value) {
        if self.tuning.pending != Some(id) {
            return;
        }
        self.tuning.pending = None;
        if std::mem::take(&mut self.tuning.dirty) {
            self.adjust_live();
        } else {
            let ok = packet["error"].is_null() && packet["result"].is_object();
            self.tuning.synced = Some(ok);
            if !ok {
                self.error = error_message(&packet["error"]);
            }
        }
    }
}

pub(super) fn project_key(cwd: &str) -> Option<String> {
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
        for s in &mut self.background {
            if project_key(&s.active.cwd).as_deref() == Some(key) {
                s.access = Access::ReadOnly;
            }
        }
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
        let mode = if self.temporary && self.active.draft_key.is_empty() {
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
        assert!(chat.entries.is_empty());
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

#[tokio::test]
async fn live_tuning_coalesces_per_session_and_never_resubmits() {
    let (engine, mut wire) = Engine::test_channel();
    let mut chat = Chat::with_engine(engine, &Settings::default());
    chat.ready = true;
    chat.active.id = "a".into();
    chat.busy = true;
    chat.model = "demo".into();
    chat.turn = "one".into();
    chat.access = Access::Workspace;
    chat.tier = Some("priority".into());
    chat.adjust_live();
    let first = wire.try_recv().unwrap();
    assert_eq!(first["method"], "thread/settings/update");
    assert_eq!(first["params"]["serviceTier"], "priority");
    assert_eq!(first["params"]["sandboxPolicy"]["type"], "workspaceWrite");
    chat.plan_mode = true;
    chat.effort = "low".into();
    chat.adjust_live();
    chat.effort = "high".into();
    chat.tier = None;
    chat.adjust_live();
    assert!(wire.try_recv().is_err());
    let ctx = Context::default();
    chat.park();
    chat.active.id = "b".into();
    chat.dispatch_packet(&ctx, json!({"id":first["id"], "result":{}}));
    let last = wire.try_recv().unwrap();
    assert_eq!(last["params"]["threadId"], "a");
    assert_eq!(last["params"]["effort"], "high");
    assert_eq!(last["params"]["collaborationMode"]["mode"], "plan");
    assert!(last["params"]["serviceTier"].is_null());
    chat.dispatch_packet(&ctx, json!({"id":last["id"],"result":{}}));
    assert_eq!(chat.background[0].tuning.synced, Some(true));
    assert_eq!(chat.active.id, "b");
    assert!(wire.try_recv().is_err());
    chat.activate(0);
    chat.adjust_live();
    let id = chat.serial;
    chat.receive_packet(&ctx, json!({"id":id,"error":{"message":"rejected"}}));
    assert_eq!(chat.tuning.synced, Some(false));
    assert!(chat.busy);
    assert_eq!(chat.turn, "one");
}

#[cfg(test)]
#[tokio::test]
async fn choices_survive_restart_and_rebind_only_to_advertised_model_tiers() {
    let mut settings = Settings::default();
    let mut chat = Chat::with_engine(Engine::test_channel().0, &settings);
    let catalog = |tier: &str| json!({"data":[{"model":"demo","isDefault":true,"supportedReasoningEfforts":[{"reasoningEffort":"high"}],"serviceTiers":[{"id":tier,"name":"Fast"}]}]});
    chat.response("model/list", &catalog("old-priority"));
    chat.effort = "high".into();
    chat.tier = Some("old-priority".into());
    assert!(chat.remember_model_choice(&mut settings));
    assert!(!chat.remember_model_choice(&mut settings));
    chat.use_model(true, "demo");
    assert!(chat.effort.is_empty() && chat.tier.is_none());
    chat.effort = "medium".into();
    assert!(chat.remember_model_choice(&mut settings));
    let encoded = serde_json::to_vec(&settings).unwrap();
    let settings: Settings = serde_json::from_slice(&encoded).unwrap();
    assert!(!String::from_utf8(encoded).unwrap().contains("old-priority"));
    let mut chat = Chat::with_engine(Engine::test_channel().0, &settings);
    chat.load_model_choices(&settings);
    assert!(chat.tier.is_none());
    chat.response("model/list", &catalog("new-id"));
    assert_eq!(chat.effort, "high");
    assert_eq!(chat.tier.as_deref(), Some("new-id"));
    chat.use_model(true, "demo");
    assert_eq!(chat.effort, "medium");
    assert!(chat.tier.is_none());
    chat.use_model(false, "demo");
    chat.reset(String::new());
    assert_eq!(chat.effort, "high");
    let mut params = json!({});
    chat.apply_turn_settings(&mut params);
    assert_eq!(params["effort"], "high");
    assert_eq!(params["serviceTier"], "new-id");
    chat.efforts.clear();
    chat.fast_tiers.clear();
    chat.use_model(false, "demo");
    assert!(chat.effort.is_empty() && chat.tier.is_none());
    chat.response("model/list", &catalog("new-id"));
    let mut settings = settings;
    chat.effort.clear();
    chat.tier = Some("default".into());
    assert!(chat.remember_model_choice(&mut settings));
    chat.use_model(true, "demo");
    chat.use_model(false, "demo");
    assert!(chat.effort.is_empty());
    assert_eq!(chat.tier.as_deref(), Some("default"));
}
