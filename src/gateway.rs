use crate::config::{Provider, Settings, Strategy};
use anyhow::{Result, ensure};
use axum::{
    Json, Router,
    body::{Body, Bytes},
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::net::TcpListener;

mod endpoints;
pub(crate) mod stats;

#[derive(Clone)]
pub struct Gateway {
    inner: Arc<Mutex<RouterState>>,
    stats: Arc<Mutex<stats::Book>>,
    clients: codex_link::network::Clients,
    paths: Arc<endpoints::Paths>,
    pub token: String,
    pub remote: Arc<Mutex<Option<serde_json::Value>>>,
}

#[derive(Default)]
struct RouterState {
    settings: Settings,
    cursor: HashMap<String, usize>,
    scores: HashMap<String, HashMap<String, i64>>,
    cooldown: HashMap<(String, usize), Instant>,
    down: HashMap<String, Instant>,
    recent: VecDeque<String>,
    generation: usize,
}

struct Route {
    id: String,
    name: String,
    model: String,
    url: String,
    files_url: Option<String>,
    chat_url: Option<String>,
    slot: usize,
    chat_api: bool,
    key: String,
    generation: usize,
}

impl Route {
    fn protocol(&self) -> &'static str {
        if self.chat_api {
            "Chat Completions"
        } else {
            "Responses"
        }
    }
}

impl RouterState {
    fn next(&mut self, key: &str, count: usize) -> usize {
        let cursor = self.cursor.entry(key.to_owned()).or_default();
        let index = *cursor % count;
        *cursor = (index + 1) % count;
        index
    }

    fn routes(&mut self, alias: &str) -> Vec<Vec<Route>> {
        let now = Instant::now();
        self.cooldown.retain(|_, until| *until > now);
        self.down.retain(|_, until| *until > now);
        let mut groups = Vec::new();
        let (pinned, alias) =
            crate::config::split_model(alias).map_or((None, alias), |(id, name)| (Some(id), name));
        let weighted = self.settings.strategy == Strategy::WeightedRoundRobin;
        let mut weights = Vec::new();
        for provider in self.settings.routes(pinned) {
            if self.down.contains_key(&provider.id) {
                continue;
            }
            let Some((_, model)) = provider.mappings().find(|mapping| mapping.0 == alias) else {
                continue;
            };
            let resource = if provider.chat_api {
                "chat/completions"
            } else {
                "responses"
            };
            let Ok(url) = provider.endpoint(resource) else {
                continue;
            };
            let files_url = provider.endpoint("files").ok();
            let chat_url = provider.endpoint("chat/completions").ok();
            let keys: Vec<_> = provider
                .keys
                .iter()
                .enumerate()
                .filter(|(slot, _)| !self.cooldown.contains_key(&(provider.id.clone(), *slot)))
                .map(|(slot, key)| Route {
                    id: provider.id.clone(),
                    name: provider.name.clone(),
                    model: model.to_owned(),
                    url: url.clone(),
                    files_url: files_url.clone(),
                    chat_url: chat_url.clone(),
                    slot,
                    chat_api: provider.chat_api,
                    key: key.clone(),
                    generation: self.generation,
                })
                .collect();
            if !keys.is_empty() {
                if weighted {
                    weights.push(i64::from(provider.weight.clamp(1, 100)));
                }
                groups.push(keys);
            }
        }
        if self.settings.strategy == Strategy::RoundRobin && groups.len() > 1 {
            let start = self.next(&format!("model:{alias}"), groups.len());
            groups.rotate_left(start);
        } else if weighted && groups.len() > 1 {
            // Smooth weighted round robin. Key count does not affect provider share.
            let scores = self.scores.entry(alias.to_owned()).or_default();
            let mut best = (0, i64::MIN);
            for (idx, (group, weight)) in groups.iter().zip(&weights).enumerate() {
                let score = scores.entry(group[0].id.clone()).or_default();
                *score += weight;
                if *score > best.1 {
                    best = (idx, *score);
                }
            }
            if let Some(score) = scores.get_mut(&groups[best.0][0].id) {
                *score -= weights.iter().sum::<i64>();
            }
            groups.rotate_left(best.0);
        }
        groups
    }

    fn unavailable(&self, model: &str) -> Response {
        let (pin, alias) =
            crate::config::split_model(model).map_or((None, model), |(p, a)| (Some(p), a));
        let mut retry = None;
        let mut protocol = None;
        let now = Instant::now();
        for p in self
            .settings
            .routes(pin)
            .filter(|p| p.mappings().any(|m| m.0 == alias))
        {
            protocol = Some(if p.chat_api {
                "Chat Completions"
            } else {
                "Responses"
            });
            let next = self.down.get(&p.id).copied().or_else(|| {
                self.cooldown
                    .iter()
                    .filter(|((id, _), _)| *id == p.id)
                    .map(|(_, v)| *v)
                    .min()
            });
            retry = retry.into_iter().chain(next).min();
        }
        if let Some(until) = retry {
            let seconds = until
                .saturating_duration_since(now)
                .as_secs()
                .saturating_add(1);
            let label = if pin.is_some() {
                protocol.unwrap_or_default()
            } else {
                crate::i18n::text("聚合")
            };
            let reason = if crate::i18n::english() {
                format!("{label} · Cooling down. Retry in {seconds}s or check Routing logs.")
            } else {
                format!("{label} · 线路冷却中，{seconds} 秒后重试。可在路由日志查看上次请求。")
            };
            return error(StatusCode::SERVICE_UNAVAILABLE, &reason);
        }
        error(
            StatusCode::BAD_REQUEST,
            if crate::i18n::english() {
                "No enabled route for this model. Reselect the provider and model in this chat."
            } else {
                "当前模型没有可用映射，请在本对话重新选择供应商和模型。"
            },
        )
    }

