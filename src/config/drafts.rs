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

pub fn run(action: Operation) -> Result<Vec<Draft>> {
    operate(&data_dir()?.join("drafts.dpapi"), action)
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
