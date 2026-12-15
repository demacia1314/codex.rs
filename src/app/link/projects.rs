//! Mobile drafts select a saved desktop project by id. No path in a
//! controller request is ever passed to the filesystem or to Core.
use super::*;

struct Folder<'a> {
    path: &'a str,
    name: &'a str,
    parent: &'a str,
    id: String,
}

pub(super) struct Projects<'a>(Vec<Folder<'a>>);

const LIMIT: usize = 64;

// A folder pin cannot be confused with the legacy parent thread suffix.
pub(super) fn selected(pin: &str) -> Option<&str> {
    pin.strip_prefix("draft-")?
        .split_once('_')?
        .1
        .strip_prefix("p-")
}

impl<'a> Projects<'a> {
    pub(super) fn from(settings: &'a Settings) -> Self {
        let mut seen = std::collections::HashSet::new();
        let items = settings
            .projects
            .iter()
            .map(String::as_str)
            .filter(|s| !s.is_empty() && seen.insert(super::super::shell::folder_key(s)))
            .take(LIMIT)
            .map(|path| {
                let mut parts = path.rsplit(['\\', '/']).filter(|part| !part.is_empty());
                let name = parts.next().unwrap_or(path);
                let parent = parts.next().unwrap_or_default();
                let id = format!("{:x}", Sha256::digest(format!("link-project-v1\0{path}")))[..32]
                    .to_string();
                Folder {
                    path,
                    name,
                    parent,
                    id,
                }
            })
            .collect();
        Self(items)
    }

    pub(super) fn path(&self, id: &str) -> Option<&'a str> {
        self.0.iter().find(|f| f.id == id).map(|f| f.path)
    }

    pub(super) fn current(&self, path: &str) -> V {
        self.0
            .iter()
            .find(|f| f.path == path)
            .map_or(V::Null, |f| json!(f.id))
    }

    // Sent only in the private envelope. Give duplicate folder names a
    // one-component hint. Never send absolute paths or unsaved history roots.
    pub(super) fn advertise(&self, private: &mut V, current: &str) {
        if self.0.is_empty() {
            return;
        }
        let label = |s: &str| {
            s.chars()
                .filter(|ch| !ch.is_control())
                .take(64)
                .collect::<String>()
        };
        let mut counts = std::collections::HashMap::new();
        for f in &self.0 {
            *counts.entry(label(f.name)).or_insert(0usize) += 1;
        }
        let items: Vec<_> = self
            .0
            .iter()
            .map(|f| {
                let name = label(f.name);
                let mut item = json!({"id":f.id,"name":name});
                if counts[&name] > 1 {
                    item["hint"] = json!(label(f.parent));
                }
                item
            })
            .collect();
        private["_projects"] = json!({"items":items,"current":self.current(current)});
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_saved_folders_are_addressable_and_moving_them_does_not_retarget_a_draft() {
        let mut s = Settings {
            projects: vec![
                "C:/private/team/editor".into(),
                "D:/work/editor".into(),
                "d:\\work\\editor\\".into(),
                "E:/test/tools".into(),
            ],
            ..Default::default()
        };
        let mut envelope = V::Null;
        let p = Projects::from(&s);
        p.advertise(&mut envelope, "D:/work/editor");
        let items = &envelope["_projects"]["items"];
        assert_eq!(items.as_array().unwrap().len(), 3);
        assert_eq!(items[0]["hint"], "team");
        assert_eq!(items[1]["hint"], "work");
        assert!(items[2]["hint"].is_null());
        assert!(!items.to_string().contains("private"));
        let key = items[1]["id"].as_str().unwrap();
        assert_eq!(envelope["_projects"]["current"], key);
        assert_eq!(selected(&format!("draft-123_p-{key}")), Some(key));
        assert_eq!(selected("draft-123_parent"), None);
        assert_eq!(selected("abc_p-xxx"), None);
        assert_eq!(p.path("../file"), None);
        s.projects.swap(0, 1);
        assert_eq!(Projects::from(&s).path(key), Some("D:/work/editor"));
        s.projects.retain(|v| !v.starts_with(['d', 'D']));
        assert_eq!(Projects::from(&s).path(key), None);
    }
}