    fn record(
        &mut self,
        route: &Route,
        status: StatusCode,
        elapsed: Duration,
        retry: u64,
        reason: &str,
    ) {
        if route.generation != self.generation {
            return;
        }
        self.recent.push_front(format!(
            "{}  ·  {}  ·  {}  ·  Key {}{}  ·  {}  ·  {} ms",
            route.protocol(),
            route.name,
            route.model,
            route.slot + 1,
            if reason.is_empty() {
                String::new()
            } else {
                format!("  ·  {reason}")
            },
            status.as_u16(),
            elapsed.as_millis()
        ));
        self.recent.truncate(100);
        if status.is_server_error() || status.as_u16() == 408 {
            self.down
                .insert(route.id.clone(), Instant::now() + Duration::from_secs(15));
        } else if matches!(status.as_u16(), 401 | 402 | 403 | 429) {
            self.cooldown.insert(
                (route.id.clone(), route.slot),
                Instant::now() + Duration::from_secs(retry.clamp(1, 3600)),
            );
        }
    }
}

impl Gateway {
    pub fn new(settings: Settings) -> Result<Self> {
        Ok(Self {
            inner: Arc::new(Mutex::new(RouterState {
                settings,
                ..Default::default()
            })),
            stats: Arc::default(),
            paths: Arc::default(),
            clients: codex_link::network::Clients::new(|b| {
                b.redirect(reqwest::redirect::Policy::none())
                    .connect_timeout(Duration::from_secs(8))
                    .read_timeout(Duration::from_secs(120))
            })?,
            remote: Default::default(),
            token: uuid::Uuid::new_v4().simple().to_string(),
        })
    }

    pub fn configure(&self, settings: Settings) {
        let mut state = self.inner.lock().unwrap();
        *state = RouterState {
            settings,
            generation: state.generation + 1,
            recent: std::mem::take(&mut state.recent),
            ..Default::default()
        };
    }

    pub fn events(&self) -> Vec<String> {
        if let Some(value) = self.remote.lock().unwrap().as_ref() {
            return serde_json::from_value(value["events"].clone()).unwrap_or_default();
        }
        self.inner.lock().unwrap().recent.iter().cloned().collect()
    }
    pub fn clear_events(&self) {
        self.inner.lock().unwrap().recent.clear();
    }

    pub async fn serve(&self) -> Result<(String, tokio::task::JoinHandle<()>)> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        let router = Router::new()
            .route("/v1/responses", post(respond))
            .route("/v1/models", get(models))
            .layer(DefaultBodyLimit::max(64 * 1024 * 1024))
            .with_state(self.clone());
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        Ok((format!("http://{address}/v1"), task))
    }

    fn authorized(&self, headers: &HeaderMap) -> bool {
        headers
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "))
            == Some(&self.token)
    }

    pub async fn discover(&self, provider: Provider) -> Result<Vec<String>> {
        let url = provider.endpoint("models")?;
        let client = self.clients.for_url(&url)?;
        let bare_chat =
            provider.chat_api && reqwest::Url::parse(&url).is_ok_and(|u| u.path() == "/models");
        let mut request = client.get(url).timeout(Duration::from_secs(15));
        if let Some(key) = provider.keys.first().filter(|key| !key.is_empty()) {
            request = request.bearer_auth(key);
        }
        let mut response = self
            .paths
            .send(&provider.id, &client, request, provider.chat_api)
            .await?
            .error_for_status()?;
        let mut body = Vec::new();
        while let Some(bytes) = response.chunk().await? {
            if crate::i18n::english() {
                ensure!(
                    body.len() + bytes.len() < 4 * 1024 * 1024,
                    "Model list is too large"
                )
            } else {
                ensure!(body.len() + bytes.len() < 4 * 1024 * 1024, "模型列表过大")
            };
            body.extend_from_slice(&bytes);
        }
        let data: Value = serde_json::from_slice(&body)?;
        let mut models: Vec<_> = data["data"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|item| item["id"].as_str())
            .filter(|id| !id.is_empty() && !id.contains([',', '，', '=', '\n', '\r']))
            .map(str::to_owned)
            .collect();
        models.sort();
        models.dedup();
        if crate::i18n::english() {
            ensure!(
                !models.is_empty(),
                "No model IDs returned. Enter them manually"
            )
        } else {
            ensure!(!models.is_empty(), "未返回模型 ID，可手动填写")
        };
        if bare_chat {
            self.paths.models(&provider.id, response.url());
        }
        Ok(models)
    }
}

fn diagnostic(code: &str, zh: &str, en: &str) -> String {
    format!("[{code}] {}", if crate::i18n::english() { en } else { zh })
}

