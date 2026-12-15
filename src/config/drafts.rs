use super::*;
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_COUNT: usize = 32;
const MAX_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone, Serialize, Deserialize)]
pub struct Draft {
    pub key: String,
    pub thread: String,
    pub cwd: String,
    pub updated: i64,
    pub text: String,
    pub images: Vec<String>,
}

impl Draft {
    pub fn new(thread: &str, cwd: &str, text: &str, images: &[String]) -> Self {
        Self {
            key: uuid::Uuid::new_v4().to_string(),
            thread: thread.into(),
            cwd: cwd.into(),
            updated: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs() as i64,
            text: text.into(),
            images: images.to_owned(),
        }
    }
}

pub enum Operation {
    List,
    Save(Draft),
    Remove(String),
}

pub fn run(cwd: &str, action: Operation) -> Result<Vec<Draft>> {
    scoped(cwd, action, &data_dir()?.join("drafts.dpapi"))
}

fn scoped(cwd: &str, action: Operation, legacy: &Path) -> Result<Vec<Draft>> {
    let saving = matches!(action, Operation::Save(_));
    if let Operation::Save(ref draft) = action {
        ensure!(!cwd.is_empty() && draft.cwd == cwd);
    }
    // Keep old encrypted drafts accessible without copying them into a repo.
    // Newly saved drafts are never serialized to the application drive.
    let mut old = if legacy.try_exists()? {
        operate(legacy, Operation::List)?
    } else {
        Vec::new()
    };
    let deleting_old =
        matches!(&action,Operation::Remove(key) if old.iter().any(|row|row.key==*key));
    let action = if deleting_old {
        old = operate(legacy, action)?;
        Operation::List
    } else {
        action
    };
    let mut rows = if cwd.is_empty() {
        Vec::new()
    } else if let Some(path) = crate::media::workspace::drafts(cwd, saving)? {
        operate(&path, action)?
    } else {
        Vec::new()
    };
    rows.append(&mut old);
    Ok(rows)
}

fn operate(path: &Path, action: Operation) -> Result<Vec<Draft>> {
    let _guard = lock_file(path)?;
    let mut drafts: Vec<Draft> = match read_optional(path)? {
        None => Vec::new(),
        Some(bytes) => serde_json::from_slice(&crypt(&bytes, false)?)?,
    };
    match action {
        Operation::List => return Ok(drafts),
        Operation::Save(draft) => {
            drafts.retain(|d| {
                d.thread != draft.thread
                    || d.cwd != draft.cwd
                    || d.text != draft.text
                    || d.images != draft.images
            });
            ensure!(drafts.len() < MAX_COUNT);
            drafts.insert(0, draft);
        }
        Operation::Remove(key) => drafts.retain(|d| d.key != key),
    }
    let data = serde_json::to_vec(&drafts)?;
    ensure!(data.len() <= MAX_BYTES);
    atomic_write(path, &crypt(&data, true)?)?;
    Ok(drafts)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn projects_keep_local_ciphertext_and_can_read_legacy_drafts() -> Result<()> {
        let root = tempfile::tempdir()?;
        let a = root.path().join("a");
        let b = root.path().join("b");
        fs::create_dir(&a)?;
        fs::create_dir(&b)?;
        let legacy = root.path().join("legacy.dpapi");
        let run = |p: &Path, op| scoped(p.to_str().unwrap(), op, &legacy);
        let save = |p: &Path, text: &str| {
            Operation::Save(Draft::new("one", p.to_str().unwrap(), text, &[]))
        };
        assert!(run(&a, Operation::List)?.is_empty());
        assert!(!a.join(".codex.rs").exists());
        run(&a, save(&a, "alpha"))?;
        assert!(a.join(".codex.rs/drafts/drafts.dpapi").is_file() && !legacy.exists());
        assert!(run(&b, Operation::List)?.is_empty());
        assert!(run(&b, save(&a, "wrong")).is_err());
        let old = operate(&legacy, save(&a, "legacy"))?;
        assert_eq!(run(&a, Operation::List)?.len(), 2);
        assert_eq!(run(&b, Operation::List)?[0].text, "legacy");
        assert!(run(&b, Operation::Remove(old[0].key.clone()))?.is_empty());
        assert_eq!(run(&a, Operation::List)?[0].text, "alpha");
        Ok(())
    }
    #[test]
    fn draft_shelf_is_encrypted_bounded_and_never_overwrites_a_damaged_file() -> Result<()> {
        let home = tempfile::tempdir()?;
        let path = home.path().join("drafts.dpapi");
        let draft = Draft::new(
            "thread",
            "project",
            "local-only text",
            &[
                "image.png".into(),
                r"C:\资料\项目 简介.pdf".into(),
                r"D:\voice.wav".into(),
            ],
        );
        for _ in 0..2 {
            assert_eq!(operate(&path, Operation::Save(draft.clone()))?.len(), 1);
        }
        assert!(!fs::read(&path)?.windows(10).any(|s| s == b"local-only"));
        let mut huge = draft.clone();
        huge.text = "x".repeat(MAX_BYTES);
        assert!(operate(&path, Operation::Save(huge)).is_err());
        let loaded = operate(&path, Operation::List)?;
        assert_eq!(loaded[0].text, draft.text);
        assert_eq!(loaded[0].images, draft.images);
        assert!(operate(&path, Operation::Remove(draft.key.clone()))?.is_empty());
        fs::write(&path, b"broken")?;
        assert!(operate(&path, Operation::Save(draft)).is_err());
        assert_eq!(fs::read(&path)?, b"broken");
        Ok(())
    }
}
