//! Forking is a history operation. A rewind alone continues the current
//! permission selection, and only after the executor returns the right scope.
use super::*;

pub(crate) struct Branch {
    pub(super) source: String,
    root: Option<String>,
    cwd: String,
    pub(super) before: Option<String>,
    after: Option<String>,
    pub(super) rewind: bool,
    // A turn can produce several transcript rows. Keep a stable boundary
    // across the RPC, even when the visible document has since changed.
    expected: Vec<String>,
    excluded: std::collections::HashSet<String>,
}

impl Branch {
    pub(super) fn valid(&self, target: &Value) -> bool {
        let Some(id) = target["id"].as_str() else {
            return false;
        };
        let Some(directory) = target["cwd"].as_str() else {
            return false;
        };
        let same_root = match &self.root {
            Some(root) => session::project_key(directory).as_ref() == Some(root),
            None => !self.rewind && !directory.is_empty() && directory == self.cwd,
        };
        if !same_root
            || id.is_empty()
            || id == self.source
            || target["ephemeral"] == true
            || !target["forkedFromId"].is_null() && target["forkedFromId"] != self.source
        {
            return false;
        }
        let Some(turns) = target["turns"].as_array() else {
            return false;
        };
        let mut seen = std::collections::HashSet::new();
        let mut next = self.expected.iter().peekable();
        for t in turns {
            let Some(turn) = t["id"].as_str() else {
                return false;
            };
            if turn.is_empty() || !seen.insert(turn) || self.excluded.contains(turn) {
                return false;
            }
            next.next_if(|expected| *expected == turn);
        }
        if next.next().is_some() || turns.is_empty() && self.before.is_none() {
            return false;
        }
        self.after
            .as_ref()
            .is_none_or(|after| turns.last().is_some_and(|t| t["id"] == *after))
    }

    pub(super) fn params(&self, chat: &Chat) -> Value {
        // No operation executes in a new thread until a separate send. Apply
        // the live permission selection at that point, never a stale snapshot.
        let mut params =
            engine::thread_params(&self.cwd, engine::Access::ReadOnly, chat.pool, &chat.model);
        params["threadId"] = json!(self.source);
        if let Some(turn) = &self.before {
            params["beforeTurnId"] = json!(turn);
        }
        params["ephemeral"] = json!(false);
        params["deferGoalContinuation"] = json!(true);
        if !chat.active.provider.is_empty() {
            params["modelProvider"] = json!(chat.active.provider);
        }
        params
    }
}

impl Chat {
    pub(super) fn name_branch(&mut self) {
        let prefix = if crate::i18n::english() {
            "Fork"
        } else {
            "分支"
        };
        let title = self
            .active
            .title
            .trim()
            .trim_start_matches("分支 · ")
            .trim_start_matches("Fork · ");
        let label = if title.is_empty() {
            prefix.to_owned()
        } else {
            format!("{prefix} · {}", title.chars().take(72).collect::<String>())
        };
        let id = self.active.id.clone();
        self.rename_title(&id, &label);
        self.rpc("thread/name/set", json!({"threadId":id,"name":label}));
    }

    pub fn can_branch(&self) -> bool {
        self.can_rewind()
            && !self.link_loading
            && !self.active.cwd.is_empty()
            && !self.managing(&self.active.id)
            && self.entries.iter().any(|e| e.user && !e.turn_id.is_empty())
    }

    pub(super) fn branch_spec(
        &self,
        source: &str,
        after: Option<&str>,
        cut_before: Option<&str>,
    ) -> Option<Branch> {
        if after.is_some() && cut_before.is_some() {
            return None;
        }
        let before = if let Some(turn) = after {
            if !self.can_branch() || turn.is_empty() || source != self.active.id {
                return None;
            }
            let at = self.entries.iter().rposition(|e| e.turn_id == turn)?;
            self.entries[at + 1..]
                .iter()
                .find(|e| !e.turn_id.is_empty())
                .map(|e| e.turn_id.clone())
        } else {
            cut_before.map(str::to_owned)
        };
        if !self.ready
            || source.is_empty()
            || self.busy
            || self.loading.is_some()
            || self.branch.is_some()
            || self.temporary
            || self.managing(source)
            || self.link_loading
        {
            return None;
        }
        let mut expected = Vec::new();
        let mut excluded = std::collections::HashSet::new();
        if let Some(boundary) = &before {
            excluded.insert(boundary.clone());
        }
        if self.active.id == source {
            let mut cut = false;
            for entry in self
                .entries
                .iter()
                .filter(|entry| !entry.turn_id.is_empty())
            {
                cut |= before.as_ref() == Some(&entry.turn_id);
                if cut {
                    excluded.insert(entry.turn_id.clone());
                } else if entry.user && expected.last() != Some(&entry.turn_id) {
                    expected.push(entry.turn_id.clone());
                }
            }
        }
        Some(Branch {
            expected,
            excluded,
            source: source.into(),
            root: session::project_key(&self.active.cwd),
            cwd: self.active.cwd.clone(),
            before,
            after: after.map(str::to_owned),
            // Only begin_branch (an explicit local rewind) may archive
            // a source or retain the live permission selection.
            rewind: false,
        })
    }