fn network_reason(err: Option<&reqwest::Error>) -> String {
    use std::error::Error;
    let Some(e) = err.filter(|e| !e.is_timeout()) else {
        return diagnostic("TIMEOUT", "等待上游响应超时", "Upstream timed out");
    };
    let mut cause = e.source();
    while let Some(c) = cause {
        let msg = c.to_string().to_ascii_lowercase();
        for (terms, code, zh, en) in [
            (
                &["dns", "lookup", "11001"][..],
                "DNS",
                "域名解析失败",
                "DNS lookup failed",
            ),
            (
                &["certificate", "tls", "ssl"],
                "TLS",
                "TLS 握手或证书校验失败",
                "TLS handshake or certificate failed",
            ),
            (
                &["refused", "10061"],
                "REFUSED",
                "连接被拒绝",
                "Connection refused",
            ),
            (
                &["reset", "10054"],
                "RESET",
                "连接被重置",
                "Connection reset",
            ),
        ] {
            if terms.iter().any(|t| msg.contains(t)) {
                return diagnostic(code, zh, en);
            }
        }
        cause = c.source();
    }
    if e.is_connect() {
        diagnostic(
            "CONNECT",
            "无法连接上游，请检查地址和代理",
            "Cannot connect. Check address and proxy",
        )
    } else {
        diagnostic("TRANSPORT", "上游传输失败", "Upstream transport failed")
    }
}

// Use only a bounded prefix to classify errors. Never log upstream payloads or credentials.
async fn read_error_prefix(response: &mut reqwest::Response) -> Vec<u8> {
    let mut bytes = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(2), async {
        while let Ok(Some(chunk)) = response.chunk().await {
            let n = chunk.len().min(16384 - bytes.len());
            bytes.extend_from_slice(&chunk[..n]);
            if bytes.len() == 16384 {
                break;
            }
        }
    })
    .await;
    bytes
}

fn is_non_adaptable(bytes: &[u8]) -> bool {
    let body = String::from_utf8_lossy(bytes).to_ascii_lowercase();
    [
        "context_length_exceeded",
        "maximum context",
        "too many tokens",
        "context window",
        "insufficient_quota",
        "insufficient balance",
        "quota exceeded",
        "余额不足",
        "model_not_found",
        "model not found",
        "unknown model",
    ]
    .iter()
    .any(|t| body.contains(t))
}

fn classify_upstream(status: u16, bytes: &[u8]) -> String {
    let body = String::from_utf8_lossy(bytes).to_ascii_lowercase();
    let has = |terms: &[&str]| terms.iter().any(|t| body.contains(t));
    let (code, zh, en) = match status {
        _ if has(&[
            "context_length_exceeded",
            "maximum context",
            "too many tokens",
            "context window",
        ]) =>
        {
            (
                "CONTEXT_LENGTH",
                "上下文过长，请缩短输入或压缩对话",
                "Context too long. Shorten input or compact the chat",
            )
        }
        402 => (
            "BALANCE",
            "余额不足，请检查账单",
            "Insufficient balance. Check billing",
        ),
        _ if has(&[
            "insufficient_quota",
            "insufficient balance",
            "quota exceeded",
            "余额不足",
        ]) =>
        {
            ("QUOTA", "额度或余额不足", "Insufficient quota or balance")
        }
        _ if has(&["model_not_found", "model not found", "unknown model"]) => (
            "MODEL_NOT_FOUND",
            "模型不存在或没有权限",
            "Model missing or inaccessible",
        ),
        _ if has(&["input_audio", "audio input", "audio_url"]) => (
            "AUDIO_INPUT",
            "模型或接口拒绝音频输入",
            "Model or endpoint rejected audio input",
        ),
        _ if has(&["input_video", "video_read", "video_url"]) => (
            "VIDEO_INPUT",
            "模型或接口拒绝视频输入",
            "Model or endpoint rejected video input",
        ),
        400 | 415 | 422 => (
            "INVALID_REQUEST",
            "参数或协议不兼容",
            "Invalid parameters or incompatible protocol",
        ),
        401 => ("AUTH", "密钥无效或已过期", "Invalid or expired API key"),
        403 => (
            "FORBIDDEN",
            "无权访问该模型或接口",
            "Model or endpoint access denied",
        ),
        404 | 405 => (
            "ENDPOINT",
            "请检查接口地址和模型名",
            "Check endpoint and model ID",
        ),
        408 | 504 => ("TIMEOUT", "上游请求超时", "Upstream timed out"),
        413 => (
            "PAYLOAD_TOO_LARGE",
            "请求内容过大",
            "Request body too large",
        ),
        429 => (
            "RATE_LIMIT",
            "请求限流，请稍后重试",
            "Rate limited. Try again later",
        ),
        502 => (
            "BAD_GATEWAY",
            "上游网关响应无效",
            "Invalid upstream gateway response",
        ),
        503 => (
            "UNAVAILABLE",
            "供应商服务暂不可用",
            "Provider temporarily unavailable",
        ),
        500..=599 => ("SERVER", "上游服务器错误", "Upstream server error"),
        _ => ("REJECTED", "上游拒绝请求", "Request rejected by provider"),
    };
    diagnostic(code, zh, en)
}

async fn upload_user_data_file(
    client: &reqwest::Client,
    route: &Route,
    filename: &str,
    mime: &str,
    bytes: &[u8],
) -> Option<String> {
    let url = route.files_url.as_deref()?;
    let (content_type, body) = codex_link::voice::multipart_file_body(filename, mime, bytes);
    let mut req = client
        .post(url)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::ACCEPT, "application/json")
        .body(body)
        .timeout(Duration::from_secs(45));
    if !route.key.is_empty() {
        req = req.bearer_auth(&route.key);
    }
    let mut resp = tokio::time::timeout(Duration::from_secs(45), req.send())
        .await
        .ok()?
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let mut out = Vec::new();
    while let Ok(Some(chunk)) = resp.chunk().await {
        let n = chunk.len().min(65536 - out.len());
        out.extend_from_slice(&chunk[..n]);
        if out.len() == 65536 {
            break;
        }
    }
    let data: Value = serde_json::from_slice(&out).ok()?;
    let id = data["id"].as_str()?.trim();
    (!id.is_empty()).then(|| id.to_owned())
}

