use crate::{
    config::Settings,
    engine::{self, Engine, POOL},
    gateway::Gateway,
};
use eframe::egui::Context;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    time::Instant,
};

mod agents;
mod branch;
mod catalog;
mod commands;
mod context_meter;
mod ending;
pub(crate) use ending::{FailureReason, Reply, TurnEnd};
mod form;
mod library;
pub(crate) use library::thread_tree;
mod live;
mod login;
pub(crate) use login::SignIn;
mod pages;
mod progress;
pub use progress::Phase;
pub mod quota;
mod session;
mod timing;
mod titles;
pub use catalog::Plugin;
pub(crate) use commands::unwrap_shell;
pub use form::McpForm;

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

pub(crate) fn valid_login_url(value: &str) -> bool {
    reqwest::Url::parse(value).is_ok_and(|url| {
        url.scheme() == "https"
            && url.host_str() == Some("auth.openai.com")
            && url.username().is_empty()
            && url.password().is_none()
            && url.port().is_none()
    })
}

fn local_account_error() -> &'static str {
    if crate::i18n::english() {
        "Could not load or update local accounts. Check storage and reconnect."
    } else {
        "无法读取或更新本机账号，请检查存储后重新连接。"
    }
}

pub struct Login {
    pub id: String,
    pub url: String,
    pub code: Option<String>,
    pub fallback: bool,
}

