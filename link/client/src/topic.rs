//! Bounded, offline title extraction shared by desktop and Android. No title
//! request, clipboard data, model prompt or response is sent to another service.
/// Only a complete, canonical local thread URI is a reference. Do not
/// consume adjacent prose or treat other Codex routes as file names.
pub fn thread_reference(text: &str) -> Option<(&str, &str)> {
    const PREFIX: &str = "codex://threads/";
    let uri = if text.starts_with('[') {
        let (_, link) = text.split_once("](")?;
        link
    } else {
        text
    };
    let rest = uri.strip_prefix(PREFIX)?;
    let id = rest.get(..36)?;
    uuid::Uuid::parse_str(id).ok()?;
    let mut tail = &rest[36..];
    if text.starts_with('[') {
        tail = tail.strip_prefix(')')?;
    } else if tail.starts_with(|c: char| c.is_ascii_alphanumeric() || "-_/?#".contains(c)) {
        return None;
    }
    Some((id, tail))
}

// Never show a clipboard path, data URL or attachment wrapper in the sidebar.
pub fn source(prompt: &str) -> &str {
    let head = &prompt[..prompt.floor_char_boundary(4096)];
    let request = head
        .split_once("## My request:")
        .map_or(head, |(_, body)| body);
    let mut fallback = "";
    for line in request.lines().map(str::trim) {
        let mut line = line;
        while let Some((_, tail)) = thread_reference(line) {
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
        if line.starts_with("@\"")
            || (line.as_bytes().get(1) == Some(&b':')
                && matches!(line.as_bytes().get(2), Some(b'/' | b'\\')))
        {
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
            if generic(line) {
                if fallback.is_empty() {
                    fallback = line;
                }
                continue;
            }
            if sensitive(line) {
                if let Some(prefix) = line
                    .split_whitespace()
                    .next()
                    .filter(|v| v.len() >= 6 && !sensitive(v))
                {
                    return prefix;
                }
                continue;
            }
            return line;
        }
    }
    fallback
}

pub fn description(reply: &str) -> Option<String> {
    let raw = source(reply);
    let line = raw.trim_start_matches(['#', '*', ' ']);
    if raw.starts_with('#')
        && line.chars().count() <= 36
        && !matches!(
            line,
            "结论" | "原因" | "总结" | "结果" | "回答" | "Summary" | "Solution" | "Answer"
        )
    {
        return topic(line);
    }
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
        "主要原因是",
        "问题出在",
        "问题是",
        "根因是",
        "已解决",
        "已经修复了",
        "已修复了",
        "已完成了",
        "The issue is ",
        "The root cause is ",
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

fn generic(text: &str) -> bool {
    let s = text.trim_matches([
        ' ', '.', '。', '！', '，', ',', '、', '：', '!', '?', '？', '～', '~', '…',
    ]);
    if s.is_empty() {
        return true;
    }
    if s.len() > 96 {
        return false;
    }
    let lower = s.to_ascii_lowercase();
    let value = lower.trim_matches([' ', '#', '*', '"', '“', '”']);
    matches!(
        value,
        "hi" | "hey"
            | "hello"
            | "hi there"
            | "hello there"
            | "hello world"
            | "good morning"
            | "ok"
            | "yes"
            | "thank you"
            | "thanks"
            | "你好"
            | "您好"
            | "哈喽"
            | "嗨"
            | "在吗"
            | "你好呀"
            | "你好啊"
            | "你好你好"
            | "早上好"
            | "晚上好"
            | "谢谢"
            | "好的"
            | "好"
            | "好吧"
            | "行"
            | "可以"
            | "嗯"
            | "继续"
            | "继续吧"
            | "接着"
            | "再试试"
            | "再来"
            | "继续做"
            | "继续工作"
            | "继续上次"
            | "继续上次的工作"
            | "你在吗"
            | "能看到吗"
            | "测试一下"
            | "来"
            | "看看"
            | "看图"
            | "看下"
            | "这是啥"
            | "这个呢"
            | "什么意思"
            | "怎么办"
            | "为什么"
            | "怎么回事"
            | "问题"
            | "你看看"
            | "有个问题"
            | "我有个问题"
            | "我想问一下"
            | "帮我个忙"
            | "帮我"
            | "请帮我"
            | "麻烦你"
            | "我想问"
            | "请问"
            | "帮我看下"
            | "这是什么"
            | "你看一下"
            | "帮我看看"
            | "帮我看一下"
            | "看一下"
            | "新对话"
            | "new chat"
            | "continue"
            | "take over this chat"
            | "continue this thread"
            | "continue this chat"
            | "image"
            | "[image]"
            | "[file]"
            | "[thread]"
            | "audio"
            | "video"
            | "图片"
            | "音频"
            | "视频"
            | "截图"
            | "请看图"
            | "这个"
    ) || (["接管", "接手", "接着", "继续", "恢复"]
        .iter()
        .any(|p| value.starts_with(p))
        && ["会话", "对话", "session", "聊天", "线程", "上下文", "工作"]
            .iter()
            .any(|p| value.ends_with(p))
        && value.chars().count() <= 10)
}

fn sensitive(value: &str) -> bool {
    value.contains("://")
        || value.contains("data:")
        || value.contains("@\"")
        || value.contains(":\\")
        || value.contains("\\\\")
        || value.contains("-----BEGIN")
        || value.split_whitespace().any(|v| {
            v.starts_with("sk-") && v.len() > 16
                || v.starts_with("ghp_")
                || v.starts_with("eyJ") && v.len() > 32
        })
        || value.contains('=')
            && ["token", "password", "secret", "key="]
                .iter()
                .any(|word| value.to_ascii_lowercase().contains(word))
}

/// Score complete clauses, not a fixed-width slice of the opening greeting.
/// A concrete subject outweighs a setup clause. Later instructions don't
/// displace an equally useful opening topic.
pub fn topic(line: &str) -> Option<String> {
    let line = &line[..line.floor_char_boundary(768)];
    let mut winner = None;
    let mut best = 0;
    for (i, part) in line
        .split(['，', '。', '？', '！', '；', '：', '\n', ',', ';', '!', '?'])
        .take(12)
        .enumerate()
    {
        let part = part.trim();
        if generic(part) || sensitive(part) {
            continue;
        }
        let Some(candidate) = clause(part) else {
            continue;
        };
        if generic(&candidate) || !candidate.chars().any(char::is_alphanumeric) {
            continue;
        }
        let n = candidate.chars().count();
        let task = [
            "修复", "解决", "排查", "优化", "配置", "安装", "部署", "检查", "重构", "导入", "导出",
            "更新", "实现", "恢复", "修改", "改进", "创建", "添加", "查询", "删除", "分析", "查找",
            "对比", "整理", "编写", "设计", "生成", "调试", "调整", "支持", "接入", "迁移", "开发",
            "适配", "无法", "失败", "报错", "崩溃", "卡顿", "闪退", "超时", "丢失", "异常",
        ]
        .iter()
        .any(|p| candidate.contains(p));
        let vague = [
            "比如",
            "还有",
            "另外",
            "顺便",
            "然后",
            "大概",
            "例如",
            "最好",
            "要求",
            "我这边",
            "现在",
            "这边",
            "有点",
            "一定要",
            "非常",
            "你先",
            "你再",
        ]
        .iter()
        .any(|p| part.starts_with(p));
        let score = 22 + if task { 8 } else { 0 } + if (4..=24).contains(&n) { 4 } else { 0 }
            - if vague { 12 } else { 0 }
            - if n <= 2 { 8 } else { 0 }
            - i.min(8) as i32 * 2;
        if score > best {
            best = score;
            winner = Some(candidate);
        }
    }
    winner
}

// Reorder a small set of common requests without trying to paraphrase
// arbitrary quoted prose. Keep the user's identifiers and product names.
fn intent(input: &str) -> String {
    let mut phrase = input.trim().to_owned();
    if let Some(body) = phrase
        .strip_prefix("给")
        .or_else(|| phrase.strip_prefix("为"))
    {
        for (action, verb) in [
            ("配置", "配置"),
            ("安装", "安装"),
            ("添加", "添加"),
            ("搭建", "搭建"),
            ("设置", "设置"),
            ("加个", "添加"),
            ("加上", "添加"),
            ("加", "添加"),
            ("配", "配置"),
            ("装", "安装"),
        ] {
            if let Some((what, object)) = body.split_once(action)
                && !what.trim().is_empty()
                && !object.trim().is_empty()
            {
                return format!("{verb}{}{}", what.trim(), object.trim());
            }
        }
    }
    if let Some(question) = phrase
        .strip_suffix('吗')
        .or_else(|| phrase.strip_suffix('么'))
    {
        for divider in [
            "是否支持",
            "能不能用",
            "可以用",
            "支持",
            "能用",
            "有没有",
            "有",
        ] {
            if let Some((product, feature)) = question.split_once(divider)
                && !product.trim().is_empty()
                && !feature.trim().is_empty()
            {
                return format!("{} {} 支持", product.trim(), feature.trim());
            }
        }
        phrase = question.trim_end().to_owned();
    }
    for (from, to) in [
        ("为什么会", "排查"),
        ("为什么", "排查"),
        ("为啥", "排查"),
        ("如何", ""),
        ("怎么才能", ""),
        ("怎么", ""),
        ("能否", ""),
        ("是否可以", ""),
        ("找一下", "查找"),
        ("找出", "查找"),
        ("找到", "查找"),
        ("帮忙", ""),
        ("看看", "查看"),
        ("做个", "制作"),
        ("做一个", "制作"),
        ("有没有", "查询"),
    ] {
        if let Some(rest) = phrase.strip_prefix(from).filter(|r| !r.trim().is_empty()) {
            return format!("{to}{}", rest.trim());
        }
    }
    if let Some((entity, action)) = phrase.split_once("怎么")
        && !entity.is_empty()
        && !action.is_empty()
        && [
            "安装", "更新", "使用", "配置", "设置", "修改", "部署", "登录", "关闭", "打开", "恢复",
            "导入", "导出",
        ]
        .contains(&action)
    {
        return format!("{action}{entity}");
    }
    phrase
}

fn clause(prompt: &str) -> Option<String> {
    let mut s = prompt.trim_matches([' ', '#', '*', '"', '“', '”', '。', '！', '？', '!', '?']);
    if let Some(command) = s.strip_prefix('/') {
        let (name, rest) = command.split_once(char::is_whitespace)?;
        if !matches!(name, "plan" | "review" | "fix" | "ask") {
            return None;
        }
        s = rest.trim();
    }
    if generic(s) {
        return None;
    }
    let s = &s[..s.floor_char_boundary(512)];
    let mut clean = s.to_owned();
    if s.chars().any(is_han) {
        let lower = clean.to_ascii_lowercase();
        for (from, to) in [
            ("computer use", "电脑操控"),
            ("compter use", "电脑操控"),
            ("subagents", "子代理"),
            ("subagent", "子代理"),
        ] {
            if let Some(i) = lower.find(from)
                && !lower[..i].ends_with(|c: char| c.is_ascii_alphanumeric())
            {
                clean.replace_range(i..i + from.len(), to);
                break;
            }
        }
    }
    let mut s = clean.as_str();
    while let Some(rest) = [
        "像图里这种",
        "麻烦帮我",
        "你可以帮我",
        "能帮我",
        "你能帮我",
        "你也可以",
        "你可以",
        "请帮忙",
        "我们来",
        "我们",
        "咱们",
        "请把这个",
        "帮我把这个",
        "先帮我",
        "帮我去",
        "再帮我",
        "帮我看下",
        "帮我查一下",
        "我希望你",
        "帮我找一下",
        "我想问一下",
        "我想请你",
        "去帮我",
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
        "请麻烦",
        "请给我",
        "请帮我",
        "请 ",
        "请问",
        "用子代理",
        "开几个子代理帮我",
        "Can you ",
        "Could you ",
        "Would you ",
        "could you ",
        "can you ",
        "I'd like to ",
        "I want to ",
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
    let mut phrase = intent(s)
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
    // Collapse repeated instructions common in copied prompts.
    if phrase.chars().count() >= 12 {
        for (end, _) in phrase.char_indices().skip(4).take(14) {
            if phrase[end..].starts_with(&phrase[..end]) {
                phrase.truncate(end);
                break;
            }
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
    let han = text.chars().any(is_han);
    let max = if han { 34 } else { 44 };
    let mut cut = None;
    let mut last_break = None;
    let mut chars = text.char_indices().peekable();
    while let Some((start, c)) = chars.next() {
        if c.is_whitespace() || c == '`' {
            space = true;
            continue;
        }
        if han
            && units >= 10
            && (space
                || [
                    "以及",
                    "并且",
                    "但是",
                    "同时",
                    "然后",
                    "包括",
                    "而且",
                    "的时候",
                    "之后",
                    "并",
                    "时",
                    "或",
                    "和",
                    "与",
                    "、",
                    "的",
                    "带有",
                ]
                .iter()
                .any(|sep| text[start..].starts_with(sep)))
        {
            last_break = Some(label.len());
        }
        let word = c.is_ascii_alphanumeric();
        if word {
            while chars.peek().is_some_and(|(_, c)| {
                c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '+' | '#')
            }) {
                chars.next();
            }
            words += 1;
            if words > 7 {
                cut = Some(label.len());
                break;
            }
        }
        let end = chars.peek().map_or(text.len(), |(i, _)| *i);
        let part = &text[start..end];
        let gap = !label.is_empty()
            && (space
                || (word && label.ends_with(is_han))
                || (is_han(c) && label.ends_with(|c: char| c.is_ascii_alphanumeric())));
        let width = if c.is_ascii() { part.len() } else { 2 };
        if units + width + gap as usize > max {
            if label.is_empty() {
                return None;
            }
            cut = Some(last_break.unwrap_or(label.len()));
            break;
        }
        if gap {
            label.push(' ');
        }
        space = false;
        units += width + gap as usize;
        if han
            && word
            && [
                "cli", "ssh", "sdk", "ui", "ux", "cpu", "gpu", "ai", "api", "vpn", "dns", "usb",
                "pwa", "wifi", "url", "http", "https", "css", "html", "json", "sql", "ide", "pdf",
            ]
            .iter()
            .any(|w| part.eq_ignore_ascii_case(w))
        {
            label.push_str(&part.to_ascii_uppercase());
        } else {
            label.push_str(part);
        }
    }
    if let Some(end) = cut {
        label.truncate(end);
        if !han {
            while let Some((head, last)) = label.rsplit_once(' ') {
                if ![
                    "a", "at", "the", "an", "in", "to", "for", "and", "or", "of", "with", "on",
                    "by",
                ]
                .contains(&last)
                {
                    break;
                }
                label.truncate(head.len());
            }
        } else if last_break.is_none() && !label.ends_with(|c: char| c.is_ascii_alphanumeric()) {
            label.push('…');
        }
    }
    let label = label
        .trim_matches(|c: char| c.is_whitespace() || ".,:;、，：（([/-—".contains(c))
        .trim_end_matches(['的', '了', '和', '与', '在', '把', '让']);
    (!label.is_empty()).then(|| label.to_owned())
}