async fn send_upstream_json(
    gateway: &Gateway,
    route: &Route,
    client: &reqwest::Client,
    headers: &HeaderMap,
    url: &str,
    payload: &Value,
    chat_api: bool,
) -> std::result::Result<reqwest::Response, String> {
    let mut request = client.post(url).json(payload);
    if !route.key.is_empty() {
        request = request.bearer_auth(&route.key);
    }
    if let Some(accept) = headers.get(header::ACCEPT) {
        request = request.header(header::ACCEPT, accept);
    }
    match tokio::time::timeout(
        Duration::from_secs(45),
        gateway.paths.send(&route.id, client, request, chat_api),
    )
    .await
    {
        Ok(Ok(response)) => Ok(response),
        failure => Err(network_reason(
            failure.as_ref().ok().and_then(|r| r.as_ref().err()),
        )),
    }
}

fn read_inline_video_spans(
    spans: &[(usize, Arc<codex_link::video::Clip>)],
) -> Option<Vec<(usize, &'static str, Vec<u8>)>> {
    let total: u64 = spans.iter().map(|(_, c)| c.size()).sum();
    if total == 0 || total > codex_link::video::MAX_INLINE_VIDEO_BYTES {
        return None;
    }
    let mut out = Vec::with_capacity(spans.len());
    for (idx, clip) in spans {
        out.push((*idx, clip.mime(), clip.read_bytes()?));
    }
    Some(out)
}

fn error(status: StatusCode, message: &str) -> Response {
    (
        status,
        Json(json!({"error":{"message":message,"type":"gateway_error"}})),
    )
        .into_response()
}

async fn models(State(gateway): State<Gateway>, headers: HeaderMap) -> Response {
    if !gateway.authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let ids = gateway.inner.lock().unwrap().settings.models();
    let data: Vec<_> = ids
        .iter()
        .map(|id| json!({"id":id,"object":"model"}))
        .collect();
    Json(json!({"data":data, "object":"list"})).into_response()
}

