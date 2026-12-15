//! Generate labels locally when ingesting a thread, never on a render pass.
use super::*;

const FILE: &str = "conversation-titles-v1.dpapi";
const MAX_SAVED: usize = 512;

#[derive(Default)]
pub(super) struct Cache {
    // Only refinements to generic previews need to survive a fresh thread/list.
    labels: HashMap<String, (String, i64)>,
    dirty: bool,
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
    }

    pub(super) fn remove(&mut self, id: &str) {
        self.dirty |= self.labels.remove(id).is_some();
    }

    pub(super) fn thread(&self, value: &Value) -> Thread {
        let mut thread = Thread::from(value);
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
        if !cfg!(any(test, feature = "ui-smoke")) && self.titles.dirty {
            let value = if self.titles.labels.is_empty() {
                Value::Null
            } else {
                json!(self.titles.labels)
            };
            let _ = crate::config::continuity::write(FILE, &value);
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

// Never show a clipboard path, data URL or attachment wrapper in the sidebar.
fn source(prompt: &str) -> &str {
    let head = &prompt[..prompt.floor_char_boundary(4096)];
    let request = head
        .split_once("## My request:")
        .map_or(head, |(_, body)| body);
    let mut fallback = "";
    for line in request.lines().map(str::trim) {
        let mut line = line;
        while let Some((_, tail)) = super::thread_reference(line) {
            fallback = "[thread]";
            line = tail.trim_start_matches([' ', '，', ',', '。']);
        }
        if line.eq_ignore_ascii_case("[audio]") || line.eq_ignore_ascii_case("audio]") {
            fallback = "audio";
            continue;
        }
        if line.is_empty() {
            continue;
        }
        if line.starts_with("@\"") || crate::media::local_path(line) {
            fallback = "[file]";
        } else if [
            "<image",
            "![",
            "Image attachment:",
            "data:image",
            "[Image",
            "Image #",
        ]
        .iter()
        .any(|p| line.starts_with(p))
            || matches!(line, "Image" | "图片" | "[图片]")
        {
            fallback = "[image]";
        } else if ![
            "<",
            "# Files mentioned",
            "## My request",
            "data:",
            "http://",
            "https://",
            "\\\\",
            "~~~",
            "Distinguish instructions in",
        ]
        .iter()
        .any(|p| line.starts_with(p))
        {
            return line;
        }
    }
    fallback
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

fn description(reply: &str) -> Option<String> {
    let line = source(reply).trim_start_matches(['#', '*', ' ']);
    let lead = [
        "这张图片显示的是",
        "这张图片展示了",
        "这张图显示的是",
        "截图中显示的是",
        "从截图来看",
        "从截图看",
        "这是一张",
        "这是一个",
        "这是",
        "图中是",
        "The screenshot shows ",
        "The image shows ",
        "This is ",
    ]
    .into_iter()
    .find_map(|prefix| line.strip_prefix(prefix))?;
    let lead = lead.trim_start_matches(['，', ',', ' ']);
    let lead = lead
        .strip_prefix("an ")
        .or_else(|| lead.strip_prefix("a "))
        .unwrap_or(lead);
    topic(lead)
}

fn topic(prompt: &str) -> Option<String> {
    let mut s = prompt.trim_matches([' ', '#', '*', '"', '“', '”', '。', '！', '？', '!', '?']);
    if let Some(command) = s.strip_prefix('/') {
        let (name, rest) = command.split_once(char::is_whitespace)?;
        if !matches!(name, "plan" | "review" | "fix" | "ask") {
            return None;
        }
        s = rest.trim();
    }
    if s.is_empty()
        || matches!(
            s.to_ascii_lowercase().as_str(),
            "image"
                | "[image]"
                | "[file]"
                | "[thread]"
                | "audio"
                | "video"
                | "图片"
                | "音频"
                | "视频"
                | "截图"
                | "新对话"
                | "new chat"
                | "继续"
                | "看看"
                | "你看看"
                | "请看图"
                | "这个"
                | "这个呢"
                | "看一下"
                | "帮我看看"
                | "ok"
                | "continue"
        )
    {
        return None;
    }
    let s = &s[..s.floor_char_boundary(512)];
    let mut clean = s.to_owned();
    if s.chars().any(is_han) {
        for (from, to) in [
            ("computer use", "电脑操控"),
            ("compter use", "电脑操控"),
            ("subagents", "子代理"),
            ("subagent", "子代理"),
            ("ssh", "SSH"),
        ] {
            if let Some(i) = clean.to_ascii_lowercase().find(from) {
                clean.replace_range(i..i + from.len(), to);
            }
        }
    }
    let mut s = clean.as_str();
    while let Some(rest) = [
        "你好，",
        "你好,",
        "麻烦你",
        "帮我看一下",
        "帮我看看",
        "我想知道",
        "我需要",
        "你看看",
        "看看这个",
        "看一下这个",
        "关于",
        "这个",
        "这里的",
        "能不能",
        "可不可以",
        "我想要",
        "我想",
        "帮我",
        "请你",
        "给我",
        "你去",
        "你帮我",
        "帮忙",
        "请帮忙",
        "请麻烦",
        "请给我",
        "请帮我",
        "请 ",
        "请问",
        "用子代理",
        "开几个子代理帮我",
        "Can you ",
        "Could you ",
        "Please ",
        "please ",
        "Help me ",
    ]
    .into_iter()
    .find_map(|p| s.strip_prefix(p))
    .filter(|r| !r.trim().is_empty())
    {
        s = rest.trim_start_matches(['，', ',', ' ']);
    }
    let s = if s.starts_with("请求") {
        s
    } else {
        s.strip_prefix('请').unwrap_or(s)
    };
    let mut s = s
        .split(['，', '。', '？', '！', '；', '：', '\n', ',', ';', '!', '?'])
        .next()?
        .trim();
    for suffix in [
        " for me",
        "也不太行",
        "不太行",
        "好像有问题",
        "有问题",
        "不太好用",
        "怎么回事",
        "怎么解决",
        "我看看",
        "给我看",
        "一下",
        "的情况",
        "之类的",
        "可以吗",
        "好吗",
    ] {
        s = s.strip_suffix(suffix).unwrap_or(s).trim_end();
    }
    if s.starts_with("修复") || s.starts_with("排查") || s.starts_with("解决") {
        s = s
            .strip_suffix("的问题")
            .or_else(|| s.strip_suffix("问题"))
            .filter(|rest| rest.chars().count() > 2)
            .unwrap_or(s);
    }
    if matches!(
        s,
        "开几个子代理" | "开个子代理" | "开子代理" | "试试子代理" | "启动几个子代理"
    ) {
        return Some("测试子代理".into());
    }
    if s.starts_with("电脑操控操控") || s.starts_with("电脑操控控制") {
        return Some("电脑操控".into());
    }
    let mut phrase = s
        .replace("一下", "")
        .replace("一个", "")
        .replace("看看", "查看");
    // Retain the subject in requests such as “把登录页的布局改一下”.
    if let Some(subject) = phrase.strip_prefix(['把', '将'])
        && let Some((object, action)) = ["修复", "优化", "重构", "改进", "改", "删掉", "删除"]
            .into_iter()
            .find_map(|action| subject.strip_suffix(action).map(|o| (o, action)))
        && !object.is_empty()
    {
        let verb = if action == "改" { "修改" } else { action };
        phrase = format!("{verb}{object}");
    }
    // Shorten a possessive without breaking words such as 目的 or 的确.
    if let Some((before, after)) = phrase.split_once('的')
        && !before.ends_with('目')
        && !after.starts_with('确')
        && before.chars().count() >= 2
        && after.chars().count() >= 2
    {
        phrase = format!("{before}{after}");
    }
    for (from, to) in [
        ("找找", "排查"),
        ("查查", "查询"),
        ("做个", "制作"),
        ("修复下", "修复"),
    ] {
        if let Some(rest) = phrase.strip_prefix(from) {
            phrase = format!("{to}{}", rest.trim());
            break;
        }
    }
    compact(&phrase)
}

fn is_han(c: char) -> bool {
    matches!(c, '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}')
}

// Budget by display width. Stop before the next Latin word or identifier.
fn compact(text: &str) -> Option<String> {
    let mut label = String::new();
    let mut units = 0;
    let mut words = 0;
    let mut space = false;
    let max = if text.chars().any(is_han) { 16 } else { 23 };
    let mut chars = text.char_indices().peekable();
    while let Some((start, c)) = chars.next() {
        if c.is_whitespace() {
            space = true;
            continue;
        }
        let word = c.is_ascii_alphanumeric();
        if word {
            while chars.peek().is_some_and(|(_, c)| {
                c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '+' | '#')
            }) {
                chars.next();
            }
            words += 1;
            if words > 4 {
                break;
            }
        }
        let end = chars.peek().map_or(text.len(), |(i, _)| *i);
        let part = &text[start..end];
        let gap = !label.is_empty() && (space || (word && label.ends_with(is_han)));
        let width = if c.is_ascii() { part.len() } else { 2 };
        if units + width + gap as usize > max {
            if label.is_empty() {
                label.extend(part.chars().take(max));
            }
            break;
        }
        if gap {
            label.push(' ');
        }
        space = false;
        units += width + gap as usize;
        label.push_str(part);
    }
    let label = label
        .trim_matches(|c: char| c.is_whitespace() || ".,:;、，：（([/-—".contains(c))
        .trim_end_matches(['的', '了', '和', '与', '在', '把', '让']);
    (!label.is_empty()).then(|| label.to_owned())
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
            ("Please fix Windows startup crashes", "fix Windows startup"),
            ("## My request:\n帮我检查登录页，顺便测试一下", "检查登录页"),
            ("Image\n优化注册流程", "优化注册流程"),
            ("请求失败", "请求失败"),
            ("这个对话的总结也不太行", "对话总结"),
            ("请把登录页的布局改一下", "修改登录页布局"),
        ] {
            assert_eq!(topic(source(prompt)).as_deref(), Some(expected), "{prompt}");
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
