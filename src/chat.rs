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
    pub size: Option<(f32, f32)>,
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
    pub import_result: Value,
    pub import_id: Option<String>,
    pub error: String,
    pub warnings: VecDeque<String>,
    pub history: Vec<Thread>,
    pub agents: Vec<Thread>,
    agent_request: Option<u64>,
    pub cursor: Option<String>,
    pub active: Thread,
    pub entries: Vec<Entry>,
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
    pub confirm_full_access: bool,
    pub sandbox_status: String,
    pub plan_mode: bool,
    pub effort: String,
    pub draft: String,
    pub images: Vec<String>,
    pub usage: u64,
    pub window: u64,
    pub catalog: catalog::Catalog,
    pub skills: Vec<(String, String, String)>,
    pub diff: String,
    pub since: Instant,
    pub plan: Vec<(String, String)>,
}

impl Chat {
    pub fn new(ctx: &Context, gateway: Gateway, settings: &Settings) -> Self {
        Self::with_engine(Engine::launch(ctx.clone(), gateway, None), settings)
    }

    pub fn with_engine(engine: Engine, settings: &Settings) -> Self {
        let mut chat = Self {
            engine,
            serial: 0,
            pending: HashMap::from([(0, "initialize")]),
            ready: false,
            account: String::new(),
            login: None,
            import_result: Value::Null,
            import_id: None,
            error: String::new(),
            warnings: VecDeque::new(),
            history: Vec::new(),
            agents: Vec::new(),
            agent_request: None,
            cursor: None,
            active: Thread::default(),
            entries: Vec::new(),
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
            confirm_full_access: false,
            sandbox_status: String::new(),
            plan_mode: false,
            question_answers: HashMap::new(),
            effort: String::new(),
            draft: String::new(),
            images: Vec::new(),
            usage: 0,
            window: 0,
            catalog: Default::default(),
            skills: Vec::new(),
            diff: String::new(),
            since: Instant::now(),
            plan: Vec::new(),
        };
        chat.reset(settings.projects.first().cloned().unwrap_or_default());
        chat
    }

    pub fn reset(&mut self, cwd: String) {
        if let Some(id) = self.agent_request.take() {
            self.pending.remove(&id);
        }
        self.agents.clear();
        self.skills.clear();
        self.catalog = Default::default();
        self.pending.retain(|_, method| {
            !catalog::is_scoped(method)
                && !method.starts_with("thread/goal/")
                && !matches!(*method, "account/usage/read" | "account/rateLimits/read")
                && !method.starts_with("thread/queue/")
                && *method != "thread/archive"
        });
        self.access = engine::Access::ReadOnly;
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
        if self.pending.values().any(|method| *method == "thread/list") {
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

    pub fn list_agents(&mut self, subagents: bool) {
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
        if self.temporary {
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
        self.question_answers.clear();
        self.mcp_reply = McpForm::default();
    }

    fn disconnected(&mut self, message: String) {
        self.pending.clear();
        self.login = None;
        self.import_id = None;
        self.account.clear();
        self.goal_pending = false;
        self.loaded = false;
        self.ready = false;
        self.error = message;
        self.finish();
    }

    pub fn clear_report_requests(&mut self) {
        self.report = Value::Null;
        self.pending.retain(|_, method| {
            !matches!(
                *method,
                "account/rateLimits/read"
                    | "configRequirements/read"
                    | "account/usage/read"
                    | "experimentalFeature/list"
                    | "feedback/save"
            )
        });
    }

    pub fn poll(&mut self, ctx: &Context) {
        let started = Instant::now();
        while let Ok(message) = self.engine.events.try_recv() {
            if message.get("method").is_some() {
                self.notify(message);
            } else if let Some(id) = message["id"].as_u64() {
                if id == 0 {
                    self.pending.remove(&id);
                    if !message["error"].is_null() {
                        self.disconnected(text(&message["error"]["message"]));
                        continue;
                    }
                    self.ready = true;
                    self.rpc("account/read", json!({"refreshToken":false}));
                    self.list(false);
                    self.rpc("model/list", json!({"limit":100}));
                    self.load_skills(false);
                } else if let Some(method) = self.pending.remove(&id) {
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
                    if let Some(tier) = commands::fast_tier(model) {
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
            "thread/queue/delete" => self.refresh_queue(),
            "thread/queue/start" => {
                self.turn = text(&result["turn"]["id"]);
                self.refresh_queue();
            }
            "thread/read" | "thread/fork" => {
                self.loaded = method == "thread/fork";
                let thread = &result["thread"];
                self.active = Thread::from(thread);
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
                    self.confirm_full_access = false;
                    self.list(false);
                }
                self.model = thread["model"]
                    .as_str()
                    .or_else(|| result["model"].as_str())
                    .unwrap_or_default()
                    .into();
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
                        entries
                    })
                    .collect();
                self.finish();
                if !self.temporary {
                    self.goal_action("status");
                }
            }
            "thread/start" | "thread/resume" => {
                self.loaded = true;
                let previous_title = std::mem::take(&mut self.active.title);
                self.active = Thread::from(&result["thread"]);
                if method == "thread/resume" {
                    self.active.title = previous_title;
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
                if method == "thread/start" {
                    self.active.title = self.submitted.chars().take(72).collect();
                }
                if self.model.is_empty() {
                    self.model = text(&result["model"]);
                }
                if self.tier.is_none() {
                    self.tier = result["serviceTier"].as_str().map(str::to_owned);
                }
                self.start_input(result);
            }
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
            ) && params["threadId"] == self.active.id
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
        if self.active.id.is_empty() || params["threadId"] != self.active.id {
            return;
        }
        match method {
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
                    self.error = text(&params["turn"]["error"]["message"]);
                }
                self.finish();
                self.list(false);
            }
            "turn/diff/updated" => self.diff = text(&params["diff"]),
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
            "error" if params["willRetry"] != true => {
                self.error = text(&params["error"]["message"])
            }
            "item/started" | "item/completed" => {
                let turn_id = params["turnId"].as_str().unwrap_or(&self.turn);
                if let Some(mut entry) = Entry::parse(&params["item"], turn_id) {
                    if let Some(previous) = self
                        .entries
                        .iter_mut()
                        .rev()
                        .find(|prior| prior.id == entry.id && prior.turn_id == turn_id)
                    {
                        if entry.body.is_empty() {
                            entry.body = std::mem::take(&mut previous.body);
                        }
                        entry.born = previous.born;
                        *previous = entry;
                    } else {
                        entry.born = Some(Instant::now());
                        self.entries.push(entry);
                    }
                }
            }
            "item/agentMessage/delta" | "item/plan/delta" | "item/commandExecution/outputDelta" => {
                let id = text(&params["itemId"]);
                let turn_id = params["turnId"].as_str().unwrap_or(&self.turn);
                let delta = params["delta"].as_str().unwrap_or_default();
                if let Some(entry) = self
                    .entries
                    .iter_mut()
                    .rev()
                    .find(|entry| entry.id == id && entry.turn_id == turn_id)
                {
                    entry.body.push_str(delta);
                    entry.size = None;
                } else {
                    self.entries.push(Entry {
                        id,
                        turn_id: turn_id.to_owned(),
                        body: delta.into(),
                        ..Default::default()
                    });
                }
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