async fn respond(State(gateway): State<Gateway>, headers: HeaderMap, bytes: Bytes) -> Response {
    if !gateway.authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let Ok(mut body) = serde_json::from_slice::<Value>(&bytes) else {
        return error(StatusCode::BAD_REQUEST, crate::i18n::text("无效的 JSON"));
    };
    codex_link::voice::restore(&mut body);
    let video_spans = codex_link::video::find_registered_spans(&body);
    let Some(alias) = body["model"].as_str() else {
        return error(StatusCode::BAD_REQUEST, crate::i18n::text("未指定模型"));
    };
    let routes = {
        let mut state = gateway.inner.lock().unwrap();
        let routes = state.routes(alias);
        if routes.is_empty() {
            return state.unavailable(alias);
        }
        routes
    };
    let mut last_status = StatusCode::SERVICE_UNAVAILABLE;
    let mut last_protocol = "";
    let mut reason = String::new();
    for mut group in routes {
        let start = gateway
            .inner
            .lock()
            .unwrap()
            .next(&group[0].id, group.len());
        group.rotate_left(start);
        for route in group {
            last_protocol = route.protocol();
            body["model"] = json!(route.model);
            let Ok(client) = gateway.clients.for_url(&route.url) else {
                last_status = StatusCode::BAD_GATEWAY;
                reason = diagnostic("URL", "供应商地址无效", "Invalid provider URL");
                break;
            };
            let fallback_body = body.clone();
            let mut active_body = body.clone();
            let mut used_native_video = false;
            let mut used_video_file_id = false;
            if !video_spans.is_empty() {
                if !route.chat_api && codex_link::video::supports_responses_video_read(&route.model)
                {
                    let mut uploaded = Vec::with_capacity(video_spans.len());
                    for (idx, clip) in &video_spans {
                        if let Some(raw) = clip.read_bytes()
                            && let Some(fid) = upload_user_data_file(
                                &client,
                                &route,
                                clip.name(),
                                clip.mime(),
                                &raw,
                            )
                            .await
                        {
                            uploaded.push((*idx, fid));
                        } else {
                            uploaded.clear();
                            break;
                        }
                    }
                    if uploaded.len() == video_spans.len()
                        && codex_link::video::inject_spans_file_ids(&mut active_body, &uploaded)
                    {
                        used_native_video = true;
                        used_video_file_id = true;
                    }
                }
                if !used_native_video
                    && codex_link::video::supports_inline_video(&route.model)
                    && let Some(inline) = read_inline_video_spans(&video_spans)
                    && codex_link::video::inject_spans_inline(&mut active_body, &inline)
                {
                    used_native_video = true;
                }
            }

            let mut tool_names = None;
            let initial_payload = if route.chat_api {
                match crate::compat::request(&active_body) {
                    Ok((payload, names)) => {
                        tool_names = Some(names);
                        payload
                    }
                    Err(_) if used_native_video => {
                        active_body = fallback_body.clone();
                        used_native_video = false;
                        let Ok((payload, names)) = crate::compat::request(&active_body) else {
                            reason.clear();
                            last_status = StatusCode::UNPROCESSABLE_ENTITY;
                            break;
                        };
                        tool_names = Some(names);
                        payload
                    }
                    Err(_) => {
                        // Other providers mapped to this alias may support Responses.
                        reason.clear();
                        last_status = StatusCode::UNPROCESSABLE_ENTITY;
                        break;
                    }
                }
            } else {
                active_body.clone()
            };

            let mut attempt = stats::Attempt::start(&gateway, &route);
            let started = Instant::now();
            let mut response = match send_upstream_json(
                &gateway,
                &route,
                &client,
                &headers,
                &route.url,
                &initial_payload,
                route.chat_api,
            )
            .await
            {
                Ok(response) => response,
                Err(net_reason) => {
                    reason = net_reason;
                    attempt.fail();
                    last_status = StatusCode::BAD_GATEWAY;
                    gateway.inner.lock().unwrap().record(
                        &route,
                        last_status,
                        started.elapsed(),
                        30,
                        &reason,
                    );
                    break;
                }
            };

            let mut status = response.status();
            let mut err_bytes = Vec::new();
            if matches!(status.as_u16(), 400 | 415 | 422) {
                err_bytes = read_error_prefix(&mut response).await;
                if !is_non_adaptable(&err_bytes) {
                    // 1. Native video fallback: file_id -> inline -> 6-frame sheet.
                    if used_native_video {
                        if used_video_file_id
                            && !route.chat_api
                            && let Some(inline) = read_inline_video_spans(&video_spans)
                        {
                            let mut inline_body = fallback_body.clone();
                            if codex_link::video::inject_spans_inline(&mut inline_body, &inline)
                                && let Ok(retry) = send_upstream_json(
                                    &gateway,
                                    &route,
                                    &client,
                                    &headers,
                                    &route.url,
                                    &inline_body,
                                    false,
                                )
                                .await
                                && retry.status().is_success()
                            {
                                response = retry;
                                status = response.status();
                            }
                        }
                        if !status.is_success() {
                            active_body = fallback_body.clone();
                            let fb_attempt = if route.chat_api {
                                crate::compat::request(&active_body)
                                    .ok()
                                    .map(|(p, n)| (p, Some(n)))
                            } else {
                                Some((active_body.clone(), None))
                            };
                            if let Some((fb_payload, fb_names)) = fb_attempt
                                && let Ok(mut retry) = send_upstream_json(
                                    &gateway,
                                    &route,
                                    &client,
                                    &headers,
                                    &route.url,
                                    &fb_payload,
                                    route.chat_api,
                                )
                                .await
                            {
                                tool_names = fb_names;
                                status = retry.status();
                                if status.is_success() {
                                    response = retry;
                                } else {
                                    err_bytes = read_error_prefix(&mut retry).await;
                                    response = retry;
                                }
                            }
                        }
                    }

                    // 2. Flatten Codex Responses-Lite (gpt-6.3-astra additional_tools / reasoning.context).
                    if !status.is_success()
                        && !route.chat_api
                        && !is_non_adaptable(&err_bytes)
                        && codex_link::voice::has_responses_lite(&active_body)
                    {
                        let mut flattened = active_body.clone();
                        if codex_link::voice::flatten_responses_lite(&mut flattened)
                            && let Ok(mut retry) = send_upstream_json(
                                &gateway, &route, &client, &headers, &route.url, &flattened, false,
                            )
                            .await
                        {
                            if retry.status().is_success() {
                                response = retry;
                                status = response.status();
                            } else if matches!(retry.status().as_u16(), 400 | 415 | 422) {
                                active_body = flattened;
                                status = retry.status();
                                err_bytes = read_error_prefix(&mut retry).await;
                                response = retry;
                            }
                        }
                    }

                    // 3. Responses native audio adaptation: nested input_audio -> /files file_id -> flat -> /chat/completions.
                    if !status.is_success()
                        && !route.chat_api
                        && !is_non_adaptable(&err_bytes)
                        && codex_link::voice::has_input_audio(&active_body)
                    {
                        let mut nested = active_body.clone();
                        if codex_link::voice::to_nested_input_audio(&mut nested)
                            && let Ok(retry) = send_upstream_json(
                                &gateway, &route, &client, &headers, &route.url, &nested, false,
                            )
                            .await
                            && retry.status().is_success()
                        {
                            response = retry;
                            status = response.status();
                        }
                        if !status.is_success() {
                            let clips = codex_link::voice::extract_inline_audios(&active_body);
                            if !clips.is_empty() {
                                let mut uploaded = Vec::with_capacity(clips.len());
                                for clip in &clips {
                                    let name = format!("audio.{}", clip.format);
                                    if let Some(fid) = upload_user_data_file(
                                        &client,
                                        &route,
                                        &name,
                                        clip.mime,
                                        &clip.bytes,
                                    )
                                    .await
                                    {
                                        uploaded.push((clip.item_index, clip.part_index, fid));
                                    } else {
                                        uploaded.clear();
                                        break;
                                    }
                                }
                                let mut by_id = active_body.clone();
                                if uploaded.len() == clips.len()
                                    && codex_link::voice::apply_audio_file_ids(
                                        &mut by_id, &uploaded,
                                    )
                                    && let Ok(retry) = send_upstream_json(
                                        &gateway, &route, &client, &headers, &route.url, &by_id,
                                        false,
                                    )
                                    .await
                                    && retry.status().is_success()
                                {
                                    response = retry;
                                    status = response.status();
                                }
                            }
                        }
                        if !status.is_success() {
                            let mut flat_audio = active_body.clone();
                            if codex_link::voice::to_flat_input_audio(&mut flat_audio)
                                && let Ok(retry) = send_upstream_json(
                                    &gateway,
                                    &route,
                                    &client,
                                    &headers,
                                    &route.url,
                                    &flat_audio,
                                    false,
                                )
                                .await
                                && retry.status().is_success()
                            {
                                response = retry;
                                status = response.status();
                            }
                        }
                        if !status.is_success()
                            && let Some(chat_url) = route.chat_url.as_deref()
                            && let Ok((chat_payload, chat_names)) =
                                crate::compat::request(&active_body)
                            && let Ok(retry) = send_upstream_json(
                                &gateway,
                                &route,
                                &client,
                                &headers,
                                chat_url,
                                &chat_payload,
                                true,
                            )
                            .await
                            && retry.status().is_success()
                        {
                            tool_names = Some(chat_names);
                            response = retry;
                            status = response.status();
                        }
                    }
                }
            } else if !status.is_success() {
                err_bytes = read_error_prefix(&mut response).await;
            }

            attempt.headers(started.elapsed(), status);
            let retry = response
                .headers()
                .get(header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.parse().ok())
                .unwrap_or(45);
            reason = if status.is_success() {
                String::new()
            } else {
                classify_upstream(status.as_u16(), &err_bytes)
            };
            gateway
                .inner
                .lock()
                .unwrap()
                .record(&route, status, started.elapsed(), retry, &reason);
            last_status = status;
            if status.is_server_error() || status.as_u16() == 408 {
                break;
            }
            if matches!(status.as_u16(), 401 | 402 | 403 | 429) {
                continue;
            }
            if !status.is_success() {
                return error(
                    status,
                    &format!("{last_protocol} · HTTP {status} · {reason}"),
                );
            }
            if let Some(names) = tool_names {
                return attempt.observe(crate::compat::stream(response, names), true);
            }
            let mut outgoing = Response::builder().status(status);
            for name in [
                header::CONTENT_TYPE,
                header::CACHE_CONTROL,
                header::CONTENT_ENCODING,
            ] {
                if let Some(value) = response.headers().get(&name) {
                    outgoing = outgoing.header(name, value);
                }
            }
            let outgoing = outgoing
                .body(Body::from_stream(response.bytes_stream()))
                .unwrap();
            return attempt.observe(outgoing, body["stream"] == true);
        }
    }
    if last_status == StatusCode::UNPROCESSABLE_ENTITY && reason.is_empty() {
        return error(
            last_status,
            crate::i18n::text("当前输入需要 Responses 协议"),
        );
    }
    error(
        last_status,
        &format!("{last_protocol} · HTTP {last_status} · {reason}"),
    )
}

