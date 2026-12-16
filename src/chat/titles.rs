//! Generate labels locally when ingesting a thread, never on a render pass.
use super::*;
use codex_link::topic::{description, source, topic};

const FILE: &str = "conversation-titles-v1.dpapi";
const FORKS_FILE: &str = "conversation-forks-v1.dpapi";
const MAX_SAVED: usize = 512;
const MAX_FORKS: usize = 2048;

#[derive(Default)]
pub(super) struct Cache {
    // Only refinements to generic previews need to survive a fresh thread/list.
    labels: HashMap<String, (String, i64)>,
    dirty: bool,
    // Persist child -> parent fork lineage across thread/list refreshes and restarts.
    forks: HashMap<String, String>,
    forks_dirty: bool,
}

pub(super) fn unnamed(thread: &Value) -> bool {
    thread["name"].as_str().is_none_or(|s| s.trim().is_empty())
}

impl Cache {
    pub(super) fn load(&mut self) {
        if let Ok(value) = crate::config::continuity::read(FILE)
            && let Ok(labels) = serde_json::from_value::<HashMap<String, (String, i64)>>(value)
            && labels.len() <= MAX_SAVED
        {
            self.labels = labels;
        }
        if let Ok(value) = crate::config::continuity::read(FORKS_FILE)
            && let Ok(forks) = serde_json::from_value::<HashMap<String, String>>(value)
            && forks.len() <= MAX_FORKS
        {
            self.forks = forks
                .into_iter()
                .filter(|(child, parent)| {
                    !child.is_empty() && !parent.is_empty() && child != parent
                })
                .collect();
        }
    }

    pub(super) fn fork_parent(&self, id: &str) -> Option<&str> {
        self.forks.get(id).map(String::as_str)
    }

    pub(super) fn remember_fork(&mut self, child: &str, parent: &str) {
        if child.is_empty() || parent.is_empty() || child == parent {
            return;
        }
        if self.forks.get(child).map(String::as_str) == Some(parent) {
            return;
        }
        // Reject cycles so nested forks always form a clean tree.
        let mut cursor = parent;
        for _ in 0..64 {
            let Some(next) = self.forks.get(cursor).map(String::as_str) else {
                break;
            };
            if next == child {
                return;
            }
            cursor = next;
        }
        if self.forks.len() >= MAX_FORKS
            && !self.forks.contains_key(child)
            && let Some(drop_key) = self.forks.keys().next().cloned()
        {
            self.forks.remove(&drop_key);
        }
        self.forks.insert(child.to_owned(), parent.to_owned());
        self.forks_dirty = true;
    }

    pub(super) fn remove(&mut self, id: &str) {
        self.dirty |= self.labels.remove(id).is_some();
        let grandparent = self.forks.remove(id);
        if grandparent.is_some() {
            self.forks_dirty = true;
        }
        let children: Vec<_> = self
            .forks
            .iter()
            .filter(|(_, parent)| parent.as_str() == id)
            .map(|(child, _)| child.clone())
            .collect();
        for child in children {
            if let Some(gp) = grandparent
                .as_ref()
                .filter(|gp| gp.as_str() != child.as_str())
            {
                self.forks.insert(child, gp.clone());
            } else {
                self.forks.remove(&child);
            }
            self.forks_dirty = true;
        }
    }

    pub(super) fn thread(&self, value: &Value) -> Thread {
        let mut thread = Thread::from(value);
        if thread.forked_from.is_empty()
            && let Some(parent) = self.forks.get(&thread.id)
        {
            thread.forked_from.clone_from(parent);
            thread.strip_fork_prefix();
        }
        let prompt = value["preview"].as_str().unwrap_or_default();
        if unnamed(value) {
            thread.summarize(prompt, &[]);
            if thread.provisional
                && let Some((label, _)) = self.labels.get(&thread.id)
            {
                thread.title.clone_from(label);
                thread.provisional = false;
            }
        } else {
            thread.preview = excerpt(source(prompt));
        }
        thread
    }

