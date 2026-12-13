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

mod catalog;
mod commands;
mod form;
mod library;
mod session;
pub use catalog::Plugin;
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
        (!id.is_empty() && valid_login_url(url)).then(|| Self {
            id,
            url: url.to_owned(),
            code,
        })
    }
}

#[derive(Clone, Default)]
pub struct Thread {
    pub id: String,
    pub title: String,
    pub cwd: String,
    pub provider: String,
    pub updated: i64,
    pub agent: String,
    pub status: String,
    pub accepts_input: Option<bool>,
}

impl Thread {
    fn from(value: &Value) -> Self {
        let mut title = text(&value["name"]);
        if title.is_empty() {
            title = text(&value["preview"])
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
            title,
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

#[derive(Default)]
pub struct Entry {
    pub turn_id: String,
    pub born: Option<Instant>,
    pub elapsed: Option<u64>,
    pub id: String,
    pub user: bool,
    pub label: String,
    pub body: String,
    pub failed: bool,
    pub summary: bool,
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
    error["message"]
        .as_str()
        .or_else(|| error.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(if crate::i18n::english() {
            "The turn failed without an error description."
        } else {
            "本轮执行失败，引擎未返回详细原因。"
        })
        .into()
}

impl Entry {
    fn parse(item: &Value, turn_id: &str) -> Option<Self> {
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
                        Some("localImage") => {
                            if crate::i18n::english() {
                                format!("Image · {}", text(&part["path"]))
                            } else {
                                format!("图片：{}", text(&part["path"]))
                            }
                        }
                        Some("image") => crate::i18n::text("图片").into(),
                        Some("skill" | "mention") => format!("${}", text(&part["name"])),
                        _ => text(&part["text"]),
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
            }
            "agentMessage" | "plan" => entry.body = text(&item["text"]),
            "reasoning" => {
                // Only the provider's public summary belongs in the transcript.
                entry.summary = true;
                entry.label = summary_label().into();
                entry.body = item["summary"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n\n");
            }
            "commandExecution" => {
                entry.label = text(&item["command"]);
                entry.body = text(&item["aggregatedOutput"]);
                if let Some(code) = item["exitCode"].as_i64() {
                    entry.failed = code != 0;
                    entry.body.push_str(&if crate::i18n::english() {
                        format!("\nExit code {code}")
                    } else {
                        format!("\n退出码 {code}")
                    });
                }
            }
            "fileChange" => {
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
                entry.label = if crate::i18n::english() {
                    format!("Search · {}", text(&item["query"]))
                } else {
                    format!("搜索 · {}", text(&item["query"]))
                }
            }
            "mcpToolCall" | "dynamicToolCall" => {
                entry.label = if crate::i18n::english() {
                    format!("Tool · {} {}", text(&item["server"]), text(&item["tool"]))
                } else {
                    format!("工具 · {} {}", text(&item["server"]), text(&item["tool"]))
                };
                entry.body = serde_json::to_string_pretty(&json!({
                    "arguments":item["arguments"], "status":item["status"],
                    "result":item["result"], "error":item["error"]
                }))
                .unwrap_or_default();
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
            "imageGeneration" | "imageView" => {
                entry.label = crate::i18n::text("图片").into();
                entry.body = item["savedPath"]
                    .as_str()
                    .or(item["path"].as_str())
                    .or(item["failure"].as_str())
                    .unwrap_or_default()
                    .into();
            }
            "enteredReviewMode" | "exitedReviewMode" => entry.body = text(&item["review"]),
            _ => return None,
        }
        Some(entry)
    }
}

pub struct Chat {
    engine: Engine,
    serial: u64,
    pending: HashMap<u64, &'static str>,
    pub ready: bool,
    pub account: String,
    pub login: Option<Login>,
    pub external_auth: crate::config::accounts::Session,
    pub import_result: Value,
    pub import_id: Option<String>,
    pub error: String,
    pub warnings: VecDeque<String>,
    pub history: Vec<Thread>,
    pub library: library::Library,
    pub agents: Vec<Thread>,
    agent_request: Option<u64>,
    agent_read: Option<u64>,
    pub preview_agent: String,
    pub agent_messages: Vec<Entry>,
    child_threads: std::collections::HashSet<String>,
    pub cursor: Option<String>,
    pub active: Thread,
    pub entries: Vec<Entry>,
    /// Earliest changed text for incremental search. Appends are visible by length.
    pub search_dirty_from: usize,
    pub turn: String,
    pub busy: bool,
    pub approvals: VecDeque<Value>,
    pub question_answers: HashMap<String, String>,
    pub models: Vec<String>,
    pub efforts: HashMap<String, Vec<String>>,
    pub default_model: String,
    pub fast_tiers: HashMap<String, String>,
    pub tier: Option<String>,
    pub report: Value,
    pub queued: Vec<Value>,
    pub temporary: bool,
    pub loaded: bool,
    pub goal: Value,
    pub mcp_reply: McpForm,
    pub goal_pending: bool,
    submitted: String,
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
    pub usage: u64,
    pub window: u64,
    pub catalog: catalog::Catalog,
    pub skills: Vec<(String, String, String)>,
    pub diff: String,
    pub diff_stats: (usize, usize, usize),
    pub since: Instant,
    pub plan: Vec<(String, String)>,
}

impl Chat {
    pub fn new(ctx: &Context, gateway: Gateway, settings: &Settings) -> Self {
        let mut chat = Self::with_engine(Engine::launch(ctx.clone(), gateway, None), settings);
        if !cfg!(any(test, feature = "ui-smoke")) {
            match crate::config::accounts::Session::local() {
                Ok(session) => chat.external_auth = session,
                Err(_) => chat.error = local_account_error().into(),
            }
        }
        chat
    }

    pub fn with_engine(engine: Engine, settings: &Settings) -> Self {
        let mut chat = Self {
            engine,
            serial: 0,
            pending: HashMap::from([(0, "initialize")]),
            ready: false,
            account: String::new(),
            login: None,
            external_auth: Default::default(),
            import_result: Value::Null,
            import_id: None,
            error: String::new(),
            warnings: VecDeque::new(),
            history: Vec::new(),
            library: Default::default(),
            agents: Vec::new(),
            agent_request: None,
            agent_read: None,
            preview_agent: String::new(),
            agent_messages: Vec::new(),
            child_threads: Default::default(),
            cursor: None,
            active: Thread::default(),
            entries: Vec::new(),
            search_dirty_from: 0,
            turn: String::new(),
            busy: false,
            approvals: VecDeque::new(),
            models: Vec::new(),
            efforts: Default::default(),
            default_model: String::new(),
            fast_tiers: Default::default(),
            tier: None,
            report: Value::Null,
            queued: Vec::new(),
            temporary: false,
            loaded: false,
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
            usage: 0,
            window: 0,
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
        let draft = crate::config::drafts::Draft::new(
            &self.active.id,
            &self.active.cwd,
            &self.draft,
            &self.images,
        );
        self.recent_drafts.retain(|d| {
            if draft.thread.is_empty() {
                d.text != draft.text || d.images != draft.images || d.cwd != draft.cwd
            } else {
                d.thread != draft.thread
            }
        });
        self.recent_drafts.insert(0, draft);
        self.recent_drafts.truncate(20);
    }

    pub fn reset(&mut self, cwd: String) {
        self.stash_input();
        if let Some(id) = self.agent_request.take() {
            self.pending.remove(&id);
        }
        self.agents.clear();
        self.child_threads.clear();
        self.clear_agent_preview();
        self.skills.clear();
        self.catalog = Default::default();
        self.pending.retain(|_, method| {
            !catalog::is_scoped(method)
                && !method.starts_with("thread/goal/")
                && !matches!(*method, "account/usage/read" | "account/rateLimits/read")
                && !method.starts_with("thread/queue/")
                && !matches!(
                    *method,
                    "thread/archive" | "process/refresh" | "thread/backgroundTerminals/terminate"
                )
        });
        self.access = self.access_for(&cwd);
        self.engine_access = None;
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
        self.loaded = false;
        self.tier = None;
        self.report = Value::Null;
        self.queued.clear();
        self.question_answers.clear();
        self.active = Thread {
            cwd,
            title: crate::i18n::text("新对话").into(),
            ..Default::default()
        };
        self.entries.clear();
        self.search_dirty_from = 0;
        self.diff.clear();
        self.plan.clear();
        self.usage = 0;
        self.window = 0;
        self.draft.clear();
        self.images.clear();
        self.approvals.clear();
        if self.ready {
            self.error.clear();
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
        self.agent_messages.clear();
    }

    pub fn read_agent(&mut self, id: &str) {
        if !self.agents.iter().any(|a| a.id == id) {
            return;
        }
        self.clear_agent_preview();
        self.preview_agent = id.into();
        self.rpc("thread/read", json!({"threadId": id,"includeTurns":true}));
        self.agent_read = Some(self.serial);
    }

    pub fn list_agents(&mut self, subagents: bool) {
        self.clear_agent_preview();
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
        if self.busy || !self.ready {
            return;
        }
        self.reset(thread.cwd.clone());
        if !thread.id.is_empty()
            && let Some(idx) = self
                .recent_drafts
                .iter()
                .position(|d| d.thread == thread.id && d.cwd == thread.cwd)
        {
            let d = self.recent_drafts.remove(idx);
            self.draft = d.text;
            self.images = d.images;
        }
        self.pool = thread.provider == POOL;
        self.model.clear();
        self.active = thread;
        self.busy = true;
        self.since = Instant::now();
        self.rpc(
            "thread/read",
            json!({"threadId":self.active.id,"includeTurns":true}),
        );
    }

    pub fn send(&mut self) {
        self.submit(false);
    }

    pub fn submit(&mut self, command: bool) {
        if self.busy
            || !self.ready
            || self.draft.trim().is_empty()
            || self.waiting("turn/steer")
            || self.waiting("thread/queue/add")
        {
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
        self.error.clear();
        self.submitted_command = command;
        self.submitted.clone_from(&self.draft);
        self.submitted_images.clone_from(&self.images);
        self.busy = true;
        self.since = Instant::now();
        if !command || self.submitted.starts_with("/review") {
            self.diff.clear();
            self.plan.clear();
        }
        let mut params =
            engine::thread_params(&self.active.cwd, self.access, self.pool, &self.model);
        if let Some(tier) = &self.tier {
            params["serviceTier"] = json!(tier);
        }
        if !self.effort.is_empty() {
            params["config"] = json!({"model_reasoning_effort": self.effort});
        }
        if self.temporary || self.loaded && !command && !self.active.id.is_empty() {
            self.start_input(&Value::Null);
        } else if self.active.id.is_empty() {
            self.rpc("thread/start", params);
        } else {
            params["threadId"] = json!(self.active.id);
            params["excludeTurns"] = json!(true);
            if !self.pool && !self.active.provider.is_empty() {
                params["modelProvider"] = json!(self.active.provider);
            }
            self.rpc("thread/resume", params);
        }
    }

    pub fn stop(&mut self) {
        if !self.turn.is_empty() {
            self.rpc(
                "turn/interrupt",
                json!({"turnId":self.turn,"threadId":self.active.id}),
            );
        }
    }

    fn finish(&mut self) {
        self.turn.clear();
        self.busy = false;
        self.approvals.clear();
        self.retry_status.clear();
        self.question_answers.clear();
        self.mcp_reply = McpForm::default();
    }

    fn disconnected(&mut self, message: String) {
        self.pending.clear();
        self.library = Default::default();
        self.login = None;
        self.import_id = None;
        self.account.clear();
        self.goal_pending = false;
        self.loaded = false;
        self.ready = false;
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
                "account/rateLimits/read"
                    | "process/refresh"
                    | "thread/backgroundTerminals/terminate"
                    | "configRequirements/read"
                    | "account/usage/read"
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
    }

    pub fn poll(&mut self, ctx: &Context) {
        let started = Instant::now();
        if let Some(reply) = self.external_auth.poll_refresh() {
            self.engine.send(reply);
        }
        while let Ok(message) = self.engine.events.try_recv() {
            if message["method"] == "account/chatgptAuthTokens/refresh"
                && message.get("id").is_some()
            {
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
                        continue;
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
                    if self.library_response(id, &message) {
                        continue;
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
                        continue;
                    }
                    if self.agent_read == Some(id) {
                        self.agent_read = None;
                        let child = &message["result"]["thread"];
                        if !message["error"].is_null() {
                            self.error = error_message(&message["error"]);
                        } else if child["id"] == self.preview_agent {
                            self.agent_messages = child["turns"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .flat_map(|turn| {
                                    turn["items"].as_array().into_iter().flatten().filter_map(
                                        |item| {
                                            Entry::parse(item, turn["id"].as_str().unwrap_or(""))
                                        },
                                    )
                                })
                                .collect();
                        }
                        continue;
                    }
                    let agent_list = self.agent_request == Some(id);
                    if agent_list {
                        self.agent_request = None;
                    }
                    if !message["error"].is_null() {
                        self.error = text(&message["error"]["message"]);
                        if method == "account/login/start"
                            && self.error.contains("failed to start login server")
                        {
                            self.error =
                                crate::i18n::text("登录回调端口不可用，请改用设备码登录。").into();
                        }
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
                    } else {
                        self.response(method, &message["result"]);
                    }
                }
            }
            if started.elapsed().as_millis() >= 4 {
                ctx.request_repaint();
                break;
            }
        }
    }

    fn response(&mut self, method: &str, result: &Value) {
        if self.catalog_response(method, result) {
            return;
        }
        match method {
            "externalAgentConfig/detect" => self.import_result = result.clone(),
            "externalAgentConfig/import" => {
                self.import_id = result["importId"].as_str().map(str::to_owned);
            }
            "account/read" => {
                let account = &result["account"];
                self.account = account["email"]
                    .as_str()
                    .or(account["type"].as_str())
                    .unwrap_or_default()
                    .into();
            }
            "account/login/start" => {
                self.login = Login::parse(result);
                if self.login.is_none() {
                    self.error = crate::i18n::text("无法验证登录链接").into();
                }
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
            }
            "thread/list" => {
                if self.cursor.is_none() {
                    self.history.clear();
                }
                self.history.extend(
                    result["data"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(Thread::from),
                );
                self.cursor = result["nextCursor"].as_str().map(str::to_owned);
            }

            "process/refresh" => self.report = result.clone(),
            "thread/backgroundTerminals/terminate" => self.list_processes(),
            "experimentalFeature/enablement/set" => {
                self.rpc("experimentalFeature/list", json!({"limit":500}))
            }
            "experimentalFeature/list"
            | "feedback/save"
            | "account/rateLimits/read"
            | "account/usage/read"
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
                self.invalidate_search();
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
                self.refresh_queue();
            }
            "thread/read" | "thread/fork" => {
                if method == "thread/fork" && !self.temporary {
                    self.stash_input();
                    self.draft.clear();
                    self.images.clear();
                }
                self.loaded = method == "thread/fork";
                let thread = &result["thread"];
                self.active = Thread::from(thread);
                self.access = self.access_for(&self.active.cwd);
                self.pool = self.active.provider == POOL;
                self.temporary = thread["ephemeral"] == true;
                self.effort = thread["reasoningEffort"]
                    .as_str()
                    .or(result["reasoningEffort"].as_str())
                    .unwrap_or_default()
                    .to_owned();
                self.tier = result["serviceTier"].as_str().map(str::to_owned);
                if method == "thread/fork" {
                    self.queued.clear();
                    self.diff.clear();
                    self.plan.clear();
                    self.window = 0;
                    self.usage = 0;
                    self.goal = Value::Null;
                    self.access = engine::Access::ReadOnly;
                    self.engine_access = None;
                    self.confirm_full_access = false;
                    self.list(false);
                }
                self.model = thread["model"]
                    .as_str()
                    .or_else(|| result["model"].as_str())
                    .unwrap_or_default()
                    .into();
                self.search_dirty_from = 0;
                self.entries = thread["turns"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .flat_map(|turn| {
                        let mut entries: Vec<_> = turn["items"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|item| {
                                Entry::parse(item, turn["id"].as_str().unwrap_or_default())
                            })
                            .collect();
                        if let Some(last) = entries
                            .iter_mut()
                            .rev()
                            .find(|item| !item.user && item.label.is_empty())
                        {
                            last.elapsed = turn["durationMs"].as_u64().map(|ms| ms / 1000);
                        }
                        if turn["status"] == "failed" {
                            entries.push(Entry {
                                failed: true,
                                turn_id: text(&turn["id"]),
                                id: "turn-error".into(),
                                label: error_message(&turn["error"]),
                                ..Default::default()
                            });
                        }
                        entries
                    })
                    .collect();
                self.finish();
                if !self.temporary {
                    self.goal_action("status");
                }
            }
            "thread/start" | "thread/resume" => {
                self.loaded = false;
                let previous_title = std::mem::take(&mut self.active.title);
                let requested_cwd = std::mem::take(&mut self.active.cwd);
                self.active = Thread::from(&result["thread"]);
                if method == "thread/resume" {
                    self.active.title = previous_title;
                    // Rejoining a loaded thread returns the original cwd, even after /cd.
                    self.active.cwd = requested_cwd;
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
                self.loaded = true;
                if method == "thread/start" {
                    self.active.title = self.submitted.chars().take(72).collect();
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
                self.turn = text(&result["turn"]["id"]);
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

    fn notify(&mut self, message: Value) {
        let params = &message["params"];
        let method = message["method"].as_str().unwrap_or_default();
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
                self.approvals.push_back(message);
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
                && let Some(apps) = params["data"].as_array()
            {
                self.pending.retain(|_, method| *method != "app/list");
                self.catalog.apps.clone_from(apps);
                self.catalog.authorizations.retain(|needed| {
                    !apps
                        .iter()
                        .any(|app| app["id"] == needed["id"] && app["isAccessible"] == true)
                });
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
            self.child_threads.insert(id.to_owned());
        }
        if method == "thread/status/changed"
            && let Some(agent) = self.agents.iter_mut().find(|a| params["threadId"] == a.id)
        {
            agent.status = text(&params["status"]["type"]);
        }
        if self.active.id.is_empty() || params["threadId"] != self.active.id {
            return;
        }
        match method {
            "thread/settings/updated" => {
                use engine::Access;
                let settings = &params["threadSettings"];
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
            "turn/started" => {
                if !self.busy {
                    self.since = Instant::now();
                }
                self.turn = text(&params["turn"]["id"]);
                self.busy = true;
            }
            "turn/completed" => {
                if !self.turn.is_empty() && params["turn"]["id"] != self.turn {
                    return;
                }
                if let Some(last) = self
                    .entries
                    .iter_mut()
                    .rev()
                    .take_while(|item| !item.user)
                    .find(|item| item.label.is_empty())
                {
                    last.elapsed = Some(self.since.elapsed().as_secs());
                    last.size = None;
                }
                if params["turn"]["status"] == "failed" {
                    if !params["turn"]["error"].is_null() || self.error.is_empty() {
                        self.error = error_message(&params["turn"]["error"]);
                    }
                    self.entries.push(Entry {
                        failed: true,
                        turn_id: text(&params["turn"]["id"]),
                        id: "turn-error".into(),
                        label: self.error.clone(),
                        ..Default::default()
                    });
                }
                self.finish();
                self.list(false);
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
            "thread/tokenUsage/updated" => {
                self.window = params["tokenUsage"]["modelContextWindow"]
                    .as_u64()
                    .unwrap_or_default();
                self.usage = params["tokenUsage"]["last"]["totalTokens"]
                    .as_u64()
                    .unwrap_or_default()
            }
            "thread/name/updated" => self.active.title = text(&params["threadName"]),
            "error" => {
                if !self.turn.is_empty()
                    && params["turnId"].as_str().is_some_and(|s| s != self.turn)
                {
                    return;
                }
                if params["willRetry"] == true {
                    self.retry_status = error_message(&params["error"]);
                } else {
                    self.retry_status.clear();
                    self.error = error_message(&params["error"]);
                }
            }
            "item/started" | "item/completed" => {
                self.retry_status.clear();
                let turn_id = params["turnId"].as_str().unwrap_or(&self.turn);
                let item = &params["item"];
                if item["type"] == "collabAgentToolCall" && item["tool"] == "spawnAgent" {
                    self.child_threads.extend(
                        item["receiverThreadIds"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(Value::as_str)
                            .map(str::to_owned),
                    );
                } else if item["type"] == "subAgentActivity"
                    && let Some(id) = item["agentThreadId"].as_str()
                {
                    self.child_threads.insert(id.to_owned());
                }
                if let Some(mut entry) = Entry::parse(item, turn_id) {
                    if let Some(slot) = self
                        .entries
                        .iter()
                        .rposition(|prior| prior.id == entry.id && prior.turn_id == turn_id)
                    {
                        self.search_dirty_from = self.search_dirty_from.min(slot);
                        let previous = &mut self.entries[slot];
                        if entry.body.is_empty() {
                            entry.body = std::mem::take(&mut previous.body);
                        }
                        entry.summary_index = previous.summary_index;
                        entry.born = previous.born;
                        *previous = entry;
                    } else {
                        entry.born = Some(Instant::now());
                        self.entries.push(entry);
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
                let slot = self
                    .entries
                    .iter()
                    .rposition(|e| e.id == id && e.turn_id == turn)
                    .unwrap_or_else(|| {
                        self.entries.push(Entry {
                            id: id.to_owned(),
                            turn_id: turn.to_owned(),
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
            let result = if request["method"] == "item/permissions/requestApproval" {
                json!({"scope":"turn","permissions":if accept {request["params"]["permissions"].clone()}else{json!({})}})
            } else {
                json!({"decision":if accept {"accept"}else{"decline"}})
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