#[cfg(test)]
#[test]
fn weighted_rotation_is_per_alias_and_skips_unavailable_providers() {
    use crate::config::{Mapping, Provider};
    let mut state = RouterState::default();
    state.settings.strategy = Strategy::WeightedRoundRobin;
    for (name, weight, key_count) in [("a", 3, 1), ("b", 1, 3)] {
        state.settings.providers.push(Provider {
            id: name.into(),
            name: name.into(),
            base: "https://example.com/v1".into(),
            weight,
            models: vec![Mapping::parse("one"), Mapping::parse("two")],
            keys: vec![String::new(); key_count],
            ..Default::default()
        });
    }
    let mut count = 0;
    for _ in 0..20 {
        let groups = state.routes("one");
        assert_eq!(groups.len(), 2);
        if groups[0][0].id == "a" {
            count += 1;
        }
    }
    assert_eq!(count, 15);
    assert_eq!(state.routes("two")[0][0].id, "a");
    state
        .down
        .insert("a".into(), Instant::now() + Duration::from_secs(10));
    assert_eq!(state.routes("one")[0][0].id, "b");
    let id = uuid::Uuid::new_v4().to_string();
    state.settings.providers[0].id.clone_from(&id);
    let qualified = format!("cpx-{id}/one");
    let routes = state.routes(&qualified);
    assert_eq!(routes.len(), 1);
    assert_eq!(routes[0][0].id, id);
    assert_eq!(routes[0][0].model, "one");
    state.settings.providers[0].enabled = false;
    assert!(state.routes(&qualified).is_empty());
    assert_eq!(state.routes("one")[0][0].id, "b");
}

#[cfg(test)]
mod multimodal_tests {
    use super::*;
    use crate::config::{Mapping, Provider};
    use axum::{Router, body::Bytes, http::StatusCode, routing::post};
    use std::sync::atomic::{AtomicUsize, Ordering};

    async fn start_gateway(
        base: String,
        model: &str,
    ) -> (String, String, tokio::task::JoinHandle<()>) {
        let mut settings = Settings::default();
        settings.providers.push(Provider {
            id: "mock".into(),
            name: "Mock".into(),
            enabled: true,
            base,
            chat_api: false,
            weight: 1,
            keys: vec!["sk-test-key".into()],
            models: vec![Mapping::parse(model)],
        });
        let gw = Gateway::new(settings).unwrap();
        let token = gw.token.clone();
        let (addr, task) = gw.serve().await.unwrap();
        (addr, token, task)
    }