    pub fn fork_after(&mut self, turn: &str) -> bool {
        self.begin_branch(&self.active.id.clone(), Some(turn), None)
    }

    pub(super) fn begin_branch(
        &mut self,
        source: &str,
        after: Option<&str>,
        rewind: Option<&str>,
    ) -> bool {
        let Some(mut spec) = self.branch_spec(source, after, rewind) else {
            return false;
        };
        spec.rewind = rewind.is_some();
        let params = spec.params(self);
        self.branch = Some(spec);
        self.error.clear();
        self.busy = true;
        self.since = Instant::now();
        self.rpc("thread/fork", params);
        self.pending.get(&self.serial) == Some(&"thread/fork")
    }

    pub(super) fn accept_branch(&mut self, branch: &Branch, target: &Value) -> bool {
        if !branch.valid(target) {
            return false;
        }
        if !branch.rewind {
            return true;
        }
        let Some(boundary) = branch.before.as_deref() else {
            return false;
        };
        let Some(i) = self
            .entries
            .iter()
            .position(|e| e.user && e.turn_id == boundary)
        else {
            return false;
        };
        if self.active.id != branch.source
            || branch.root != session::project_key(&self.active.cwd)
            || self.entries[..i]
                .iter()
                .any(|e| e.user && e.turn_id != boundary)
                && target["turns"].as_array().is_none_or(Vec::is_empty)
        {
            return false;
        }
        // Merge rather than overwriting text typed during the RPC.
        let entry = &self.entries[i];
        if !entry.body.is_empty() && self.draft != entry.body {
            if !self.draft.is_empty() && !self.draft.ends_with('\n') {
                self.draft.push('\n');
            }
            self.draft.push_str(&entry.body);
        }
        for path in &entry.media {
            if crate::media::local_path(path) && !self.images.contains(path) {
                self.images.push(path.clone());
            }
        }
        self.focus_rewind = true;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine::Access;
    use tokio::sync::mpsc::UnboundedReceiver;

    fn fixture(root: &std::path::Path) -> (Chat, UnboundedReceiver<Value>) {
        let (engine, rx) = Engine::test_channel();
        let mut c = Chat::with_engine(engine, &Settings::default());
        c.active.id = "source".into();
        c.active.cwd = root.display().to_string();
        c.ready = true;
        for turn in ["one", "two", "three"] {
            c.entries.push(Entry {
                user: true,
                turn_id: turn.into(),
                body: format!("{turn} text"),
                ..Default::default()
            });
        }
        c.access = Access::Full;
        (c, rx)
    }
    fn reply(id: &Value, cwd: &str) -> Value {
        json!({"id":id,"result":{"thread":{"id":"branch","cwd":cwd,"turns":[{"id":"one","items":[{"type":"userMessage","content":[{"type":"text","text":"one text"}]}]}]}}})
    }
    #[tokio::test]
    async fn rewind_preserves_current_access_into_the_next_send_without_remembering_it() {
        let dir = tempfile::tempdir().unwrap();
        for (access, kind) in [
            (Access::Full, "dangerFullAccess"),
            (Access::Workspace, "workspaceWrite"),
            (Access::ReadOnly, "readOnly"),
        ] {
            let (mut c, mut rx) = fixture(dir.path());
            let cwd = c.active.cwd.clone();
            c.access = access;
            c.rewind("two");
            let req = rx.try_recv().unwrap();
            assert_eq!(req["params"]["beforeTurnId"], "two");
            c.draft = "while waiting".into();
            c.dispatch_packet(&Context::default(), reply(&req["id"], &cwd));
            assert_eq!(c.active.id, "branch");
            assert_eq!(c.access, access);
            assert_eq!(c.draft, "while waiting\ntwo text");
            assert!(c.remembered.is_empty());
            assert!(std::iter::from_fn(|| rx.try_recv().ok()).all(|p| p["method"] != "turn/start"));
            c.send();
            let start = rx.try_recv().unwrap();
            assert_eq!(start["method"], "turn/start");
            assert_eq!(start["params"]["sandboxPolicy"]["type"], kind);
            assert_eq!(start["params"]["approvalPolicy"], access.approval());
        }
    }
    #[tokio::test]
    async fn rewind_never_reinstates_revoked_access_or_switches_projects() {
        let dir = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        for cross in [true, false] {
            let (mut c, mut rx) = fixture(dir.path());
            let cwd = c.active.cwd.clone();
            c.remember_permission(&mut Settings::default(), true);
            c.rewind("two");
            let req = rx.try_recv().unwrap();
            c.draft = "private".into();
            c.forget_permission(&session::project_key(&cwd).unwrap());
            let path = if cross {
                other.path().display().to_string()
            } else {
                cwd
            };
            c.dispatch_packet(&Context::default(), reply(&req["id"], &path));
            assert_eq!(c.access, Access::ReadOnly);
            if cross {
                assert_eq!(c.active.id, "source");
                assert_eq!(c.draft, "private");
                assert!(!c.error.is_empty());
                assert!(rx.try_recv().is_err());
            } else {
                assert_eq!(c.active.id, "branch");
                assert_eq!(c.draft, "private\ntwo text");
            }
        }
    }
    #[tokio::test]
    async fn fork_is_inclusive_and_never_archives_or_inherits_access() {
        let dir = tempfile::tempdir().unwrap();
        let (mut c, mut rx) = fixture(dir.path());
        let cwd = c.active.cwd.clone();
        c.draft = "source draft".into();
        assert!(!c.fork_after("removed"));
        assert!(c.fork_after("one"));
        assert!(!c.fork_after("two"));
        let req = rx.try_recv().unwrap();
        assert_eq!(req["params"]["threadId"], "source");
        assert_eq!(req["params"]["beforeTurnId"], "two");
        assert_eq!(req["params"]["sandbox"], "read-only");
        c.dispatch_packet(&Context::default(), reply(&req["id"], &cwd));
        assert_eq!(c.active.id, "branch");
        assert_eq!(c.access, Access::ReadOnly);
        assert!(c.draft.is_empty());
        assert_eq!(c.recent_drafts[0].thread, "source");
        assert_eq!(c.recent_drafts[0].text, "source draft");
        assert!(
            !std::iter::from_fn(|| rx.try_recv().ok()).any(|p| p["method"] == "thread/archive")
        );
    }
    #[tokio::test]
    async fn malformed_or_late_branch_replies_cannot_archive_the_source() {
        let dir = tempfile::tempdir().unwrap();
        for (parent, turns) in [
            ("wrong", json!([{"id":"one"}])),
            ("source", json!([{"id":"one"},{"id":"three"}])),
            ("source", json!([{"id":"one"},{"id":"one"}])),
            ("source", json!([{"id":"other"}])),
            ("source", json!([{"id":"one"},{"id":null}])),
            ("source", json!([])),
        ] {
            let (mut c, mut rx) = fixture(dir.path());
            let cwd = c.active.cwd.clone();
            c.draft = "keep".into();
            c.rewind("two");
            let req = rx.try_recv().unwrap();
            let mut packet = reply(&req["id"], &cwd);
            packet["result"]["thread"]["forkedFromId"] = json!(parent);
            packet["result"]["thread"]["turns"] = turns;
            c.dispatch_packet(&Context::default(), packet);
            assert_eq!(c.active.id, "source");
            assert_eq!(c.draft, "keep");
            assert_eq!(c.access, Access::Full);
            assert!(!c.error.is_empty() && !c.busy && !c.focus_rewind);
            assert!(rx.try_recv().is_err());
        }
    }

    #[tokio::test]
    async fn rewind_finishing_in_background_cannot_change_visible_permissions() {
        let dir = tempfile::tempdir().unwrap();
        let (mut c, mut rx) = fixture(dir.path());
        let cwd = c.active.cwd.clone();
        c.rewind("two");
        let req = rx.try_recv().unwrap();
        c.reset(cwd.clone());
        c.active.id = "other".into();
        c.draft = "new".into();
        c.dispatch_packet(&Context::default(), reply(&req["id"], &cwd));
        assert_eq!(c.active.id, "other");
        assert_eq!(c.access, Access::ReadOnly);
        assert_eq!(c.draft, "new");
        assert_eq!(c.background[0].access, Access::Full);
        assert_eq!(c.background[0].draft, "two text");
    }
}