    fn remember(&mut self, thread: &Thread) {
        if self.labels.len() >= MAX_SAVED
            && !self.labels.contains_key(&thread.id)
            && let Some((oldest, _)) = self.labels.iter().min_by_key(|(_, (_, time))| *time)
        {
            self.labels.remove(&oldest.clone());
        }
        self.labels.insert(
            thread.id.clone(),
            (thread.title.clone(), chrono::Utc::now().timestamp_millis()),
        );
        self.dirty = true;
    }
}

impl Chat {
    // The existing shutdown task runs off the UI thread.
    pub(crate) fn save_titles(&self) {
        if !cfg!(any(test, feature = "ui-smoke")) {
            if self.titles.dirty {
                let value = if self.titles.labels.is_empty() {
                    Value::Null
                } else {
                    json!(self.titles.labels)
                };
                let _ = crate::config::continuity::write(FILE, &value);
            }
            if self.titles.forks_dirty {
                let value = if self.titles.forks.is_empty() {
                    Value::Null
                } else {
                    json!(self.titles.forks)
                };
                let _ = crate::config::continuity::write(FORKS_FILE, &value);
            }
        }
    }

    fn sync_title(&mut self, id: &str, name: &str) {
        for thread in self
            .history
            .iter_mut()
            .chain(self.background.iter_mut().map(|s| &mut s.active))
            .chain(self.library.hits.iter_mut().map(|h| &mut h.0))
            .chain(std::iter::once(&mut self.active))
            .filter(|t| t.id == id)
        {
            name.clone_into(&mut thread.title);
            thread.provisional = false;
        }
    }

    pub(super) fn rename_title(&mut self, id: &str, name: &str) {
        if !id.is_empty() && !name.trim().is_empty() {
            self.titles.remove(id);
            self.sync_title(id, name);
        }
    }

    fn apply_topic(&mut self, label: String) {
        if self.temporary || self.active.id.is_empty() {
            self.active.title = label;
            self.active.provisional = false;
            return;
        }
        let id = self.active.id.clone();
        self.sync_title(&id, &label);
        self.titles.remember(&self.active);
    }

    pub(super) fn refine_from_submission(&mut self) {
        if self.active.provisional
            && !self.submitted_command
            && let Some(label) = topic(source(&self.submitted))
        {
            self.apply_topic(label);
        }
    }

    pub(super) fn refine_title(&mut self) {
        if !self.active.provisional {
            return;
        }
        // Prefer the user's words. Ignore tool results, reasoning and live deltas.
        let first = self.entries.iter().take(40).filter(|e| !e.failed);
        let label = first
            .clone()
            .filter(|e| e.user)
            .find_map(|e| topic(source(&e.body)))
            .or_else(|| {
                first
                    .clone()
                    .filter(|e| matches!(e.reply, Reply::Final | Reply::Text))
                    .find_map(|e| description(&e.body))
            });
        if let Some(label) = label {
            self.apply_topic(label);
        } else if self.active.preview.is_empty()
            && let Some(entry) = first.filter(|e| e.user).find(|e| !e.media.is_empty())
        {
            self.active.summarize(&entry.body, &entry.media);
        }
    }
}

impl Thread {
    pub(crate) fn summarize(&mut self, prompt: &str, media: &[String]) {
        let prompt = source(prompt);
        self.preview = excerpt(prompt);
        let label = topic(prompt);
        self.provisional = label.is_none();
        self.title = label.unwrap_or_else(|| fallback(prompt, media.first().map(String::as_str)));
    }
}

fn localized(zh: &'static str, en: &'static str) -> &'static str {
    if crate::i18n::english() { en } else { zh }
}

fn excerpt(prompt: &str) -> String {
    if matches!(prompt, "[image]" | "[file]") {
        return String::new();
    }
    prompt.chars().take(140).collect()
}

