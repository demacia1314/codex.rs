use super::*;
use crate::config::provider_archive;
use codex_link::{ProviderJob, ProviderProblem as Problem};

fn identical(a: &Provider, b: &Provider) -> bool {
    a.base.trim_end_matches('/') == b.base.trim_end_matches('/')
        && a.chat_api == b.chat_api
        && a.keys == b.keys
        && a.models == b.models
        && a.weight == b.weight
}

fn combine(saved: &Settings, text: &str, replace: bool) -> Result<(Settings, usize), Problem> {
    let incoming = provider_archive::peer_import(text).map_err(|_| Problem::Invalid)?;
    let mut edit = saved.clone();
    if replace {
        edit.providers.clear();
    }
    let before = edit.providers.len();
    let mut names: HashSet<_> = edit
        .providers
        .iter()
        .map(|p| p.name.to_lowercase())
        .collect();
    for mut p in incoming {
        if !replace
            && edit
                .providers
                .iter()
                .any(|existing| identical(existing, &p))
        {
            continue;
        }
        if replace
            && let Some(existing) = saved
                .providers
                .iter()
                .find(|r| identical(r, &p) && !edit.providers.iter().any(|seen| seen.id == r.id))
        {
            p.id.clone_from(&existing.id);
        }
        let original = p.name.clone();
        let mut suffix = 1;
        while !names.insert(p.name.to_lowercase()) {
            suffix += 1;
            p.name = format!("{original} ({suffix})");
        }
        edit.providers.push(p);
    }
    let count = edit.providers.len() - before;
    if edit.providers.len() > 256 {
        return Err(Problem::Capacity);
    }
    // A pinned provider can disappear during replacement. Never repoint it
    // at an unrelated provider merely because the display name matches.
    if matches!(edit.strategy, Strategy::Pinned(_)) && edit.active().next().is_none() {
        edit.strategy = Strategy::Priority;
        edit.pool = false;
    }
    if edit.active().next().is_none() {
        edit.pool = false;
    }
    saved
        .provider_changes(&edit, None)
        .map(|s| (s, count))
        .map_err(|_| Problem::Invalid)
}

impl App {
    pub(in crate::app) fn exchange_providers(
        &mut self,
        job: &ProviderJob,
    ) -> Result<(String, usize), Problem> {
        let Some(doc) = &job.document else {
            if self.settings.providers.is_empty() {
                return Err(Problem::Empty);
            }
            let text = provider_archive::peer_export(&self.settings.providers)
                .map_err(|_| Problem::Invalid)?;
            return Ok((text, self.settings.providers.len()));
        };
        if self.providers_changed()
            || self.provider_ui.import.is_some()
            || self.provider_ui.transfer_busy()
        {
            return Err(Problem::Unsaved);
        }
        if self.provider_busy() || self.discovery.is_some() {
            return Err(Problem::Busy);
        }
        let (mut next, count) = combine(&self.settings, doc, job.replace)?;
        if count > 0 {
            next.save().map_err(|_| Problem::Storage)?;
            self.provider_ui = Editor::default();
            self.apply_providers(next);
        }
        Ok((String::new(), count))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(name: &str, url: &str, key: &str) -> Provider {
        Provider {
            name: name.into(),
            base: url.into(),
            keys: vec![key.into()],
            models: vec![Mapping::parse("alpha=provider-model")],
            ..Default::default()
        }
    }
    #[test]
    fn append_is_idempotent_and_replace_cannot_retarget_a_pin() {
        let local = sample("Shared", "https://local.example/v1", "test-key-one");
        let old_id = local.id.clone();
        let remote = sample("Shared", "https://new.example/api", "test-key-two");
        let mut saved = Settings::default();
        saved.providers.push(local.clone());
        saved.strategy = Strategy::Pinned(old_id.clone());
        saved.pool = true;
        saved.model = "alpha".into();
        let data = provider_archive::peer_export(std::slice::from_ref(&remote)).unwrap();
        assert!(!data.contains(&remote.id));
        let (appended, count) = combine(&saved, &data, false).ok().unwrap();
        assert_eq!(count, 1);
        assert_eq!(appended.providers.len(), 2);
        assert_eq!(appended.providers[1].keys, remote.keys);
        assert_eq!(appended.providers[1].name, "Shared (2)");
        assert_eq!(appended.providers[0].id, old_id);
        assert!(appended.providers[1].enabled && appended.pool);
        assert_eq!(combine(&appended, &data, false).ok().unwrap().1, 0);
        let (replaced, count) = combine(&saved, &data, true).ok().unwrap();
        assert_eq!(count, 1);
        assert!(replaced.strategy == Strategy::Priority && !replaced.pool);
        assert_eq!(replaced.providers[0].models, remote.models);
        assert_ne!(replaced.providers[0].id, old_id);
        let same = provider_archive::peer_export(&[local]).unwrap();
        assert_eq!(
            combine(&saved, &same, true).ok().unwrap().0.providers[0].id,
            old_id
        );
        for invalid in [
            data.replace("https://", "http://"),
            data.replace("test-key-two", "invalid key"),
            data.replace("version", "credentials"),
        ] {
            assert!(combine(&saved, &invalid, true).is_err());
            assert_eq!(saved.providers[0].id, old_id);
        }
    }
}