    #[tokio::test]
    async fn astra_responses_lite_and_nested_audio_auto_adapt() {
        let seen_nested = Arc::new(AtomicUsize::new(0));
        let flag = seen_nested.clone();
        let upstream = Router::new().route(
            "/v1/responses",
            post(move |bytes: Bytes| {
                let flag = flag.clone();
                async move {
                    let v: Value = serde_json::from_slice(&bytes).unwrap();
                    let has_additional = v["input"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|i| i["type"] == "additional_tools");
                    if has_additional || v["reasoning"].get("context").is_some() {
                        return (
                            StatusCode::BAD_REQUEST,
                            Json(json!({"error":{"message":"unsupported additional_tools"}})),
                        )
                            .into_response();
                    }
                    let nested = v["input"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter_map(|i| i["content"].as_array())
                        .flatten()
                        .any(|p| p["type"] == "input_audio" && p["input_audio"]["format"] == "wav");
                    if !nested {
                        return (
                            StatusCode::BAD_REQUEST,
                            Json(json!({"error":{"message":"Unknown parameter: audio_url"}})),
                        )
                            .into_response();
                    }
                    flag.fetch_add(1, Ordering::SeqCst);
                    (
                        StatusCode::OK,
                        [(header::CONTENT_TYPE, "text/event-stream")],
                        "event: response.completed\ndata: {\"type\":\"response.completed\"}\n\n",
                    )
                        .into_response()
                }
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let up_base = format!("http://{}/v1", listener.local_addr().unwrap());
        let up_task = tokio::spawn(async move { axum::serve(listener, upstream).await.unwrap() });
        let (gw_addr, token, gw_task) = start_gateway(up_base, "gpt-6.3-astra").await;

        let req_body = json!({
            "model": "gpt-6.3-astra",
            "stream": true,
            "reasoning": {"effort": "low", "context": "all_turns"},
            "input": [
                {"type": "additional_tools", "id": "at_1", "role": "developer", "tools": [
                    {"type": "namespace", "name": "functions", "tools": [{"type": "function", "name": "ping", "parameters": {"type": "object"}}]}
                ]},
                {"type": "message", "role": "user", "content": [
                    {"type": "input_audio", "audio_url": "data:audio/wav;base64,UklGRg=="}
                ]}
            ]
        });
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let resp = client
            .post(format!("{gw_addr}/responses"))
            .bearer_auth(&token)
            .json(&req_body)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(seen_nested.load(Ordering::SeqCst), 1);
        gw_task.abort();
        up_task.abort();
    }

    #[tokio::test]
    async fn astra_native_video_uploads_file_id_and_falls_back_to_frames_on_rejection() {
        let dir = tempfile::tempdir().unwrap();
        let sheet = dir.path().join("frames-test.jpg");
        let movie = dir.path().join("demo.mp4");
        std::fs::write(&sheet, b"\xff\xd8\xff\xd9").unwrap();
        std::fs::write(&movie, b"\x00\x00\x00\x18ftypmp42\x00\x00\x00\x00mp42isom").unwrap();
        let _clip = codex_link::video::Clip::register(
            sheet.to_str().unwrap(),
            movie.to_str().unwrap(),
            None,
        )
        .unwrap();

        // Case 1: Upstream accepts /v1/files + input_video_reference + video_read tool.
        let saw_video_read = Arc::new(AtomicUsize::new(0));
        let flag = saw_video_read.clone();
        let upstream_ok = Router::new()
            .route(
                "/v1/files",
                post(|bytes: Bytes| async move {
                    let s = String::from_utf8_lossy(&bytes);
                    assert!(s.contains("name=\"purpose\"\r\n\r\nuser_data"));
                    assert!(s.contains("ftypmp42"));
                    Json(json!({"id": "file-video-99"}))
                }),
            )
            .route(
                "/v1/responses",
                post(move |bytes: Bytes| {
                    let flag = flag.clone();
                    async move {
                        let v: Value = serde_json::from_slice(&bytes).unwrap();
                        let has_tool = v["tools"].as_array().is_some_and(|t| {
                            t.iter()
                                .any(|x| x["type"] == "video_read" && x["execution"] == "server")
                        });
                        let has_ref = v["input"][0]["content"].as_array().is_some_and(|c| {
                            c.iter().any(|p| {
                                p["type"] == "input_video_reference"
                                    && p["execution"] == "server"
                                    && p["file_id"] == "file-video-99"
                            })
                        });
                        if has_tool && has_ref {
                            flag.fetch_add(1, Ordering::SeqCst);
                            return (StatusCode::OK, "ok").into_response();
                        }
                        StatusCode::BAD_REQUEST.into_response()
                    }
                }),
            );
        let l1 = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base1 = format!("http://{}/v1", l1.local_addr().unwrap());
        let t1 = tokio::spawn(async move { axum::serve(l1, upstream_ok).await.unwrap() });
        let (gw1, tok1, gt1) = start_gateway(base1, "gpt-6.3-astra").await;
        let req_body = json!({
            "model": "gpt-6.3-astra",
            "stream": false,
            "input": [{
                "type": "message",
                "role": "user",
                "content": [
                    {"type": "input_text", "text": format!("<image name=[Image #1] path=\"{}\">", sheet.display())},
                    {"type": "input_image", "image_url": "data:image/jpeg;base64,/9j/"},
                    {"type": "input_text", "text": "</image>"},
                    {"type": "input_text", "text": "describe this video"}
                ]
            }]
        });
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let r1 = client
            .post(format!("{gw1}/responses"))
            .bearer_auth(&tok1)
            .json(&req_body)
            .send()
            .await
            .unwrap();
        assert_eq!(r1.status(), StatusCode::OK);
        assert_eq!(saw_video_read.load(Ordering::SeqCst), 1);
        gt1.abort();
        t1.abort();

        // Case 2: Upstream rejects video_read and inline input_video -> transparently falls back to input_image frames!
        let saw_fallback = Arc::new(AtomicUsize::new(0));
        let flag2 = saw_fallback.clone();
        let upstream_fb = Router::new()
            .route("/v1/files", post(|| async { StatusCode::NOT_FOUND }))
            .route(
                "/v1/responses",
                post(move |bytes: Bytes| {
                    let flag2 = flag2.clone();
                    async move {
                        let v: Value = serde_json::from_slice(&bytes).unwrap();
                        let parts = v["input"][0]["content"].as_array().unwrap();
                        if parts.iter().any(|p| p["type"] == "input_video") {
                            return (
                                StatusCode::BAD_REQUEST,
                                Json(json!({"error":{"message":"input_video unsupported"}})),
                            )
                                .into_response();
                        }
                        if parts.iter().any(|p| p["type"] == "input_image") {
                            flag2.fetch_add(1, Ordering::SeqCst);
                            return (StatusCode::OK, "fallback-ok").into_response();
                        }
                        StatusCode::BAD_REQUEST.into_response()
                    }
                }),
            );
        let l2 = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base2 = format!("http://{}/v1", l2.local_addr().unwrap());
        let t2 = tokio::spawn(async move { axum::serve(l2, upstream_fb).await.unwrap() });
        let (gw2, tok2, gt2) = start_gateway(base2, "gpt-6.3-astra").await;
        let r2 = client
            .post(format!("{gw2}/responses"))
            .bearer_auth(&tok2)
            .json(&req_body)
            .send()
            .await
            .unwrap();
        assert_eq!(r2.status(), StatusCode::OK);
        assert_eq!(saw_fallback.load(Ordering::SeqCst), 1);
        gt2.abort();
        t2.abort();
    }

    #[tokio::test]
    async fn responses_audio_falls_back_to_files_id_and_chat_completions() {
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let req_body = json!({
            "model": "gpt-6.3-astra",
            "stream": true,
            "input": [{
                "type": "message",
                "role": "user",
                "content": [
                    {"type": "input_audio", "audio_url": "data:audio/wav;base64,UklGRg=="}
                ]
            }]
        });

        // Case 1: Responses accepts audio only via /v1/files file_id.
        let saw_file_id = Arc::new(AtomicUsize::new(0));
        let f1 = saw_file_id.clone();
        let up_files = Router::new()
            .route("/v1/files", post(|| async { Json(json!({"id": "file-audio-77"})) }))
            .route(
                "/v1/responses",
                post(move |bytes: Bytes| {
                    let f1 = f1.clone();
                    async move {
                        let v: Value = serde_json::from_slice(&bytes).unwrap();
                        if v["input"][0]["content"][0]["file_id"] == "file-audio-77" {
                            f1.fetch_add(1, Ordering::SeqCst);
                            return (
                                StatusCode::OK,
                                [(header::CONTENT_TYPE, "text/event-stream")],
                                "event: response.completed\ndata: {\"type\":\"response.completed\"}\n\n",
                            )
                                .into_response();
                        }
                        (
                            StatusCode::BAD_REQUEST,
                            Json(json!({"error":{"message":"use file_id"}})),
                        )
                            .into_response()
                    }
                }),
            );
        let l1 = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let b1 = format!("http://{}/v1", l1.local_addr().unwrap());
        let t1 = tokio::spawn(async move { axum::serve(l1, up_files).await.unwrap() });
        let (gw1, tok1, gt1) = start_gateway(b1, "gpt-6.3-astra").await;
        let r1 = client
            .post(format!("{gw1}/responses"))
            .bearer_auth(&tok1)
            .json(&req_body)
            .send()
            .await
            .unwrap();
        assert_eq!(r1.status(), StatusCode::OK);
        assert_eq!(saw_file_id.load(Ordering::SeqCst), 1);
        gt1.abort();
        t1.abort();

        // Case 2: /v1/responses rejects input_audio completely -> adapts to /v1/chat/completions!
        let saw_chat = Arc::new(AtomicUsize::new(0));
        let f2 = saw_chat.clone();
        let up_chat = Router::new()
            .route("/v1/files", post(|| async { StatusCode::NOT_FOUND }))
            .route(
                "/v1/responses",
                post(|| async {
                    (
                        StatusCode::BAD_REQUEST,
                        Json(json!({"error":{"message":"Invalid value: 'input_audio'"}})),
                    )
                }),
            )
            .route(
                "/v1/chat/completions",
                post(move |bytes: Bytes| {
                    let f2 = f2.clone();
                    async move {
                        let v: Value = serde_json::from_slice(&bytes).unwrap();
                        assert_eq!(v["messages"][0]["content"][0]["input_audio"]["format"], "wav");
                        f2.fetch_add(1, Ordering::SeqCst);
                        let sse = "data: {\"choices\":[{\"delta\":{\"content\":\"heard you\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
                        (
                            StatusCode::OK,
                            [(header::CONTENT_TYPE, "text/event-stream")],
                            sse,
                        )
                            .into_response()
                    }
                }),
            );
        let l2 = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let b2 = format!("http://{}/v1", l2.local_addr().unwrap());
        let t2 = tokio::spawn(async move { axum::serve(l2, up_chat).await.unwrap() });
        let (gw2, tok2, gt2) = start_gateway(b2, "gpt-6.3-astra").await;
        let r2 = client
            .post(format!("{gw2}/responses"))
            .bearer_auth(&tok2)
            .json(&req_body)
            .send()
            .await
            .unwrap();
        assert_eq!(r2.status(), StatusCode::OK);
        let text = r2.text().await.unwrap();
        assert!(text.contains("heard you"));
        assert!(text.contains("response.completed"));
        assert_eq!(saw_chat.load(Ordering::SeqCst), 1);
        gt2.abort();
        t2.abort();
    }
}