fn fallback(prompt: &str, media: Option<&str>) -> String {
    let key = prompt
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    match key.as_str() {
        "/model" => localized("切换模型", "Switch model"),
        "/review" => localized("代码审查", "Code review"),
        "/plan" => localized("制定计划", "Make a plan"),
        "/status" => localized("查看状态", "Check status"),
        "/compact" => localized("压缩上下文", "Compact chat"),
        "/resume" => localized("恢复对话", "Resume chat"),
        "/diff" => localized("查看改动", "Review changes"),
        "/skills" => localized("管理技能", "Manage skills"),
        "[thread]" => localized("关联对话", "Linked chat"),
        "audio" | "音频" => localized("音频分析", "Audio review"),
        "video" | "视频" => localized("视频分析", "Video review"),
        _ if media.is_some_and(crate::media::video) => localized("视频分析", "Video review"),
        _ if media.is_some_and(crate::media::audio) => localized("音频分析", "Audio review"),
        _ if media.is_some_and(crate::media::file) || key == "[file]" => {
            localized("文档分析", "File review")
        }
        _ if media.is_some() || matches!(key.as_str(), "image" | "图片" | "截图" | "[image]") => {
            localized("图片分析", "Image review")
        }
        _ => crate::i18n::text("新对话"),
    }
    .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_actions_preserve_subjects_and_word_boundaries() {
        for (prompt, expected) in [
            ("开几个subagent我看看", "测试子代理"),
            ("compter use操控我的电脑", "电脑操控"),
            ("请帮我修复输入法退格问题，检查类似情况", "修复输入法退格"),
            ("用subagent找找ssh mimo的情况", "排查 SSH mimo"),
            (
                "Could you please check the build for me?",
                "check the build",
            ),
            (
                "Please fix Windows startup crashes",
                "fix Windows startup crashes",
            ),
            ("你好，请帮忙给办公室网络添加 VPN", "添加办公室网络 VPN"),
            ("我们给工作站配代理", "配置工作站代理"),
            ("云盘有 cli吗？", "云盘 CLI 支持"),
            (
                "Hi!\nHow to build Rust on Windows?",
                "How to build Rust on Windows",
            ),
            (
                "接管这个对话，排查移动端消息发送延迟。",
                "排查移动端消息发送延迟",
            ),
            ("这个怎么安装", "安装"),
            ("## My request:\n帮我检查登录页，顺便测试一下", "检查登录页"),
            ("Image\n优化注册流程", "优化注册流程"),
            ("请求失败", "请求失败"),
            ("这个对话的总结也不太行", "对话总结"),
            ("请把登录页的布局改一下", "修改登录页布局"),
        ] {
            assert_eq!(topic(source(prompt)).as_deref(), Some(expected), "{prompt}");
        }
        for generic in [
            "hi",
            "接管这个对话",
            "继续这个会话",
            "你好！",
            "token=very_private",
            "codex://threads/4ca6da7c-f6e8-4073-b9a7-fdf965eef742 接管这个对话",
        ] {
            assert_eq!(topic(source(generic)), None, "{generic}");
        }
        let long = "请帮我".to_owned() + &"检查移动端按钮".repeat(2000);
        let mut thread = Thread::default();
        thread.summarize(&long, &[]);
        assert!(thread.title.chars().count() <= 8);
        assert_eq!(thread.preview.chars().count(), 140);
        assert!(thread.preview.contains("请帮我"));
    }

    #[test]
    fn commands_files_and_uncaptioned_images_get_safe_placeholders() {
        for (prompt, expected) in [
            ("/model gpt-5", localized("切换模型", "Switch model")),
            (
                "@\"C:\\private\\draft.pdf\"",
                localized("文档分析", "File review"),
            ),
            (
                "<image name=\"Image #1\" path=\"C:\\secret.png\">",
                localized("图片分析", "Image review"),
            ),
            (
                "data:image/png;base64,SECRETDATA",
                localized("图片分析", "Image review"),
            ),
        ] {
            let t = Cache::default().thread(&json!({"id":"x","preview":prompt}));
            assert_eq!(t.title, expected);
            assert!(t.provisional);
            assert!(
                !t.preview.contains("private")
                    && !t.preview.contains("secret")
                    && !t.preview.contains("SECRETDATA")
            );
        }
    }

    #[tokio::test]
    async fn image_caption_survives_refresh_but_never_replaces_a_rename() {
        let (engine, _wire) = Engine::test_channel();
        let mut chat = Chat::with_engine(engine, &Settings::default());
        let rows =
            json!({"data":[{"id":"img","preview":"Image"},{"id":"other","preview":"Image"}]});
        chat.response("thread/list", &rows);
        chat.active = chat.history[0].clone();
        chat.library.hits.push((chat.active.clone(), String::new()));
        chat.entries.push(Entry {
            reply: Reply::Progress,
            body: "这是一张错误描述".into(),
            ..Default::default()
        });
        chat.refine_title();
        assert!(chat.active.provisional);
        chat.entries.push(Entry {
            reply: Reply::Final,
            body: "这是一个登录页布局，标题偏左。".into(),
            ..Default::default()
        });
        chat.refine_title();
        assert_eq!(chat.active.title, "登录页布局");
        assert_eq!(chat.library.hits[0].0.title, "登录页布局");
        chat.response("thread/list", &rows);
        assert_eq!(chat.history[0].title, "登录页布局");
        assert!(chat.history[1].provisional);
        let name = "研究计划 / 这是我自己取的完整名字";
        chat.notify(
            json!({"method":"thread/name/updated","params":{"threadId":"img","threadName":name}}),
        );
        chat.notify(
            json!({"method":"thread/name/updated","params":{"threadId":"img","threadName":null}}),
        );
        chat.refine_title();
        assert_eq!(chat.active.title, name);
        assert!(chat.titles.labels.is_empty());
        assert_eq!(chat.history[0].title, name);
        assert_eq!(chat.library.hits[0].0.title, name);
        chat.notify(json!({"method":"thread/name/updated","params":{"threadId":"other","threadName":"manual"}}));
        assert_eq!(chat.history[1].title, "manual");
        assert_eq!(chat.active.title, name);
        let t = chat
            .titles
            .thread(&json!({"id":"img","name":name,"preview":"Image"}));
        assert_eq!(t.title, name);
        assert!(!t.provisional);
    }

    #[tokio::test]
    async fn attachment_label_survives_empty_preview_and_delete_clears_the_saved_topic() {
        let (engine, _wire) = Engine::test_channel();
        let mut chat = Chat::with_engine(engine, &Settings::default());
        chat.active.id = "photo".into();
        chat.active.summarize("", &["clip.png".into()]);
        chat.response(
            "thread/list",
            &json!({"data":[{"id":"photo","preview":""}]}),
        );
        assert_eq!(chat.history[0].title, localized("图片分析", "Image review"));
        chat.submitted = "请检查配色".into();
        chat.consume_submission();
        assert_eq!(chat.history[0].title, "检查配色");
        assert!(chat.titles.labels.contains_key("photo"));
        chat.response("thread/delete", &Value::Null);
        assert!(!chat.titles.labels.contains_key("photo"));
    }

    #[tokio::test]
    async fn command_then_question_uses_first_substantive_submission_only() {
        let (engine, _wire) = Engine::test_channel();
        let mut chat = Chat::with_engine(engine, &Settings::default());
        let thread = json!({"id":"one","preview":"/model"});
        chat.active = chat.titles.thread(&thread);
        for input in ["请帮我检查快捷键", "再检查一下语音按钮"] {
            chat.submitted = input.into();
            chat.consume_submission();
        }
        assert_eq!(chat.active.title, "检查快捷键");
        assert_eq!(chat.titles.thread(&thread).title, "检查快捷键");
        chat.temporary = true;
        chat.active = chat.titles.thread(&json!({"id":"two","preview":"Image"}));
        chat.submitted = "修复滚动卡顿".into();
        chat.consume_submission();
        assert_eq!(chat.active.title, "修复滚动卡顿");
        assert!(!chat.titles.labels.contains_key("two"));
    }

    #[tokio::test]
    async fn read_uses_the_user_question_over_a_generic_first_turn() {
        let (engine, _wire) = Engine::test_channel();
        let mut chat = Chat::with_engine(engine, &Settings::default());
        chat.response("thread/read",&json!({"thread":{"id":"a","preview":"Image","turns":[{
            "id":"first","status":"completed","items":[
            {"id":"1","type":"userMessage","content":[{"type":"text","text":"Image"}]},
            {"id":"2","type":"agentMessage","phase":"final_answer","text":"这是一个设置页面。"}]},
            {"id":"second","status":"completed","items":[
            {"id":"3","type":"userMessage","content":[{"type":"text","text":"请修改字体大小"}]}
        ]}]}}));
        assert_eq!(chat.active.title, "修改字体大小");
    }
}
