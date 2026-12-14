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
use reqwest::Client;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::net::TcpListener;

pub(crate) mod stats;

#[derive(Clone)]
pub struct Gateway {
    inner: Arc<Mutex<RouterState>>,
    stats: Arc<Mutex<stats::Book>>,
    client: Client,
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

// A root-only Chat Completions base can expose /chat/completions (some
// native APIs) or /v1/chat/completions (OpenAI-compatible gateways).
// Only a missing endpoint may trigger a second, same-origin attempt. Never
// replay on timeout, authentication, rate limit or an ambiguous server error.
async fn send_upstream(
    client: &Client,
    request: reqwest::RequestBuilder,
    chat: bool,
) -> reqwest::Result<reqwest::Response> {
    let request = request.build()?;
    let alternative = if chat && matches!(request.url().path(), "/chat/completions" | "/models") {
        request.try_clone().map(|mut alt| {
            let path = format!("/v1{}", alt.url().path());
            alt.url_mut().set_path(&path);
            alt
        })
    } else {
        None
    };
    let original = client.execute(request).await?;
    if matches!(
        original.status(),
        StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED
    ) && let Some(alt) = alternative
    {
        drop(original);
        return client.execute(alt).await;
    }
    Ok(original)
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

    fn record(&mut self, route: &Route, status: StatusCode, elapsed: Duration, retry: u64) {
        if route.generation != self.generation {
            return;
        }
        self.recent.push_front(format!(
            "{}  ·  {}  ·  {}  ·  Key {}  ·  {}  ·  {} ms",
            route.protocol(),
            route.name,
            route.model,
            route.slot + 1,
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
            client: Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(Duration::from_secs(8))
                .read_timeout(Duration::from_secs(120))
                .build()?,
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
        let mut request = self
            .client
            .get(provider.endpoint("models")?)
            .timeout(Duration::from_secs(15));
        if let Some(key) = provider.keys.first().filter(|key| !key.is_empty()) {
            request = request.bearer_auth(key);
        }
        let mut response = send_upstream(&self.client, request, provider.chat_api)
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
        Ok(models)
    }
}

fn upstream_reason(protocol: &str, status: StatusCode) -> String {
    let (zh, en) = match status.as_u16() {
        401 | 403 => (
            "请检查供应商密钥和模型权限",
            "Check the provider key and model access",
        ),
        402 => ("请检查供应商余额", "Check the provider balance"),
        404 | 405 => (
            "请检查供应商基础地址和上游模型名",
            "Check the provider base URL and upstream model ID",
        ),
        429 => (
            "供应商限流，请稍后重试",
            "Provider rate limit reached. Try again later",
        ),
        500..=599 | 408 => (
            "上游连接失败或服务暂不可用",
            "Upstream connection failed or service unavailable",
        ),
        _ => (
            "上游拒绝请求，请检查模型、协议及请求参数",
            "Check the model, protocol and request parameters",
        ),
    };
    format!(
        "{protocol} · HTTP {} · {}",
        status.as_u16(),
        if crate::i18n::english() { en } else { zh }
    )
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
            let mut request = gateway.client.post(&route.url);
            let mut tool_names = None;
            if route.chat_api {
                let Ok((payload, names)) = crate::compat::request(&body) else {
                    // Other providers mapped to this alias may support Responses.
                    last_status = StatusCode::UNPROCESSABLE_ENTITY;
                    break;
                };
                tool_names = Some(names);
                request = request.json(&payload);
            } else {
                request = request.json(&body);
            }
            if !route.key.is_empty() {
                request = request.bearer_auth(&route.key);
            }
            if let Some(accept) = headers.get(header::ACCEPT) {
                request = request.header(header::ACCEPT, accept);
            }
            let mut attempt = stats::Attempt::start(&gateway, &route);
            let started = Instant::now();
            let upstream = tokio::time::timeout(
                Duration::from_secs(45),
                send_upstream(&gateway.client, request, route.chat_api),
            )
            .await;
            let response = match upstream {
                Ok(Ok(response)) => response,
                _ => {
                    attempt.fail();
                    last_status = StatusCode::BAD_GATEWAY;
                    gateway.inner.lock().unwrap().record(
                        &route,
                        last_status,
                        started.elapsed(),
                        30,
                    );
                    break;
                }
            };
            let status = response.status();
            attempt.headers(started.elapsed(), status);
            let retry = response
                .headers()
                .get(header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.parse().ok())
                .unwrap_or(45);
            gateway
                .inner
                .lock()
                .unwrap()
                .record(&route, status, started.elapsed(), retry);
            last_status = status;
            if status.is_server_error() || status.as_u16() == 408 {
                break;
            }
            if matches!(status.as_u16(), 401 | 402 | 403 | 429) {
                continue;
            }
            if !status.is_success() {
                return error(status, &upstream_reason(route.protocol(), status));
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
    if last_status == StatusCode::UNPROCESSABLE_ENTITY {
        return error(
            last_status,
            crate::i18n::text("当前输入需要 Responses 协议"),
        );
    }
    error(last_status, &upstream_reason(last_protocol, last_status))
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