impl Login {
    pub fn parse(result: &Value) -> Option<Self> {
        let id = result["loginId"].as_str()?.to_owned();
        let (url, code) = match result["type"].as_str()? {
            "chatgpt" => (result["authUrl"].as_str()?, None),
            "chatgptDeviceCode" => {
                let code = result["userCode"].as_str()?.trim();
                if code.is_empty() {
                    return None;
                }
                (result["verificationUrl"].as_str()?, Some(code.to_owned()))
            }
            _ => return None,
        };
        (!id.trim().is_empty() && valid_login_url(url)).then(|| Self {
            id,
            url: url.to_owned(),
            code,
            fallback: false,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    Running,
    Review,
    Queued,
    Finished,
    Error,
}

pub(crate) use codex_link::topic::thread_reference;

#[derive(Clone, Default)]
pub struct Thread {
    pub id: String,
    pub forked_from: String,
    pub ephemeral: bool,
    // Client identity for unsent desktop chats. Never sent to Core or Link.
    pub draft_key: String,
    pub title: String,
    pub(crate) preview: String,
    pub(crate) provisional: bool,
    pub cwd: String,
    pub provider: String,
    pub updated: i64,
    pub agent: String,
    pub status: String,
    pub accepts_input: Option<bool>,
}

impl Thread {
    pub(super) fn strip_fork_prefix(&mut self) {
        if self.forked_from.is_empty() {
            return;
        }
        let mut s = self.title.as_str();
        loop {
            let next = s
                .strip_prefix("Fork · ")
                .or_else(|| s.strip_prefix("分支 · "));
            match next {
                Some(rest) if !rest.is_empty() => s = rest,
                _ => break,
            }
        }
        if s.len() != self.title.len() {
            self.title = s.to_owned();
        }
    }

    fn from(value: &Value) -> Self {
        let forked_from = value["forkedFromId"]
            .as_str()
            .or_else(|| value["forked_from_id"].as_str())
            .or_else(|| value["source"]["forkedFromId"].as_str())
            .or_else(|| value["source"]["forked_from_id"].as_str())
            .unwrap_or_default()
            .to_owned();
        let mut title = text(&value["name"]);
        if !forked_from.is_empty() {
            let mut s = title.as_str();
            loop {
                let next = s
                    .strip_prefix("Fork · ")
                    .or_else(|| s.strip_prefix("分支 · "));
                match next {
                    Some(rest) if !rest.is_empty() => s = rest,
                    _ => break,
                }
            }
            if s.len() != title.len() {
                title = s.to_owned();
            }
        }
        if title.is_empty() {
            title = value["preview"]
                .as_str()
                .unwrap_or_default()
                .lines()
                .next()
                .unwrap_or_default()
                .chars()
                .take(140)
                .collect();
        }
        if title.is_empty() {
            title = crate::i18n::text("新对话").into();
        }
        Self {
            id: text(&value["id"]),
            forked_from,
            ephemeral: value["ephemeral"] == true,
            draft_key: String::new(),
            title,
            preview: String::new(),
            provisional: false,
            cwd: text(&value["cwd"]),
            provider: text(&value["modelProvider"]),
            updated: value["updatedAt"].as_i64().unwrap_or_default(),
            agent: [
                value["agentNickname"].as_str(),
                value["agentRole"].as_str(),
                value["model"].as_str(),
            ]
            .into_iter()
            .flatten()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · "),
            status: text(&value["status"]["type"]),
            accepts_input: value["canAcceptDirectInput"].as_bool(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Activity {
    Skill,
    Instructions,
    Mcp,
    Command,
    Tool,
    Search,
}

#[derive(Clone, Copy)]
pub(crate) struct CommandResult {
    pub exit: Option<i32>,
    pub declined: bool,
    pub lines: usize,
}

impl CommandResult {
    fn count(body: &str) -> usize {
        if body.trim().is_empty() {
            0
        } else {
            body.lines().count()
        }
    }
}

#[derive(Default)]
pub struct Entry {
    pub(crate) command: Option<CommandResult>,
    pub(crate) questions: Option<Box<Value>>,
    pub(crate) reply: Reply,
    pub(crate) end: Option<TurnEnd>,
    pub(crate) failure: Option<FailureReason>,
    pub activity: Option<Activity>,
    pub caption: Option<Box<str>>,
    pub agent_slot: Option<usize>,
    pub running: bool,
    pub expanded: bool,
    pub turn_id: String,
    pub born: Option<Instant>,
    pub stream: Option<Box<progress::Reveal>>,
    pub elapsed: Option<u64>,
    pub id: String,
    pub user: bool,
    pub label: String,
    pub body: String,
    pub media: Vec<String>,
    pub failed: bool,
    pub summary: bool,
    pub file_change: bool,
    pub summary_index: u64,
    pub size: Option<(f32, f32)>,
}

pub fn diff_stats(diff: &str) -> (usize, usize, usize) {
    let (mut files, mut added, mut removed) = (0, 0, 0);
    for line in diff.lines() {
        if line.starts_with("diff --git") {
            files += 1;
        } else if line.starts_with('+') && !line.starts_with("+++") {
            added += 1;
        } else if line.starts_with('-') && !line.starts_with("---") {
            removed += 1;
        }
    }
    (files, added, removed)
}

fn summary_label() -> &'static str {
    if crate::i18n::english() {
        "Thinking summary"
    } else {
        "思考摘要"
    }
}

fn error_message(error: &Value) -> String {
    let info = &error["codexErrorInfo"];
    let kind = info
        .as_str()
        .or_else(|| info.as_object()?.keys().next().map(String::as_str));
    let mut codes = Vec::new();
    if let Some(code) = error["code"].as_i64() {
        codes.push(format!("RPC {code}"));
    }
    if let Some(kind) = kind
        .or_else(|| error["code"].as_str())
        .filter(|v| v.len() <= 64 && v.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_'))
    {
        codes.push(kind.to_owned());
        if let Some(status) = info[kind]["httpStatusCode"].as_u64() {
            codes.push(format!("HTTP {status}"));
        }
    }
    let message = failure_description(error);
    if codes.is_empty() {
        message
    } else {
        format!("[{}] {message}", codes.join(" · "))
    }
}

fn failure_description(error: &Value) -> String {
    let message = error["message"]
        .as_str()
        .or_else(|| error.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(if crate::i18n::english() {
            "The turn failed without an error description."
        } else {
            "本轮执行失败，引擎未返回详细原因。"
        });
    // The engine appends its local transport URL to upstream errors. Only
    // remove the known, exact relay suffix. Preserve real service URLs.
    if let Some((reason, address)) = message.rsplit_once(", url: ")
        && let Some(port) = address
            .trim()
            .strip_prefix("http://127.0.0.1:")
            .and_then(|s| s.strip_suffix("/v1/responses"))
        && port.parse::<u16>().is_ok()
        && !reason.is_empty()
    {
        return reason.to_owned();
    }
    message.into()
}

impl Entry {
    #[cfg(any(test, feature = "ui-smoke"))]
    pub(crate) fn parse(item: &Value, turn_id: &str) -> Option<Self> {
        Self::in_project(item, turn_id, "")
    }
    fn in_project(item: &Value, turn_id: &str, cwd: &str) -> Option<Self> {
        let mut entry = Self {
            turn_id: turn_id.to_owned(),
            id: text(&item["id"]),
            failed: item["status"] == "failed",
            ..Default::default()
        };
        match item["type"].as_str()? {
            "userMessage" => {
                entry.user = true;
                entry.body = item["content"]
                    .as_array()?
                    .iter()
                    .map(|part| match part["type"].as_str() {
                        Some("localImage" | "image") => {
                            if let Some(path) = crate::media::image_source(part, cwd) {
                                entry.media.push(path);
                                String::new()
                            } else {
                                crate::i18n::text("图片").into()
                            }
                        }
                        Some("localAudio" | "audio") => {
                            if let Some(path) = part["path"].as_str().filter(|path| {
                                crate::media::local_path(path) && crate::media::audio(path)
                            }) {
                                entry.media.push(path.to_owned());
                                String::new()
                            } else if crate::i18n::english() {
                                "Audio".into()
                            } else {
                                "音频".into()
                            }
                        }
                        Some("text") => crate::media::user_text(&part["text"], &mut entry.media),
                        Some("skill") => String::new(),
                        Some("mention") => format!("${}", text(&part["name"])),
                        _ => text(&part["text"]),
                    })
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n");
                for part in item["content"]
                    .as_array()?
                    .iter()
                    .filter(|p| p["type"] == "skill")
                {
                    let name = format!("${}", text(&part["name"]));
                    let link = format!("[{name}]({})", text(&part["path"]));
                    if entry.body.contains(&link) {
                        entry.body = entry.body.replace(&link, &name);
                    } else if !entry.body.split_whitespace().any(|s| s == name) {
                        if !entry.body.is_empty() {
                            entry.body.push(' ');
                        }
                        entry.body.push_str(&name);
                    }
                }
            }
            "agentMessage" | "plan" => {
                entry.reply = Reply::parse(item);
                entry.questions = codex_link::questions::from_core(item);
                entry.body = text(&item["text"]);
            }
            "reasoning" => {
                // Only the provider's public summary belongs in the transcript.
                entry.summary = true;
                entry.label = summary_label().into();
                entry.body = item["summary"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|s| {
                        s.as_str().or_else(|| {
                            (s["type"] == "summary_text")
                                .then(|| s["text"].as_str())
                                .flatten()
                        })
                    })
                    .filter(|s| !s.trim().is_empty())
                    .collect::<Vec<_>>()
                    .join("\n\n");
                if entry.body.is_empty() {
                    return None;
                }
            }
            "commandExecution" => {
                entry.running = item["status"] == "inProgress";
                entry.failed |= item["status"] == "declined";
                entry.label = text(&item["command"]);
                let (kind, title) = commands::classify(&entry.label);
                entry.activity = Some(kind);
                entry.caption = title;
                entry.body = text(&item["aggregatedOutput"]);
                // The status belongs to the row, not to copied tool output.
                let exit = item["exitCode"]
                    .as_i64()
                    .and_then(|n| i32::try_from(n).ok());
                if exit.is_some() || entry.failed || item["status"] == "completed" {
                    entry.failed |= exit.is_some_and(|n| n != 0);
                    entry.command = Some(CommandResult {
                        exit,
                        declined: item["status"] == "declined",
                        lines: CommandResult::count(&entry.body),
                    });
                }
            }
            "fileChange" => {
                entry.file_change = true;
                let changes = item["changes"].as_array()?;
                entry.label = if crate::i18n::english() {
                    format!("File changes · {}", changes.len())
                } else {
                    format!("文件变更 · {}", changes.len())
                };
                entry.body = changes
                    .iter()
                    .map(|change| format!("{}\n{}", text(&change["path"]), text(&change["diff"])))
                    .collect::<Vec<_>>()
                    .join("\n\n");
            }
            "webSearch" => {
                entry.activity = Some(Activity::Search);
                entry.label = if crate::i18n::english() {
                    format!("Search · {}", text(&item["query"]))
                } else {
                    format!("搜索 · {}", text(&item["query"]))
                }
            }
            "mcpToolCall" | "dynamicToolCall" => {
                let mcp = item["type"] == "mcpToolCall";
                entry.activity = Some(if mcp { Activity::Mcp } else { Activity::Tool });
                entry.running = item["status"] == "inProgress";
                entry.failed |= !item["error"].is_null()
                    || item["success"] == false
                    || item["result"]["isError"] == true;
                let service = if mcp {
                    &item["server"]
                } else {
                    &item["namespace"]
                };
                let prefix = if mcp {
                    "MCP"
                } else if crate::i18n::english() {
                    "Tool"
                } else {
                    "工具"
                };
                entry.label = format!(
                    "{prefix} · {}{}",
                    service
                        .as_str()
                        .filter(|v| !v.is_empty())
                        .map_or_else(String::new, |v| format!("{v} / ")),
                    text(&item["tool"])
                );
                if let Some(ms) = item["durationMs"].as_u64() {
                    entry.label.push_str(&format!(" · {ms} ms"));
                }
                let mut result = item[if mcp { "result" } else { "contentItems" }].clone();
                crate::media::tool_images(&mut result, &mut entry.media, cwd);
                let mut info = json!({"arguments":item["arguments"], "status":item["status"]});
                if !result.is_null() {
                    info["result"] = result;
                }
                if !item["error"].is_null() {
                    info["error"] = item["error"].clone();
                }
                entry.body = serde_json::to_string_pretty(&info).unwrap_or_default();
            }
            "collabAgentToolCall" => {
                entry.body=serde_json::to_string_pretty(&json!({"status":item["status"],"agents":item["agentsStates"],"threads":item["receiverThreadIds"]})).unwrap_or_default();
                entry.label = if crate::i18n::english() {
                    format!("Collaboration · {}", text(&item["tool"]))
                } else {
                    format!("协作 · {}", text(&item["tool"]))
                }
            }
            "contextCompaction" => entry.label = crate::i18n::text("已压缩上下文").into(),
            "subAgentActivity" => {
                entry.label = format!(
                    "{} · {}",
                    if crate::i18n::english() {
                        "Subagent"
                    } else {
                        "子代理"
                    },
                    text(&item["agentPath"])
                );
                entry.body = format!(
                    "{} · {}\n{}",
                    text(&item["model"]),
                    text(&item["reasoningEffort"]),
                    text(&item["agentThreadId"])
                );
            }
            "functionCallOutput" => {
                entry.label = format!(
                    "{} · {}",
                    if crate::i18n::english() {
                        "Tool"
                    } else {
                        "工具"
                    },
                    text(&item["name"])
                );
                entry.body = item["output"]
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| item["output"].to_string());
            }
            "imageGeneration" | "imageView" | "image_generation_call" => {
                if item["type"] == "imageView" {
                    entry.reply = Reply::Progress;
                }
                entry.label = crate::i18n::text("图片").into();
                if let Some(path) = crate::media::image_source(item, cwd) {
                    entry.media.push(path);
                } else {
                    entry.body = item["failure"]["message"]
                        .as_str()
                        .or(item["failure"].as_str())
                        .or(item["fileId"].as_str())
                        .unwrap_or_default()
                        .into();
                }
            }
            "enteredReviewMode" | "exitedReviewMode" => {
                entry.reply = Reply::Text;
                entry.body = text(&item["review"]);
            }
            _ => return None,
        }
        Some(entry)
    }
}

#[derive(PartialEq, Eq, Clone, Copy, Default, Debug)]
pub(crate) enum WorkerUpdate {
    #[default]
    Current,
    Pending,
    Renewing,
    Deferred,
}

pub struct Chat {
    engine: Engine,
    serial: u64,
    // Shared by the active and parked documents. Coalesce important Link
    // changes until the next UI pass, never queue individual text deltas.
    pub(crate) link_ready: bool,
    link_receipts: HashMap<String, live::LinkReceipt>,
    link_forks: VecDeque<(String, String)>,
    link_refreshes: HashMap<String, (String, u64)>,
    pending: HashMap<u64, &'static str>,
    pub ready: bool,
    pub(crate) core_route: Option<codex_link::network::Route>,
    pub(crate) proxy_restart_pending: bool,
    pub(crate) check_terminals: bool,
    pub(crate) worker_update: WorkerUpdate,
    pub account: String,
    account_checked: bool,
    external_auth_resynced: bool,
    pub quota: quota::Quota,
    pub login: Option<Login>,
    login_start: Option<(u64, SignIn)>,
    pub external_auth: crate::config::accounts::Session,
    pub import_result: Value,
    pub import_id: Option<String>,
    pub error: String,
    last_failure: Option<ending::FailureReason>,
    pub warnings: VecDeque<String>,
    pub history: Vec<Thread>,
    titles: titles::Cache,
    pub library: library::Library,
    pub agents: Vec<Thread>,
    pub children: Vec<Thread>,
    agent_request: Option<u64>,
    listing_children: bool,
    pub agent_error: String,
    agent_read: Option<u64>,
    pub preview_agent: String,
    pub agent_messages: Vec<Entry>,
    child_threads: std::collections::HashSet<String>,
    delegates: HashMap<String, String>,
    pub outcomes: HashMap<String, Outcome>,
    pub cursor: Option<String>,
    pub active: Thread,
    pub entries: Vec<Entry>,
    /// Earliest changed text for incremental search. Appends are visible by length.
    pub search_dirty_from: usize,
    pub turn: String,
    pub(crate) link_origin: String,
    link_hold: bool,
    pub(crate) link_loading: bool,
    link_read: Option<(u64, Instant)>,
    pub background: Vec<live::Session>,
    sample: timing::Sample,
    averages: HashMap<String, timing::Average>,
    pub tuning: session::Tuning,
    progress: progress::Progress,
    echo: Option<(String, usize)>,
    branch: Option<branch::Branch>,
    pub focus_rewind: bool,
    pub actual_effort: String,
    pub actual_tier: String,
    restore: Value,
    restoring: bool,
    worker_focus: String,
    pub loading: Option<(u64, Thread)>,
    history_read: Option<live::HistoryRead>,
    page_reads: HashMap<u64, pages::Fetch>,
    pub(crate) pages: pages::Window,
    pub(crate) navigation_error: Option<(Thread, String)>,
    pub busy: bool,
    pub tracked: bool,
    pub approvals: VecDeque<Value>,
    pub question_answers: HashMap<String, String>,
    pub models: Vec<String>,
    pub efforts: HashMap<String, Vec<String>>,
    pub default_model: String,
    pub fast_tiers: HashMap<String, String>,
    choices: Vec<crate::config::ModelChoice>,
    pub tier: Option<String>,
    pub report: Value,
    pub queued: Vec<Value>,
    pub temporary: bool,
    pub loaded: bool,
    media_root: Option<tempfile::TempDir>,
    pub(crate) link_lifetimes: HashMap<String, String>,
    pub(crate) link_deletions: HashMap<String, (String, Value)>,
    route_choices: HashMap<String, (bool, String)>,
    pub instructions: Option<Vec<String>>,
    pub goal: Value,
    pub mcp_reply: McpForm,
    pub goal_pending: bool,
    pub(crate) submitted: String,
    submitted_command: bool,
    submitted_images: Vec<String>,
    pub model: String,
    pub pool: bool,
    pub access: engine::Access,
    pub engine_access: Option<engine::Access>,
    remembered: std::collections::BTreeMap<String, String>,
    pub retry_status: String,
    pub ultra_tiers: HashMap<String, String>,
    default_efforts: HashMap<String, String>,
    pub confirm_full_access: bool,
    pub sandbox_status: String,
    pub plan_mode: bool,
    pub effort: String,
    pub recent_drafts: Vec<crate::config::drafts::Draft>,
    pub draft: String,
    pub images: Vec<String>,
    pub media: crate::media::Media,
    prepared: Vec<String>,
    live_voice: std::collections::VecDeque<std::sync::Arc<codex_link::voice::Clip>>,
    live_video: std::collections::VecDeque<std::sync::Arc<codex_link::video::Clip>>,
    meter: context_meter::Meter,
    recent_usage: VecDeque<(String, String, codex_link::Tokens)>,
    pub usage: u64,
    pub window: u64,
    // Computer Use is tied to the engine, not to the document being viewed.
    pub control: crate::control::Configuration,
    pub catalog: catalog::Catalog,
    pub skills: Vec<(String, String, String)>,
    pub diff: String,
    pub diff_stats: (usize, usize, usize),
    pub since: Instant,
    pub plan: Vec<(String, String)>,
}

impl Chat {
    pub fn new(ctx: &Context, gateway: Gateway, settings: &Settings) -> Self {
        Self::local(Engine::launch(ctx.clone(), gateway, None), settings)
    }
    pub fn desktop(ctx: &Context, gateway: Gateway, settings: &Settings) -> Self {
        Self::local(Engine::desktop(ctx.clone(), gateway), settings)
    }
    fn local(engine: Engine, settings: &Settings) -> Self {
        let mut chat = Self::with_engine(engine, settings);
        if !cfg!(any(test, feature = "ui-smoke")) {
            chat.titles.load();
            match crate::config::accounts::Session::local() {
                Ok(session) => chat.external_auth = session,
                Err(_) => chat.error = local_account_error().into(),
            }
        }
        chat
    }

    pub fn with_engine(engine: Engine, settings: &Settings) -> Self {
        let mut chat = Self {
            core_route: engine.local_route.clone(),
            engine,
            serial: 0,
            link_ready: false,
            link_receipts: Default::default(),
            link_forks: VecDeque::new(),
            link_refreshes: Default::default(),
            pending: HashMap::from([(0, "initialize")]),
            ready: false,
            proxy_restart_pending: false,
            check_terminals: false,
            worker_update: WorkerUpdate::Current,
            account: String::new(),
            account_checked: false,
            external_auth_resynced: false,
            quota: Default::default(),
            login: None,
            login_start: None,
            external_auth: Default::default(),
            import_result: Value::Null,
            import_id: None,
            error: String::new(),
            last_failure: None,
            warnings: VecDeque::new(),
            history: Vec::new(),
            titles: Default::default(),
            library: Default::default(),
            agents: Vec::new(),
            children: Vec::new(),
            agent_request: None,
            listing_children: false,
            agent_error: String::new(),
            agent_read: None,
            preview_agent: String::new(),
            agent_messages: Vec::new(),
            child_threads: Default::default(),
            delegates: Default::default(),
            outcomes: Default::default(),
            cursor: None,
            active: Thread::default(),
            entries: Vec::new(),
            search_dirty_from: 0,
            turn: String::new(),
            link_origin: String::new(),
            link_hold: false,
            link_loading: false,
            link_read: None,
            background: Vec::new(),
            sample: Default::default(),
            averages: Default::default(),
            tuning: Default::default(),
            progress: Default::default(),
            echo: None,
            branch: None,
            focus_rewind: false,
            actual_effort: String::new(),
            actual_tier: String::new(),
            restore: Value::Null,
            restoring: false,
            worker_focus: String::new(),
            loading: None,
            history_read: None,
            page_reads: HashMap::new(),
            pages: Default::default(),
            navigation_error: None,
            busy: false,
            tracked: false,
            approvals: VecDeque::new(),
            models: Vec::new(),
            efforts: Default::default(),
            default_model: String::new(),
            fast_tiers: Default::default(),
            choices: Vec::new(),
            tier: None,
            report: Value::Null,
            queued: Vec::new(),
            temporary: false,
            loaded: false,
            media_root: None,
            link_lifetimes: HashMap::new(),
            link_deletions: HashMap::new(),
            route_choices: HashMap::new(),
            instructions: None,
            goal: Value::Null,
            goal_pending: false,
            mcp_reply: McpForm::default(),
            submitted: String::new(),
            submitted_command: false,
            submitted_images: Vec::new(),
            model: settings.model.clone(),
            pool: settings.pool,
            access: engine::Access::ReadOnly,
            engine_access: None,
            remembered: Default::default(),
            retry_status: String::new(),
            ultra_tiers: Default::default(),
            default_efforts: Default::default(),
            confirm_full_access: false,
            sandbox_status: String::new(),
            plan_mode: false,
            question_answers: HashMap::new(),
            effort: String::new(),
            draft: String::new(),
            recent_drafts: Vec::new(),
            images: Vec::new(),
            media: Default::default(),
            prepared: Vec::new(),
            live_voice: Default::default(),
            live_video: Default::default(),
            recent_usage: Default::default(),
            meter: Default::default(),
            usage: 0,
            window: 0,
            control: Default::default(),
            catalog: Default::default(),
            skills: Vec::new(),
            diff: String::new(),
            diff_stats: (0, 0, 0),
            since: Instant::now(),
            plan: Vec::new(),
        };
        chat.reset(settings.projects.first().cloned().unwrap_or_default());
        chat
    }

    fn stash_input(&mut self) {
        if self.temporary
            || (self.images.is_empty()
                && matches!(
                    self.draft.trim(),
                    "" | "/new" | "/clear" | "/chat" | "/local" | "/project"
                ))
        {
            return;
        }
        let mut draft = crate::config::drafts::Draft::new(
            &self.active.id,
            &self.active.cwd,
            &self.draft,
            &self.images,
        );
        if draft.thread.is_empty() && !self.active.draft_key.is_empty() {
            draft.key.clone_from(&self.active.draft_key);
        }
        self.recent_drafts.retain(|d| {
            if draft.thread.is_empty() {
                d.key != draft.key
            } else {
                d.thread != draft.thread
            }
        });
        self.recent_drafts.insert(0, draft);
    }

    pub(crate) fn reopen_draft(&mut self, target: Thread) {
        if !target.draft_key.is_empty() && self.active.draft_key == target.draft_key {
            self.cancel_navigation();
            return;
        }
        self.reset(target.cwd);
        if !target.draft_key.is_empty() {
            self.active.draft_key = target.draft_key;
            self.restore_input();
        }
    }

    pub fn reset(&mut self, cwd: String) {
        self.cancel_navigation();
        self.park();
        self.link_origin.clear();
        self.link_hold = false;
        self.link_loading = false;
        self.link_read = None;
        self.branch = None;
        self.progress = Default::default();
        self.tuning = Default::default();
        self.stash_input();
        if let Some(id) = self.agent_request.take() {
            self.pending.remove(&id);
        }
        self.agents.clear();
        self.child_threads.clear();
        self.tracked = false;
        self.children.clear();
        self.delegates.clear();
        self.clear_agent_preview();
        self.skills.clear();
        self.catalog = Default::default();
        self.pending.retain(|_, method| {
            !catalog::is_scoped(method)
                && !method.starts_with("thread/goal/")
                && !method.starts_with("thread/queue/")
                && !matches!(
                    *method,
                    "process/refresh" | "thread/backgroundTerminals/terminate"
                )
        });
        self.access = self.access_for(&cwd);
        self.engine_access = None;
        self.actual_effort.clear();
        self.actual_tier.clear();
        self.retry_status.clear();
        self.confirm_full_access = false;
        self.plan_mode = false;
        self.goal = Value::Null;
        self.goal_pending = false;
        self.mcp_reply = McpForm::default();
        self.submitted.clear();
        self.submitted_command = false;
        self.submitted_images.clear();
        self.effort.clear();
        self.temporary = false;
        self.media_root = None;
        self.loaded = false;
        self.instructions = None;
        self.tier = None;
        self.report = Value::Null;
        self.queued.clear();
        self.question_answers.clear();
        self.active = Thread {
            draft_key: uuid::Uuid::new_v4().to_string(),
            cwd,
            title: crate::i18n::text("新对话").into(),
            ..Default::default()
        };
        self.entries.clear();
        self.pending.retain(|_, m| *m != "thread/older");
        self.pages = Default::default();
        self.search_dirty_from = 0;
        self.diff.clear();
        self.plan.clear();
        self.meter = Default::default();
        self.usage = 0;
        self.window = 0;
        self.draft.clear();
        self.images.clear();
        self.approvals.clear();
        self.fill_model_choice();
        if self.ready {
            self.error.clear();
            self.last_failure = None;
            self.load_skills(false);
        }
    }

    pub fn rpc(&mut self, method: &'static str, params: Value) {
        self.serial += 1;
        if self
            .engine
            .send(json!({"id":self.serial,"method":method,"params":params}))
        {
            self.pending.insert(self.serial, method);
        } else {
            self.disconnected(crate::i18n::text("引擎已断开，请重新连接").into());
        }
    }

    pub fn configure_control(&mut self, exe: &std::path::Path, enabled: bool) {
        self.control.error.clear();
        self.rpc(
            "config/value/write",
            crate::control::settings(exe, self.catalog.config_version.as_deref(), enabled),
        );
        if self.pending.contains_key(&self.serial) {
            self.control.write = Some(self.serial);
        }
    }

    pub fn list(&mut self, more: bool) {
        if self.pending.iter().any(|(id, method)| {
            *method == "thread/list"
                && Some(*id) != self.agent_request
                && Some(*id) != self.library.request
        }) {
            return;
        }
        if !more {
            self.cursor = None;
        }
        self.rpc(
            "thread/list",
            json!({"limit":75,"modelProviders":[],"sortKey":"updated_at","cursor":self.cursor}),
        );
    }

    pub fn clear_agent_preview(&mut self) {
        if let Some(id) = self.agent_read.take() {
            self.pending.remove(&id);
        }
        self.preview_agent.clear();
        self.agent_error.clear();
        self.agent_messages.clear();
    }

    pub fn agent_pending(&self) -> bool {
        self.agent_read.is_some() || self.listing_children && self.agent_request.is_some()
    }
    pub fn read_agent(&mut self, id: &str) {
        if !self.agents.iter().any(|a| a.id == id) && !self.child_threads.contains(id) {
            return;
        }
        if self.preview_agent == id {
            if self.agent_read.is_some() {
                return;
            }
            self.agent_error.clear();
        } else {
            self.clear_agent_preview();
            self.preview_agent = id.into();
        }
        self.rpc("thread/read", json!({"threadId": id,"includeTurns":true}));
        self.agent_read = Some(self.serial);
    }

    pub fn list_agents(&mut self, subagents: bool) {
        self.clear_agent_preview();
        self.listing_children = subagents;
        let mut params = json!({"limit":100,"modelProviders":[]});
        if subagents {
            params["ancestorThreadId"] = json!(self.active.id);
            params["sourceKinds"] = json!([
                "subAgent",
                "subAgentReview",
                "subAgentCompact",
                "subAgentThreadSpawn",
                "subAgentOther"
            ]);
        }
        self.agents.clear();
        if let Some(id) = self.agent_request.take() {
            self.pending.remove(&id);
        }
        self.rpc("thread/list", params);
        self.agent_request = Some(self.serial);
    }

    pub fn open(&mut self, thread: Thread) {
        if !self.ready
            || self.managing(&thread.id)
            || (!thread.id.is_empty() && self.active.id == thread.id && self.busy)
        {
            return;
        }
        if let Some(pos) = self
            .background
            .iter()
            .position(|s| !thread.id.is_empty() && s.active.id == thread.id)
        {
            self.activate(pos);
            return;
        }
        self.select_thread(thread);
        self.reload_current();
    }
    fn reload_current(&mut self) {
        self.error.clear();
        self.busy = true;
        self.since = Instant::now();
        if self.link_loading {
            self.read_tail(self.active.id.clone());
        } else {
            // Rejoining a live worker still needs a complete snapshot.
            self.rpc(
                "thread/read",
                json!({"threadId":self.active.id,"includeTurns":true}),
            );
        }
        if self.link_loading && self.pending.contains_key(&self.serial) {
            self.link_read = Some((self.serial, Instant::now()));
        }
    }
    fn select_thread(&mut self, thread: Thread) {
        self.reset(thread.cwd.clone());
        self.pool = thread.provider == POOL;
        self.model.clear();
        self.effort.clear();
        self.tier = None;
        self.active = thread;
        self.restore_input();
    }

    fn restore_input(&mut self) {
        if !self.temporary
            && self.draft.is_empty()
            && self.images.is_empty()
            && let Some(idx) = self.recent_drafts.iter().position(|d| {
                d.thread == self.active.id
                    && (!d.thread.is_empty()
                        || d.key == self.active.draft_key && d.cwd == self.active.cwd)
            })
        {
            let d = self.recent_drafts.remove(idx);
            self.draft = d.text;
            self.images = d.images;
        }
    }

    pub fn codex_signed_in(&self) -> Option<bool> {
        if !self.account.is_empty() || self.external_auth.active().is_some() {
            return Some(true);
        }
        if !self.account_checked
            || self.login.is_some()
            || self.external_auth.pending()
            || self.external_auth.refreshing()
            || self.waiting("account/read")
            || self.waiting("account/login/start")
        {
            return None;
        }
        Some(false)
    }

    pub fn send(&mut self) {
        self.submit(false);
    }

    pub fn submit(&mut self, command: bool) {
        self.submit_input(command, None);
    }

    pub(crate) fn send_voice(&mut self, path: tempfile::TempPath) -> bool {
        if self.busy {
            return false;
        }
        let name = path.to_string_lossy().into_owned();
        self.submit_input(false, Some(("", vec![name])));
        if !self.busy {
            return false;
        }
        path.keep().is_ok()
    }
    pub(crate) fn media_project(&self) -> &str {
        if self.temporary {
            self.media_root
                .as_ref()
                .and_then(|dir| dir.path().to_str())
                .unwrap_or("")
        } else {
            &self.active.cwd
        }
    }
    fn submit_input(&mut self, command: bool, literal: Option<(&str, Vec<String>)>) {
        if self.busy
            || self.link_loading
            || !self.ready
            || self.loading.is_some()
            || self.managing(&self.active.id)
            || (literal.is_none() && self.draft.trim().is_empty() && self.images.is_empty())
            || self.waiting("turn/steer")
            || self.waiting("thread/queue/add")
        {
            return;
        }
        let manages_process = command && matches!(self.draft.trim(), "/ps" | "/stop");
        if !manages_process && !self.check_send_route() {
            return;
        }
        if self.active.accepts_input == Some(false) {
            self.error = if crate::i18n::english() {
                "Send instructions from the parent thread."
            } else {
                "此子代理不接受直接输入，请在父会话中发送指令。"
            }
            .into();
            return;
        }
        if self.active.cwd.is_empty() {
            self.error = crate::i18n::text("请先选择项目文件夹").into();
            return;
        }
        if self.pool && self.model.is_empty() && self.active.id.is_empty() {
            self.error = crate::i18n::text("请在供应商页配置并选择可用模型").into();
            return;
        }
        if !self.pool && !command && self.codex_signed_in() == Some(false) {
            self.error = if crate::i18n::english() {
                "Not signed in to Codex. Sign in under Account, or switch to a routed provider model."
            } else {
                "尚未登录 Codex 官方账号。请先在「账号」登录，或切换到已配置的服务商模型。"
            }
            .into();
            return;
        }
        self.error.clear();
        self.last_failure = None;
        if literal.is_none() && !self.prepare_attachments() {
            return;
        }
        self.outcomes.remove(&self.active.id);
        self.tracked = true;
        self.submitted_command = command;
        if let Some((text, media)) = literal {
            self.prepared.clone_from(&media);
            self.submitted_images.clone_from(&media);
            self.submitted = text.to_owned();
            self.progress = Default::default();
            self.echo_external(text.to_owned(), media);
        } else if command {
            self.submitted.clone_from(&self.draft);
            self.submitted_images.clone_from(&self.images);
        } else {
            self.echo_input();
        }
        if self.active.id.is_empty() {
            self.active
                .summarize(&self.submitted, &self.submitted_images);
        }
        self.busy = true;
        self.since = Instant::now();
        if !command {
            self.start_timer()
        }
        if !command || self.submitted.starts_with("/review") {
            self.diff.clear();
            self.plan.clear();
        }
        if self.switching_route() {
            self.loaded = false;
            self.rpc("thread/unsubscribe", json!({"threadId": self.active.id}));
        } else if !self.active.id.is_empty() && (self.temporary || self.loaded && !command) {
            self.start_input(&Value::Null);
        } else {
            self.open_for_submission();
        }
    }

    fn open_for_submission(&mut self) {
        let mut params =
            engine::thread_params(&self.active.cwd, self.access, self.pool, &self.model);
        if let Some(tier) = &self.tier {
            params["serviceTier"] = json!(tier);
        }
        if !self.effort.is_empty() {
            params["config"] = json!({"model_reasoning_effort": self.effort});
        }
        if self.active.id.is_empty() {
            params["experimentalRawEvents"] = json!(true);
            if self.temporary {
                params["ephemeral"] = json!(true);
            }
            self.rpc("thread/start", params);
        } else {
            params["threadId"] = json!(self.active.id);
            params["excludeTurns"] = json!(true);
            if self.switching_route() && !self.pool {
                params["modelProvider"] = json!("openai");
            } else if !self.pool && !self.active.provider.is_empty() {
                params["modelProvider"] = json!(self.active.provider);
            }
            self.rpc("thread/resume", params);
        }
    }

    pub fn outcome(&self, id: &str) -> Option<Outcome> {
        if id.is_empty() {
            return None;
        }
        let (busy, review, queued, failed) = if self.active.id == id {
            if self.link_loading && self.turn.is_empty() && self.approvals.is_empty() {
                return self.outcomes.get(id).copied();
            }
            (
                self.busy || !self.turn.is_empty(),
                !self.approvals.is_empty(),
                !self.queued.is_empty(),
                !self.error.is_empty(),
            )
        } else if let Some(other) = self.background.iter().find(|s| s.active.id == id) {
            if other.link_loading && other.turn.is_empty() && other.approvals.is_empty() {
                return self.outcomes.get(id).copied();
            }
            (
                other.busy || !other.turn.is_empty(),
                !other.approvals.is_empty(),
                !other.queued.is_empty(),
                !other.error.is_empty(),
            )
        } else {
            return self.outcomes.get(id).copied();
        };
        if review {
            Some(Outcome::Review)
        } else if busy {
            Some(Outcome::Running)
        } else if failed {
            Some(Outcome::Error)
        } else if queued {
            Some(Outcome::Queued)
        } else {
            self.outcomes.get(id).copied()
        }
    }

    /// A finished badge represents a result the user has not viewed yet.
    /// Reading a history snapshot, or polling a hidden tab, must not acknowledge it.
    pub fn acknowledge_finished(&mut self) {
        if !self.busy
            && self.approvals.is_empty()
            && self.queued.is_empty()
            && self.outcomes.get(&self.active.id) == Some(&Outcome::Finished)
        {
            self.outcomes.remove(&self.active.id);
            self.tracked = false;
        }
    }

    fn completed_status(&mut self, status: &Value, end: Option<TurnEnd>) {
        let kind = match status.as_str() {
            Some("completed") if end == Some(TurnEnd::MissingReply) => {
                self.outcomes.remove(&self.active.id);
                self.tracked = false;
                return;
            }
            Some("completed") => Outcome::Finished,
            Some("failed") => Outcome::Error,
            Some("interrupted") => {
                self.outcomes.remove(&self.active.id);
                self.tracked = false;
                return;
            }
            _ => return,
        };
        if !self.active.id.is_empty() && (self.tracked || !self.turn.is_empty()) {
            self.tracked = true;
            self.outcomes.insert(self.active.id.clone(), kind);
        }
    }

    pub fn stop(&mut self) {
        self.request_stop(if crate::i18n::english() {
            "A stop was requested from this window."
        } else {
            "此窗口发送了停止请求。"
        });
    }

    pub(crate) fn stop_via_link(&mut self) {
        self.request_stop(if crate::i18n::english() {
            "A connected device requested a stop via Link."
        } else {
            "已连接的设备通过 Link 发送了停止请求。"
        });
    }

    fn turn_is_live(&mut self) {
        self.progress.awaiting_start = false;
        self.link_ready |= self.link_hold;
        if let Some((id, source)) = self.progress.pending_stop.take()
            && id == self.turn
        {
            self.request_stop(source);
        }
    }

    fn request_stop(&mut self, source: &'static str) {
        if !self.turn.is_empty() && !self.stopping() {
            if self.progress.awaiting_start {
                self.progress.pending_stop = Some((self.turn.clone(), source));
                return;
            }
            // Only interrupt children spawned by this turn. Child agents
            // retain their original permissions after a parent interrupt.
            let children = std::mem::take(&mut self.delegates);
            for (child, turn) in children {
                if !turn.is_empty() {
                    self.rpc("turn/interrupt", json!({"turnId":turn,"threadId":child}));
                }
            }
            self.rpc(
                "turn/interrupt",
                json!({"turnId":self.turn,"threadId":self.active.id}),
            );
            if self.pending.contains_key(&self.serial) {
                self.progress.stop_request = Some((self.turn.clone(), source));
            }
        }
    }

    fn finish(&mut self) {
        self.live_voice.clear();
        self.reject_echo();
        self.branch = None;
        self.progress = Default::default();
        self.tuning = Default::default();
        self.delegates.clear();
        self.turn.clear();
        self.restoring = false;
        self.sample = Default::default();
        self.busy = false;
        self.approvals.clear();
        self.retry_status.clear();
        self.last_failure = None;
        self.question_answers.clear();
        self.mcp_reply = McpForm::default();
    }

    fn disconnected(&mut self, message: String) {
        self.link_read = None;
        self.link_receipts.clear();
        self.page_reads.clear();
        self.pages.interrupt();
        for doc in &mut self.background {
            doc.pages.interrupt();
            doc.link_read = None;
        }
        self.loading = None;
        self.history_read = None;
        self.navigation_error = None;
        self.pending.clear();
        self.library = Default::default();
        self.login = None;
        self.login_start = None;
        self.import_id = None;
        self.account.clear();
        self.account_checked = false;
        self.external_auth_resynced = false;
        self.quota = Default::default();
        self.goal_pending = false;
        self.loaded = false;
        self.instructions = None;
        self.ready = false;
        self.core_route = None;
        self.proxy_restart_pending = false;
        self.worker_update = WorkerUpdate::Current;
        self.control = Default::default();
        self.error = message;
        self.finish();
    }

    pub fn list_processes(&mut self) {
        if self.active.id.is_empty()
            || self.waiting("thread/backgroundTerminals/list")
            || self.waiting("process/refresh")
        {
            return;
        }
        self.rpc(
            "thread/backgroundTerminals/list",
            json!({"threadId":self.active.id}),
        );
        if self.ready {
            // A status query must not end a running turn or consume a pending prompt.
            self.pending.insert(self.serial, "process/refresh");
        }
    }

    pub fn clear_report_requests(&mut self) {
        self.report = Value::Null;
        self.pending.retain(|_, method| {
            !matches!(
                *method,
                "process/refresh"
                    | "thread/backgroundTerminals/terminate"
                    | "configRequirements/read"
                    | "experimentalFeature/list"
                    | "feedback/save"
            )
        });
    }

    fn initialized(&mut self) {
        self.pending.remove(&0);
        self.ready = true;
        self.rpc("account/read", json!({"refreshToken":false}));
        self.list(false);
        self.rpc("model/list", json!({"limit":100}));
        self.load_skills(false);
        self.rejoin();
    }

    pub fn worker_request(&self, action: &str) {
        if self.engine.persistent {
            self.engine.send(json!({"worker":action}));
        }
    }

    pub fn detachable(&self) -> bool {
        self.engine.persistent
            && self.ready
            && !self.submitting()
            && (!self.busy || !self.turn.is_empty())
            && self
                .background
                .iter()
                .all(|s| !s.busy || !s.turn.is_empty())
    }

    fn rejoin(&mut self) {
        let state = self.restore.take();
        let mut joined = false;
        for id in state["ids"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            self.open(Thread {
                id: id.into(),
                title: crate::i18n::text("新对话").into(),
                ..Default::default()
            });
            self.restoring = true;
            self.turn = text(&state["live"][id]);
            self.tracked = !self.turn.is_empty();
            for (child, parent) in state["parents"].as_object().into_iter().flatten() {
                if parent == id {
                    self.child_threads.insert(child.clone());
                    if let Some(turn) = state["live"][child].as_str() {
                        self.delegates.insert(child.clone(), turn.into());
                    }
                }
            }
            for approval in state["approvals"].as_array().into_iter().flatten() {
                let owner = &approval["params"]["threadId"];
                if owner == id
                    || owner
                        .as_str()
                        .is_some_and(|v| self.child_threads.contains(v))
                {
                    self.approvals.push_back(approval.clone());
                }
            }
            joined = true;
        }
        if joined {
            self.worker_request("restored");
        }
    }

    pub fn poll(&mut self, ctx: &Context) {
        let started = Instant::now();
        self.quota.poll();
        if let Some(reply) = self.external_auth.poll_refresh() {
            self.quota.until = self.external_auth.membership_until();
            self.engine.send(reply);
        }
        while let Ok(message) = self.engine.events.try_recv() {
            self.dispatch_packet(ctx, message);
            if started.elapsed().as_millis() >= 4 {
                ctx.request_repaint();
                break;
            }
        }
        self.poll_reads(ctx);
        self.poll_idle_turns(ctx);
        self.poll_context(ctx);
        self.trim_finished();
        if self.engine.persistent && self.worker_focus != self.active.id {
            self.worker_focus.clone_from(&self.active.id);
            self.engine
                .send(json!({"worker":"focus","id":self.worker_focus}));
        }
    }

    fn receive_packet(&mut self, ctx: &Context, message: Value) {
        self.receive_snapshot(ctx, message, None);
    }

    fn receive_snapshot(
        &mut self,
        ctx: &Context,
        mut message: Value,
        cursor: Option<pages::Cursor>,
    ) {
        if message["worker"] == "networkDeferred" {
            self.check_terminals = message["checkTerminals"] == true;
            if self.worker_update == WorkerUpdate::Renewing {
                self.worker_update = WorkerUpdate::Deferred;
            }
            self.ready = true;
            self.pending.remove(&0);
            return;
        }
        if message["method"] == "account/chatgptAuthTokens/refresh" && message.get("id").is_some() {
            if self.external_auth.request_refresh(ctx, &message).is_err() {
                self.engine
                    .send(crate::config::accounts::refresh_error(&message["id"]));
            }
        } else if message.get("method").is_some() {
            self.notify(message);
        } else if let Some(id) = message["id"].as_u64() {
            if id == 0 {
                if !message["error"].is_null() {
                    self.disconnected(text(&message["error"]["message"]));
                    return;
                }
                if message["workerState"].is_object() {
                    let renewing = self.worker_update == WorkerUpdate::Renewing;
                    if self.core_route.is_some() || renewing {
                        self.worker_focus.clear();
                        self.control = Default::default();
                        // A fresh Core has no loaded threads. Keep the transcript,
                        // inputs and access policy. Resume by id on the next send.
                        self.loaded = false;
                        self.engine_access = None;
                        for doc in &mut self.background {
                            doc.loaded = false;
                            doc.engine_access = None;
                        }
                    }
                    self.check_terminals = false;
                    use codex_link::network::Route;
                    self.core_route = message["workerState"]["proxyRoute"]
                        .as_str()
                        .and_then(Route::parse)
                        .or_else(|| {
                            message["workerState"]["systemProxy"]
                                .as_bool()
                                .map(Route::system)
                        });
                    // A process can survive a setting change or an upgrade.
                    self.proxy_restart_pending = self
                        .core_route
                        .as_ref()
                        .is_some_and(|route| *route != codex_link::network::route());
                    self.restore = message["workerState"].clone();
                    let outdated = self.restore["version"]
                        .as_str()
                        .and_then(|s| semver::Version::parse(s).ok())
                        .map_or(self.core_route.is_none(), |v| {
                            v < semver::Version::parse(crate::update::VERSION).unwrap()
                        });
                    self.worker_update = if !outdated {
                        WorkerUpdate::Current
                    } else if renewing {
                        WorkerUpdate::Deferred
                    } else {
                        WorkerUpdate::Pending
                    };
                    self.serial = self
                        .serial
                        .max(self.restore["serial"].as_u64().unwrap_or_default());
                    if self.restore["returning"] == true {
                        // A session may outlive a client upgrade. Synchronize
                        // the saved relay routes before resuming any work.
                        self.worker_request("configure");
                        if let Ok(Some(_)) = self.external_auth.resume() {
                            let _ = self.external_auth.finish(true, true);
                        }
                        let refresh = self.restore["refresh"].take();
                        self.initialized();
                        if refresh.is_object() {
                            self.receive_packet(ctx, refresh);
                        }
                        return;
                    }
                }
                match self.external_auth.resume() {
                    Ok(Some(params)) => self.rpc("account/login/start", params),
                    Ok(None) => self.initialized(),
                    Err(_) => {
                        self.error = local_account_error().into();
                        self.initialized();
                    }
                }
            } else if let Some(method) = self.pending.remove(&id) {
                if method == "thread/check-idle" {
                    self.reconcile_idle(id, &message["result"]["thread"]);
                    return;
                }
                if self.link_read.is_some_and(|(request, _)| request == id) {
                    self.link_ready = true;
                    self.link_read = None;
                }
                if self.control.write == Some(id) {
                    self.control.write = None;
                    if !message["error"].is_null() {
                        self.control.error = error_message(&message["error"]);
                    } else {
                        self.read_layers();
                        self.rpc("config/mcpServer/reload", json!({}));
                    }
                    return;
                }
                if method == "config/read" && !message["error"].is_null() {
                    self.control.configured = Some(false);
                    self.control.error = error_message(&message["error"]);
                }
                if method == "thread/live-settings" {
                    self.complete_tuning(id, &message);
                    return;
                }
                if self.quota.accept(method, &message) {
                    return;
                }
                if method == "history/read" {
                    self.finish_navigation(id, &message, cursor);
                    return;
                }
                if method == "thread/older" {
                    self.prepend(id, &message, cursor);
                    return;
                }
                if self.library_response(id, &message) {
                    return;
                }
                if method == "account/login/start"
                    && let Some((_, kind)) = self.login_start.take_if(|(request, _)| *request == id)
                {
                    self.finish_login_start(kind, &message);
                    return;
                }
                if method == "account/login/start" && self.external_auth.pending() {
                    // External-token login returns a result directly, without a browser URL.
                    // Never render an engine error here, as it can echo a workspace ID.
                    let restoring = self.pending.contains_key(&0);
                    let accepted = message["error"].is_null()
                        && message["result"]["type"] == "chatgptAuthTokens";
                    if self.external_auth.finish(accepted, restoring).is_err() {
                        self.error = local_account_error().into();
                    } else if !accepted {
                        self.error = if crate::i18n::english() {
                            "Sign-in failed. Check the token and account ID."
                        } else {
                            "登录失败，请检查令牌和账号 ID。"
                        }
                        .into();
                    }
                    if restoring {
                        self.initialized();
                    } else if accepted {
                        self.refresh_account();
                    }
                    return;
                }
                if self.agent_read == Some(id) {
                    self.agent_read = None;
                    let child = &message["result"]["thread"];
                    if !message["error"].is_null() {
                        self.agent_error = error_message(&message["error"]);
                    } else if child["id"] == self.preview_agent {
                        let expanded: std::collections::HashSet<_> = self
                            .agent_messages
                            .iter()
                            .filter(|e| e.expanded)
                            .map(|e| (&e.turn_id, &e.id))
                            .collect();
                        let mut fresh: Vec<_> = child["turns"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .flat_map(|turn| {
                                turn["items"]
                                    .as_array()
                                    .into_iter()
                                    .flatten()
                                    .filter_map(|item| {
                                        self.parse_entry(item, turn["id"].as_str().unwrap_or(""))
                                    })
                            })
                            .collect();
                        for entry in &mut fresh {
                            entry.expanded = expanded.contains(&(&entry.turn_id, &entry.id));
                        }
                        self.agent_messages = fresh;
                    }
                    return;
                }
                let agent_list = self.agent_request == Some(id);
                if agent_list {
                    self.agent_request = None;
                }
                if method == "turn/steer"
                    && message["error"].is_null()
                    && self.mismatched_link_steer(id, &message["result"])
                {
                    message["error"] = json!({"message": if crate::i18n::english() {
                        "Core did not confirm this turn. Check the conversation before retrying."
                    } else {
                        "Core 未确认当前轮次。请先检查对话，再决定是否重试。"
                    }});
                }
                if !message["error"].is_null() {
                    self.catalog_failed(method);
                    if method == "turn/steer" {
                        self.reject_echo();
                    }
                    self.error = error_message(&message["error"]);
                    if method.starts_with("windowsSandbox/") {
                        self.sandbox_status.clear();
                    }
                    if method.starts_with("thread/goal/") {
                        self.goal_pending = false;
                        if self.submitted_command
                            && self.submitted.split_whitespace().next() == Some("/goal")
                            && self.turn.is_empty()
                        {
                            self.busy = false;
                            self.submitted_command = false;
                        }
                    }
                    if matches!(
                        method,
                        "thread/read"
                            | "thread/start"
                            | "thread/resume"
                            | "thread/unsubscribe"
                            | "turn/start"
                            | "thread/settings/update"
                            | "thread/fork"
                            | "thread/compact/start"
                            | "review/start"
                            | "thread/memoryMode/set"
                            | "thread/memory/read"
                            | "thread/backgroundTerminals/list"
                            | "thread/backgroundTerminals/clean"
                            | "thread/queue/start"
                            | "thread/delete"
                            | "thread/archive"
                            | "mcpServer/tool/call"
                            | "mcpServer/resource/read"
                    ) {
                        self.finish();
                    }
                } else if agent_list {
                    self.agents = message["result"]["data"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(Thread::from)
                        .collect();
                    if self.listing_children {
                        for row in self.agents.clone() {
                            if let Some(child) = self.children.iter_mut().find(|t| t.id == row.id) {
                                if child.title.is_empty() {
                                    child.title = row.title;
                                }
                                if child.agent.is_empty() {
                                    child.agent = row.agent;
                                }
                                if child.status.is_empty() {
                                    child.status = row.status;
                                } else if matches!(child.status.as_str(), "active" | "running")
                                    && matches!(
                                        row.status.as_str(),
                                        "completed"
                                            | "systemError"
                                            | "failed"
                                            | "interrupted"
                                            | "idle"
                                    )
                                {
                                    self.observe_agent(&row.id, "", "", &row.status, false);
                                }
                            } else if !row.id.is_empty() && row.id != self.active.id {
                                self.child_threads.insert(row.id.clone());
                                self.children.push(row);
                            }
                        }
                    }
                } else {
                    if method == "thread/read"
                        && message["result"]["thread"]["id"] == self.active.id
                    {
                        self.pages = pages::Window::new(cursor);
                    }
                    self.accept_response(method, std::borrow::Cow::Owned(message["result"].take()));
                }
                if !self.link_receipts.is_empty() {
                    self.finish_link_request(id, method, message["error"].is_null());
                }
            }
        }
    }

    fn response(&mut self, method: &str, result: &Value) {
        self.accept_response(method, std::borrow::Cow::Borrowed(result));
    }

    fn accept_response(&mut self, method: &str, mut response: std::borrow::Cow<'_, Value>) {
        if self.catalog_response(method, &mut response) {
            return;
        }
        let result = response.as_ref();
        if matches!(
            method,
            "thread/start" | "thread/resume" | "thread/fork" | "thread/read"
        ) {
            self.instructions = result["instructionSources"].as_array().map(|v| {
                v.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            });
        }
        match method {
            "externalAgentConfig/detect" => self.import_result = result.clone(),
            "externalAgentConfig/import" => {
                self.import_id = result["importId"].as_str().map(str::to_owned);
            }
            "account/read" => {
                self.account_checked = true;
                let account = &result["account"];
                self.account = account["email"]
                    .as_str()
                    .or(account["type"].as_str())
                    .unwrap_or_default()
                    .into();
                if !self.account.is_empty() {
                    self.external_auth_resynced = false;
                } else if self.external_auth.active().is_some()
                    && !self.external_auth_resynced
                    && !self.waiting("account/logout")
                    && !self.waiting("account/login/start")
                    && !self.external_auth.pending()
                    && !self.external_auth.refreshing()
                {
                    self.external_auth_resynced = true;
                    match self.external_auth.resync_active() {
                        Ok(Some(params)) => self.rpc("account/login/start", params),
                        Ok(None) => {}
                        Err(_) => self.error = local_account_error().into(),
                    }
                }
                self.quota.sign_in(result, &self.external_auth);
                self.link_ready = true;
            }
            "account/login/cancel" => self.login = None,
            "account/logout" => {
                if self.external_auth.sign_out().is_err() {
                    self.error = local_account_error().into();
                }
                self.report = result.clone();
                self.login = None;
                self.account.clear();
                self.refresh_account();
            }
            "windowsSandbox/readiness" => self.sandbox_status = text(&result["status"]),
            "windowsSandbox/setupStart" => {
                if result["started"] != true {
                    self.sandbox_status.clear();
                    self.error = if crate::i18n::english() {
                        "Windows sandbox setup did not start."
                    } else {
                        "Windows 沙箱配置未启动。"
                    }
                    .into();
                }
            }
            "configRequirements/read" => {
                let requirements = &result["requirements"];
                self.report = json!({});
                for key in [
                    "allowedApprovalPolicies",
                    "allowedApprovalsReviewers",
                    "allowedSandboxModes",
                    "allowedModelProviders",
                    "allowBrowserAndComputerUse",
                    "allowManagedHooksOnly",
                    "allowLocal",
                    "allowLoginShell",
                    "allowRemoteControl",
                ] {
                    if !requirements[key].is_null() {
                        self.report[key] = requirements[key].clone();
                    }
                }
                for (key, value) in requirements.as_object().into_iter().flatten() {
                    if !value.is_null() && self.report[key].is_null() {
                        self.report[key] = json!(if crate::i18n::english() {
                            "Configured"
                        } else {
                            "已配置"
                        });
                    }
                }
            }
            "model/list" => {
                for model in result["data"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|model| model["hidden"] != true)
                {
                    let Some(name) = model["model"].as_str().or(model["id"].as_str()) else {
                        continue;
                    };
                    if model["isDefault"] == true {
                        self.default_model = name.into();
                    }
                    if let Some(value) = model["defaultReasoningEffort"].as_str() {
                        self.default_efforts.insert(name.into(), value.into());
                    }
                    if let Some(tier) = commands::speed_tier(model, true) {
                        self.ultra_tiers.insert(name.into(), tier);
                    }
                    if let Some(tier) = commands::speed_tier(model, false) {
                        self.fast_tiers.insert(name.into(), tier);
                    }
                    let levels = model["supportedReasoningEfforts"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|option| option["reasoningEffort"].as_str().map(str::to_owned))
                        .collect();
                    if self.efforts.insert(name.into(), levels).is_none() {
                        self.models.push(name.into());
                    }
                }
                if let Some(cursor) = result["nextCursor"].as_str() {
                    self.rpc("model/list", json!({"cursor":cursor,"limit":100}));
                }
                // model/list may arrive in pages after the desktop has opened.
                if !self.busy && !self.pool {
                    self.fill_model_choice();
                }
            }
            "thread/list" => {
                if self.cursor.is_none() {
                    self.history.clear();
                }
                let rows: Vec<_> = result["data"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|v| {
                        let mut row = self.titles.thread(v);
                        // Preserve live fork lineage or provisional titles not yet in thread/list.
                        if let Some(open) = std::iter::once(&self.active)
                            .chain(self.background.iter().map(|s| &s.active))
                            .find(|t| !row.id.is_empty() && t.id == row.id)
                        {
                            if row.forked_from.is_empty() && !open.forked_from.is_empty() {
                                row.forked_from.clone_from(&open.forked_from);
                                row.strip_fork_prefix();
                            }
                            if row.provisional
                                && !open.title.is_empty()
                                && open.title != crate::i18n::text("新对话")
                            {
                                row.title.clone_from(&open.title);
                                row.provisional = open.provisional;
                            }
                        }
                        row
                    })
                    .collect();
                for row in &rows {
                    if !row.forked_from.is_empty() {
                        self.titles.remember_fork(&row.id, &row.forked_from);
                    }
                }
                self.history.extend(rows);
                self.merge_live_history();
                self.cursor = result["nextCursor"].as_str().map(str::to_owned);
            }

            "process/refresh" => self.report = result.clone(),
            "thread/backgroundTerminals/terminate" => self.list_processes(),
            "experimentalFeature/enablement/set" => {
                self.rpc("experimentalFeature/list", json!({"limit":500}))
            }
            "experimentalFeature/list"
            | "feedback/save"
            | "thread/backgroundTerminals/list"
            | "thread/memory/read"
            | "thread/memoryMode/set"
            | "thread/backgroundTerminals/clean" => {
                self.report = result.clone();
                if matches!(
                    method,
                    "thread/memory/read"
                        | "thread/memoryMode/set"
                        | "thread/backgroundTerminals/list"
                        | "thread/backgroundTerminals/clean"
                ) {
                    self.consume_submission();
                    if self.turn.is_empty() {
                        self.busy = false;
                    }
                }
            }
            "thread/archive" | "thread/delete" => {
                if method == "thread/delete" {
                    self.titles.remove(&self.active.id);
                }
                self.invalidate_search();
                self.queued.clear();
                self.finish();
                self.reset(self.active.cwd.clone());
                self.list(false);
            }
            "thread/name/set" => self.list(false),
            "thread/queue/list" => {
                self.queued = result["data"].as_array().cloned().unwrap_or_default()
            }
            "thread/queue/add" => {
                self.consume_submission();
                self.refresh_queue();
            }
            "thread/queue/delete" | "thread/queue/reorder" | "thread/queue/update" => {
                self.refresh_queue()
            }
            "thread/queue/start" => {
                self.turn = text(&result["turn"]["id"]);
                self.meter.started(&self.turn);
                self.refresh_queue();
            }
            "thread/read" | "thread/fork" => {
                let branch = (method == "thread/fork")
                    .then(|| self.branch.take())
                    .flatten();
                if let Some(spec) = &branch
                    && !self.accept_branch(spec, &result["thread"])
                {
                    self.error = if crate::i18n::english() {
                        "Could not verify the new branch. Original chat kept."
                    } else {
                        "无法验证新分支，原对话已保留。"
                    }
                    .into();
                    self.finish();
                    return;
                }
                let archive = branch
                    .as_ref()
                    .filter(|b| b.rewind)
                    .map(|b| b.source.clone());
                if method == "thread/fork" && !self.temporary && archive.is_none() {
                    self.stash_input();
                    self.draft.clear();
                    self.images.clear();
                }
                if self.link_loading && result["thread"]["id"] != self.active.id {
                    self.finish();
                    return;
                }
                self.link_loading = false;
                self.loaded = method == "thread/fork";
                let thread = &result["thread"];
                self.active = self.titles.thread(thread);
                if method == "thread/read" {
                    self.access = self.access_for(&self.active.cwd);
                } else if archive.is_none() {
                    self.access = engine::Access::ReadOnly;
                }
                self.pool = self.active.provider == POOL;
                self.temporary = thread["ephemeral"] == true;
                self.effort = thread["reasoningEffort"]
                    .as_str()
                    .or(result["reasoningEffort"].as_str())
                    .unwrap_or_default()
                    .to_owned();
                self.tier = thread["serviceTier"]
                    .as_str()
                    .or_else(|| result["serviceTier"].as_str())
                    .map(str::to_owned);
                if method == "thread/fork" {
                    self.pages = Default::default();
                    self.clear_agent_preview();
                    if let Some(id) = self.agent_request.take() {
                        self.pending.remove(&id);
                    }
                    self.child_threads.clear();
                    self.children.clear();
                    self.agents.clear();
                    self.tracked = false;
                    self.report = Value::Null;
                    self.actual_effort.clear();
                    self.actual_tier.clear();
                    self.queued.clear();
                    self.diff.clear();
                    self.plan.clear();
                    self.meter = Default::default();
                    self.window = 0;
                    self.usage = 0;
                    self.goal = Value::Null;
                    self.engine_access = None;
                    self.confirm_full_access = false;
                    self.list(false);
                }
                self.model = thread["model"]
                    .as_str()
                    .or_else(|| result["model"].as_str())
                    .unwrap_or_default()
                    .into();
                self.restore_context(thread, branch.as_ref().map(|spec| spec.source.as_str()));
                if method == "thread/read"
                    && let Some((pool, model)) = self.route_choices.get(&self.active.id).cloned()
                {
                    self.use_model(pool, &model);
                }
                // Respect explicit historical effort/tier, fill missing fields only.
                self.fill_model_choice();
                self.search_dirty_from = 0;
                for item in thread["turns"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .flat_map(|t| t["items"].as_array().into_iter().flatten())
                {
                    self.observe_agent_item(item, false);
                }
                self.entries = self.history_rows(thread);
                if !self.pages.more() {
                    self.refine_title();
                }
                if let Some(spec) = &branch {
                    let parent = if spec.rewind {
                        self.titles
                            .fork_parent(&spec.source)
                            .map(str::to_owned)
                            .unwrap_or_default()
                    } else {
                        spec.source.clone()
                    };
                    if !parent.is_empty() && parent != self.active.id {
                        self.active.forked_from = parent;
                        self.active.strip_fork_prefix();
                    }
                }
                if !self.temporary && !self.active.forked_from.is_empty() {
                    self.titles
                        .remember_fork(&self.active.id, &self.active.forked_from);
                    if let Some(existing) = self.history.iter_mut().find(|t| t.id == self.active.id)
                    {
                        existing.forked_from.clone_from(&self.active.forked_from);
                        existing.strip_fork_prefix();
                    }
                }
                // Snapshots contain historical turns, not new completion notifications.
                let rejoining = std::mem::take(&mut self.restoring);
                let terminal = rejoining
                    .then(|| {
                        thread["turns"].as_array()?.iter().rev().find(|t| {
                            t["id"] == self.turn
                                && matches!(
                                    t["status"].as_str(),
                                    Some("completed" | "failed" | "interrupted")
                                )
                        })
                    })
                    .flatten();
                if let Some(turn) = terminal {
                    self.completed_status(&turn["status"], self.entries.last().and_then(|e| e.end));
                    self.finish();
                } else if rejoining && !self.turn.is_empty() {
                    self.busy = true;
                    self.loaded = true;
                    self.refresh_queue();
                } else {
                    self.finish();
                }
                if !self.temporary {
                    if method == "thread/fork" || !self.turn.is_empty() {
                        self.index_current();
                    }
                    self.goal_action("status");
                }
                if let Some(id) = archive {
                    self.invalidate_search();
                    self.change_history(&id, "thread/archive", "");
                }
            }
            "thread/unsubscribe" => {
                if self.busy
                    && self.turn.is_empty()
                    && self.switching_route()
                    && matches!(
                        result["status"].as_str(),
                        Some("unsubscribed" | "notLoaded" | "notSubscribed")
                    )
                {
                    self.open_for_submission();
                } else {
                    self.error = crate::i18n::text("路由与预期不符，已停止发送").into();
                    self.finish();
                }
            }
            "thread/start" | "thread/resume" => {
                self.loaded = false;
                if method == "thread/start"
                    && self.temporary
                    && result["thread"]["ephemeral"] != true
                {
                    self.error = "[TEMP_UNAVAILABLE] Core did not confirm ephemeral mode".into();
                    self.finish();
                    return;
                }
                if method == "thread/resume"
                    && (result["thread"]["id"] != self.active.id
                        || self.pool != (result["modelProvider"] == POOL)
                        || self.switching_route()
                            && !self.pool
                            && result["modelProvider"] != "openai")
                {
                    self.error = format!(
                        "[ROUTE_MISMATCH] {}",
                        crate::i18n::text("路由与预期不符，已停止发送")
                    );
                    self.finish();
                    return;
                }
                let previous = std::mem::take(&mut self.active);
                let thread = &result["thread"];
                self.active = self.titles.thread(thread);
                if self.temporary {
                    self.active.draft_key.clone_from(&previous.draft_key);
                }
                if method == "thread/resume" {
                    if titles::unnamed(thread) && !previous.title.is_empty() {
                        self.active.title = previous.title;
                        self.active.preview = previous.preview;
                        self.active.provisional = previous.provisional;
                    }
                    // Rejoining a loaded thread returns the original cwd, even after /cd.
                    self.active.cwd = previous.cwd;
                    if self.active.forked_from.is_empty() {
                        self.active.forked_from = previous.forked_from;
                    }
                } else if titles::unnamed(thread) {
                    self.active
                        .summarize(&self.submitted, &self.submitted_images);
                }
                if self.pool != (result["modelProvider"] == POOL) {
                    self.error = crate::i18n::text("路由与预期不符，已停止发送").into();
                    self.finish();
                    return;
                }
                if self.active.id.is_empty() {
                    self.error = crate::i18n::text("引擎没有返回会话 ID").into();
                    self.finish();
                    return;
                }
                if let Some(provider) = result["modelProvider"].as_str() {
                    self.active.provider = provider.to_owned();
                }
                self.loaded = true;
                if method == "thread/start" {
                    self.temporary |= thread["ephemeral"] == true;
                    self.index_current();
                }
                if self.model.is_empty() {
                    self.model = text(&result["model"]);
                }
                if self.tier.is_none() {
                    self.tier = result["serviceTier"].as_str().map(str::to_owned);
                }
                // A resumed live thread can ignore resume overrides. Commands such as
                // review and goal do not have their own turn/start parameters.
                if self.submitted_command && method == "thread/resume" {
                    let mut settings = json!({"threadId": self.active.id});
                    self.apply_turn_settings(&mut settings);
                    self.rpc("thread/settings/update", settings);
                } else {
                    self.start_input(result);
                }
            }
            "thread/settings/update" => self.start_input(result),
            "turn/start" | "review/start" => {
                self.link_ready |= self.link_hold && !self.turn.is_empty();
                // If turn/started arrived first, the listener is already ready.
                if self.busy && self.turn.is_empty() {
                    self.turn = text(&result["turn"]["id"]);
                    self.meter.started(&self.turn);
                    self.progress.awaiting_start = method == "turn/start" && !self.turn.is_empty();
                }
                self.consume_submission();
            }
            "turn/steer" | "thread/compact/start" => self.consume_submission(),
            "thread/goal/get" | "thread/goal/set" | "thread/goal/clear" => {
                self.goal_pending = false;
                if method == "thread/goal/get"
                    && result["goal"].is_null()
                    && self.submitted_command
                    && self.submitted.split_whitespace().next() == Some("/goal")
                {
                    self.error = if crate::i18n::english() {
                        "No goal set. Use /goal <objective>."
                    } else {
                        "还没有目标，请输入 /goal 目标内容。"
                    }
                    .into();
                }
                if result["goal"].is_null() || result["goal"]["threadId"] == self.active.id {
                    self.goal = result["goal"].clone();
                }
                if self.submitted_command
                    && self.submitted.split_whitespace().next() == Some("/goal")
                {
                    if self.turn.is_empty() {
                        self.busy = false;
                    }
                    self.consume_submission();
                }
            }
            _ => {}
        }
    }

    fn refresh_account(&mut self) {
        self.quota = Default::default();
        self.pending
            .retain(|_, m| !matches!(*m, quota::LIMITS | quota::USAGE | quota::THREAD));
        self.pending
            .retain(|_, method| !matches!(*method, "account/read" | "model/list"));
        self.rpc("account/read", json!({"refreshToken":false}));
        self.models.clear();
        self.efforts.clear();
        self.fast_tiers.clear();
        self.ultra_tiers.clear();
        self.default_efforts.clear();
        self.default_model.clear();
        self.rpc("model/list", json!({"limit":100}));
    }

    fn notify(&mut self, mut message: Value) {
        let params = &message["params"];
        let method = message["method"].as_str().unwrap_or_default();
        if method == "serverRequest/resolved" {
            let first = self
                .approvals
                .front()
                .is_some_and(|r| r["id"] == params["requestId"]);
            self.approvals.retain(|r| r["id"] != params["requestId"]);
            self.approval_timing();
            if first {
                self.question_answers.clear();
                self.mcp_reply = Default::default();
            }
            return;
        }
        if message.get("id").is_some() {
            if matches!(
                method,
                "item/commandExecution/requestApproval"
                    | "item/fileChange/requestApproval"
                    | "item/permissions/requestApproval"
                    | "item/tool/requestUserInput"
                    | "mcpServer/elicitation/request"
            ) && (params["threadId"] == self.active.id
                || params["threadId"]
                    .as_str()
                    .is_some_and(|id| self.child_threads.contains(id)))
                && (self.busy || method == "mcpServer/elicitation/request")
            {
                self.link_ready |= self.link_hold;
                self.approvals.push_back(message);
                self.approval_timing();
            } else {
                self.engine.send(json!({"id":message["id"],"error":{"code":-32601,"message":"Unsupported interaction"}}));
                self.error = if crate::i18n::english() {
                    format!("Unsupported interaction was not executed · {method}")
                } else {
                    format!("未执行不支持的交互：{method}")
                };
            }
            return;
        }
        if method == "client/disconnected" {
            self.disconnected(text(&params["message"]));
            return;
        }
        if method == "externalAgentConfig/import/completed" {
            if self
                .import_id
                .as_ref()
                .is_some_and(|id| params["importId"] == *id)
            {
                self.import_id = None;
                self.import_result = params.clone();
                self.load_skills(true);
                self.list(false);
            }
            return;
        }
        if method == "account/login/completed" {
            if self
                .login
                .as_ref()
                .is_some_and(|login| params["loginId"] == login.id)
            {
                self.login = None;
                if params["success"] == true {
                    self.refresh_account();
                } else if !self.waiting("account/login/cancel") {
                    self.error = params["error"]
                        .as_str()
                        .unwrap_or(crate::i18n::text("登录未完成"))
                        .into();
                }
            }
            return;
        }
        if method == "account/rateLimits/updated" {
            self.quota.update(&params["rateLimits"]);
            return;
        }
        if method == "account/updated" {
            if !self.waiting("account/logout") && self.login.is_none() {
                self.refresh_account();
            }
            return;
        }
        if matches!(method, "warning" | "configWarning" | "deprecationNotice")
            && (params["threadId"].is_null() || params["threadId"] == self.active.id)
        {
            if let Some(summary) = params["message"].as_str().or(params["summary"].as_str()) {
                if self.warnings.len() >= 100 {
                    self.warnings.pop_front();
                }
                self.warnings.push_back(summary.to_owned());
            }
            return;
        }
        if method == "skills/changed" {
            self.load_skills(true);
            return;
        }
        if method == "app/list/updated" {
            if self.catalog.apps_loaded
                && let Some(apps) = message
                    .get_mut("params")
                    .and_then(|params| params.get_mut("data"))
                    .and_then(Value::as_array_mut)
            {
                self.pending.retain(|_, method| *method != "app/list");
                self.catalog.replace_apps(std::mem::take(apps));
            }
            return;
        }
        if method == "windowsSandbox/setupCompleted" {
            self.sandbox_status.clear();
            if params["success"] == true {
                self.rpc("windowsSandbox/readiness", Value::Null);
            } else {
                self.error = params["error"]
                    .as_str()
                    .unwrap_or(if crate::i18n::english() {
                        "Windows sandbox setup failed."
                    } else {
                        "Windows 沙箱配置失败。"
                    })
                    .into();
            }
            return;
        }
        if method == "mcpServer/oauthLogin/completed" {
            self.catalog.oauth.clear();
            if params["success"] == true {
                self.reload_servers();
            } else {
                self.error = text(&params["error"]);
            }
            return;
        }
        if method == "thread/started"
            && !self.active.id.is_empty()
            && params["thread"]["parentThreadId"] == self.active.id
            && let Some(id) = params["thread"]["id"].as_str()
        {
            let thread = Thread::from(&params["thread"]);
            self.observe_agent(id, &thread.agent, &thread.title, "active", false);
            if self.busy && !self.turn.is_empty() && !id.is_empty() && id != self.active.id {
                self.delegates.entry(id.into()).or_default();
            }
        }
        if let Some(id) = params["threadId"].as_str()
            && id != self.active.id
            && self.child_threads.contains(id)
        {
            match method {
                "turn/started" if self.busy && !self.turn.is_empty() => {
                    self.observe_agent(id, "", "", "active", false);
                    self.delegates
                        .insert(id.into(), text(&params["turn"]["id"]));
                }
                "turn/completed" => {
                    let turn = &params["turn"]["id"];
                    self.observe_agent(
                        id,
                        "",
                        "",
                        params["turn"]["status"].as_str().unwrap_or("idle"),
                        false,
                    );
                    if self
                        .delegates
                        .get(id)
                        .is_some_and(|t| t.is_empty() || turn == t)
                    {
                        self.delegates.remove(id);
                    }
                    self.approvals.retain(|r| {
                        r["params"]["threadId"] != id || r["params"]["turnId"] != *turn
                    });
                }
                "thread/status/changed" => {
                    self.observe_agent(
                        id,
                        "",
                        "",
                        params["status"]["type"].as_str().unwrap_or_default(),
                        false,
                    );
                }
                _ => {}
            }
        }
        if method == "thread/name/updated" {
            if let (Some(id), Some(name)) =
                (params["threadId"].as_str(), params["threadName"].as_str())
            {
                self.rename_title(id, name);
            }
            return;
        }
        if method == "thread/status/changed"
            && let Some(agent) = self.agents.iter_mut().find(|a| params["threadId"] == a.id)
        {
            agent.status = text(&params["status"]["type"]);
        }
        if self.active.id.is_empty() || params["threadId"] != self.active.id {
            return;
        }
        if method == "turn/started"
            && (params["turn"]["id"].as_str().is_none_or(str::is_empty)
                || (self.progress.awaiting_start && params["turn"]["id"] != self.turn))
        {
            return;
        }
        // Reattaching to a worker can skip turn/started. A model or tool
        // event on this exact turn proves it is live. Never unlock from an
        // unrelated notification, a provisional user echo or a stale turn.
        if self.progress.awaiting_start
            && params["turnId"] == self.turn
            && !self.turn.is_empty()
            && (matches!(
                method,
                "item/agentMessage/delta" | "item/plan/delta" | "item/commandExecution/outputDelta"
            ) || (matches!(method, "item/started" | "item/completed")
                && params["item"]["type"]
                    .as_str()
                    .is_some_and(|t| !t.is_empty() && t != "userMessage")))
        {
            self.turn_is_live();
        }
        self.observe_timing(method, params);
        if self.turn.is_empty() || params["turnId"].as_str().is_none_or(|t| t == self.turn) {
            self.progress.observe(method, params);
        }
        match method {
            "thread/settings/updated" => {
                use engine::Access;
                let settings = &params["threadSettings"];
                self.actual_effort = text(&settings["effort"]);
                self.actual_tier = text(&settings["serviceTier"]);
                self.engine_access = match settings["sandboxPolicy"]["type"].as_str() {
                    Some("dangerFullAccess") if settings["approvalPolicy"] == "never" => {
                        Some(Access::Full)
                    }
                    Some("workspaceWrite") => Some(Access::Workspace),
                    Some("readOnly") => Some(Access::ReadOnly),
                    _ => None,
                };
            }
            "thread/queue/changed" => self.refresh_queue(),
            "thread/goal/updated" => self.goal = params["goal"].clone(),
            "thread/goal/cleared" => self.goal = Value::Null,
            "thread/status/changed" => {
                self.progress.idle_since = (matches!(
                    params["status"]["type"].as_str(),
                    Some("idle" | "systemError")
                ) && self.busy
                    && !self.turn.is_empty()
                    && !self.progress.awaiting_start)
                    .then(Instant::now);
            }
            "turn/started" => {
                self.progress.idle_since = None;
                self.progress.probe = None;
                self.last_failure = None;
                self.outcomes.remove(&self.active.id);
                self.tracked = true;
                if !self.busy {
                    self.since = Instant::now();
                    self.start_timer();
                }
                self.turn = text(&params["turn"]["id"]);
                self.meter.started(&self.turn);
                self.busy = true;
                self.index_current();
                self.turn_is_live();
            }
            "turn/completed" => {
                if !self.turn.is_empty() && params["turn"]["id"] != self.turn {
                    return;
                }
                let turn = &params["turn"];
                if turn["status"] == "failed" && (!turn["error"].is_null() || self.error.is_empty())
                {
                    self.error = error_message(&turn["error"]);
                }
                let end = ending::seal(
                    &mut self.entries,
                    turn,
                    Some(self.since.elapsed().as_secs()),
                    &self.error,
                    self.last_failure,
                );
                if end == Some(TurnEnd::Interrupted)
                    && let Some((id, source)) = &self.progress.stop_request
                    && let Some(entry) = self.entries.last_mut()
                    && entry.turn_id == *id
                    && entry.label.is_empty()
                {
                    entry.label = (*source).into();
                }
                self.refine_title();
                self.completed_status(&turn["status"], end);
                self.link_ready |= self.link_hold;
                self.finish();
                if !self.temporary {
                    self.list(false);
                }
            }
            "turn/diff/updated" => {
                self.diff = text(&params["diff"]);
                self.diff_stats = diff_stats(&self.diff);
            }
            "turn/plan/updated" => {
                self.plan = params["plan"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|step| (text(&step["step"]), text(&step["status"])))
                    .collect()
            }
            "thread/tokenUsage/updated" => self.observe_context(params),
            "error" => {
                if !self.turn.is_empty()
                    && params["turnId"].as_str().is_some_and(|s| s != self.turn)
                {
                    return;
                }
                let reason = ending::FailureReason::classify(&params["error"], false);
                if reason != ending::FailureReason::Unknown {
                    self.last_failure = Some(reason);
                }
                if params["willRetry"] == true {
                    self.retry_status = error_message(&params["error"]);
                } else {
                    self.retry_status.clear();
                    self.error = error_message(&params["error"]);
                }
            }
            "rawResponseItem/completed" if params["item"]["type"] != "image_generation_call" => {}
            "item/started" | "item/completed" | "rawResponseItem/completed" => {
                self.retry_status.clear();
                let item = &params["item"];
                self.observe_agent_item(
                    item,
                    self.busy && !self.turn.is_empty() && params["turnId"] == self.turn,
                );
                let turn_id = params["turnId"].as_str().unwrap_or(&self.turn);
                if let Some(mut entry) = self.parse_entry(item, turn_id) {
                    let slot = if let Some(slot) = self.entries.iter().rposition(|prior| {
                        prior.id == entry.id && prior.turn_id == turn_id
                            || entry.user
                                && prior.user
                                && prior.turn_id.is_empty()
                                && item["clientId"] == prior.id
                    }) {
                        self.search_dirty_from = self.search_dirty_from.min(slot);
                        let previous = &mut self.entries[slot];
                        if entry.body.is_empty() {
                            entry.body = std::mem::take(&mut previous.body);
                            if let Some(result) = &mut entry.command {
                                result.lines = CommandResult::count(&entry.body);
                            }
                        }
                        if entry.media.is_empty() {
                            entry.media = std::mem::take(&mut previous.media);
                        }
                        if entry.reply == Reply::Text && previous.reply != Reply::None {
                            entry.reply = previous.reply;
                        }
                        entry.expanded = previous.expanded;
                        entry.summary_index = previous.summary_index;
                        entry.born = previous.born;
                        if entry.body.len() >= previous.body.len() {
                            entry.stream = previous.stream.take();
                        }
                        if entry.user && previous.turn_id.is_empty() && !previous.media.is_empty() {
                            entry.media = std::mem::take(&mut previous.media);
                        }
                        *previous = entry;
                        slot
                    } else {
                        entry.born = Some(Instant::now());
                        self.entries.push(entry);
                        self.entries.len() - 1
                    };
                    if self.busy && !self.turn.is_empty() && turn_id == self.turn {
                        let row = &self.entries[slot];
                        if row.user || row.reply == Reply::Final {
                            if self.progress.question.is_some_and(|i| i < slot) {
                                self.progress.question = None;
                                self.link_ready = true;
                            }
                        } else if method == "item/completed"
                            && !row.id.is_empty()
                            && row
                                .questions
                                .as_deref()
                                .is_some_and(|q| codex_link::questions::actionable(&row.body, q))
                            && !self.entries[slot + 1..]
                                .iter()
                                .any(|e| e.user || e.reply == Reply::Final)
                        {
                            self.progress.question = Some(slot);
                            self.link_ready = true;
                        }
                    }
                }
            }
            "item/agentMessage/delta"
            | "item/plan/delta"
            | "item/commandExecution/outputDelta"
            | "item/reasoning/summaryTextDelta"
            | "item/reasoning/summaryPartAdded" => {
                self.retry_status.clear();
                let Some(id) = params["itemId"].as_str() else {
                    return;
                };
                let turn = params["turnId"].as_str().unwrap_or(&self.turn);
                let summary = method.starts_with("item/reasoning/");
                if summary
                    && params["delta"].as_str().is_none_or(|d| d.trim().is_empty())
                    && !self
                        .entries
                        .iter()
                        .rev()
                        .any(|e| e.id == id && e.turn_id == turn)
                {
                    return;
                }
                let slot = self
                    .entries
                    .iter()
                    .rposition(|e| e.id == id && e.turn_id == turn)
                    .unwrap_or_else(|| {
                        self.entries.push(Entry {
                            id: id.to_owned(),
                            turn_id: turn.to_owned(),
                            activity: (method == "item/commandExecution/outputDelta")
                                .then_some(Activity::Command),
                            running: method == "item/commandExecution/outputDelta",
                            reply: if matches!(
                                method,
                                "item/agentMessage/delta" | "item/plan/delta"
                            ) {
                                Reply::Text
                            } else {
                                Reply::None
                            },
                            summary,
                            label: if summary {
                                summary_label().into()
                            } else {
                                String::new()
                            },
                            ..Default::default()
                        });
                        self.entries.len() - 1
                    });
                self.search_dirty_from = self.search_dirty_from.min(slot);
                let entry = &mut self.entries[slot];
                if summary && let Some(index) = params["summaryIndex"].as_u64() {
                    if entry.summary_index < index && !entry.body.is_empty() {
                        entry.body.push_str("\n\n");
                    }
                    entry.summary_index = index;
                }
                if let Some(delta) = params["delta"].as_str() {
                    if method == "item/agentMessage/delta" && !delta.is_empty() {
                        entry
                            .stream
                            .get_or_insert_with(|| {
                                Box::new(progress::Reveal::new(entry.body.len()))
                            })
                            .arrive();
                    }
                    entry.body.push_str(delta);
                }
                entry.size = None;
            }
            _ => {}
        }
    }

    pub fn approve(&mut self, accept: bool) {
        if self
            .approvals
            .front()
            .is_some_and(|message| message["method"] == "mcpServer/elicitation/request")
        {
            self.answer_mcp(false);
            return;
        }
        if self
            .approvals
            .front()
            .is_some_and(|message| message["method"] == "item/tool/requestUserInput")
        {
            self.answer_questions(true);
            return;
        }
        if let Some(request) = self.approvals.pop_front() {
            self.approval_timing();
            let result = if request["method"] == "item/permissions/requestApproval" {
                json!({"scope":"turn","permissions":if accept {request["params"]["permissions"].clone()}else{json!({})}})
            } else {
                let options = request["params"]["availableDecisions"].as_array();
                let can = |key: &str| options.is_none_or(|a| a.iter().any(|v| v == key));
                json!({"decision":if accept && can("accept") {"accept"}else if !can("decline") && can("cancel"){"cancel"}else{"decline"}})
            };
            self.engine
                .send(json!({"id":request["id"],"result":result}));
        }
    }

    pub fn answer_questions(&mut self, skip: bool) {
        if self
            .approvals
            .front()
            .is_none_or(|request| request["method"] != "item/tool/requestUserInput")
        {
            return;
        }
        if let Some(request) = self.approvals.pop_front() {
            self.approval_timing();
            let mut answers = serde_json::Map::new();
            for question in request["params"]["questions"]
                .as_array()
                .into_iter()
                .flatten()
            {
                let id = question["id"].as_str().unwrap_or_default();
                let answer = self.question_answers.remove(id).unwrap_or_default();
                let values = if skip || answer.trim().is_empty() {
                    Vec::new()
                } else {
                    vec![answer]
                };
                answers.insert(id.to_owned(), json!({"answers":values}));
            }
            self.engine
                .send(json!({"id":request["id"],"result":{"answers":answers}}));
            self.question_answers.clear();
        }
    }
}
