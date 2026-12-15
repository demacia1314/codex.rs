use super::{
    config::{Provider, Settings, Strategy},
    engine::{Engine, thread_params, turn_params},
    gateway::Gateway,
};
use axum::{
    Json, Router,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde_json::{Value, json};
use std::time::Duration;

#[test]
fn legacy_engine_override_is_discarded() {
    let old = json!({"engine":"C:\\not-an-engine.exe","dark":true,"model":"example"});
    let settings: Settings = serde_json::from_value(old).unwrap();
    assert!(settings.dark);
    assert_eq!(settings.model, "example");
    assert!(
        serde_json::to_value(settings)
            .unwrap()
            .get("engine")
            .is_none()
    );
}

#[test]
fn browser_sign_in_only_accepts_the_expected_origin() {
    assert!(crate::chat::valid_login_url(
        "https://auth.openai.com/oauth/authorize"
    ));
    for url in [
        "http://auth.openai.com/",
        "https://auth.openai.com.example.org/",
        "https://auth.openai.com:8080/",
        "https://other.example@auth.openai.com/",
        "file:///untrusted",
    ] {
        assert!(!crate::chat::valid_login_url(url));
    }
}

#[tokio::test]
async fn isolated_login_handles_reserved_ports_or_cancels_browser_flow() {
    let (_, gateway) = fixture(&[&["live"]], Strategy::Priority).await;
    let home = tempfile::tempdir().unwrap();
    let mut chat = crate::chat::Chat::with_engine(
        Engine::launch(Default::default(), gateway, Some(home.path().into())),
        &Settings::default(),
    );
    assert!(chat.waiting("initialize") && !chat.ready);
    settle(&mut chat, |chat| chat.ready).await;
    assert!(!chat.waiting("initialize"));
    let reserved = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 1455))
        .is_err_and(|error| error.kind() == std::io::ErrorKind::PermissionDenied);
    chat.rpc("account/login/start", json!({"type":"chatgpt"}));
    let ctx = eframe::egui::Context::default();
    tokio::time::timeout(Duration::from_secs(15), async {
        while chat.waiting("account/login/start") {
            chat.poll(&ctx);
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    if reserved {
        assert_eq!(
            chat.error,
            crate::i18n::text("登录回调端口不可用，请改用设备码登录。")
        );
        assert!(chat.login.is_none() && chat.ready);
    } else {
        let login = chat.login.as_ref().expect("browser login is available");
        chat.rpc("account/login/cancel", json!({"loginId":login.id}));
        settle(&mut chat, |chat| !chat.waiting("account/login/cancel")).await;
        assert!(chat.login.is_none());
    }
}

#[test]
fn device_sign_in_keeps_the_code_separate_from_the_link() {
    let mut response = json!({"type":"chatgptDeviceCode","loginId":"test","userCode":"fixture","verificationUrl":"https://auth.openai.com/codex/device"});
    let login = crate::chat::Login::parse(&response).unwrap();
    assert_eq!(login.code.as_deref(), Some("fixture"));
    assert!(!login.url.contains("fixture"));
    response["verificationUrl"] = json!("https://example.org/");
    assert!(crate::chat::Login::parse(&response).is_none());
}

#[test]
fn compatible_route_keeps_tool_and_reasoning_controls() {
    let mut body = json!({"model":"example","input":"test","tools":[{"type":"function","name":"lookup","strict":true,"parameters":{"type":"object"}}],"tool_choice":{"type":"function","name":"lookup"},"parallel_tool_calls":false,"reasoning":{"effort":"ultra"},"max_output_tokens":512,"text":{"format":{"type":"json_schema","name":"status","schema":{"type":"object"}}}});
    let (converted, _) = crate::compat::request(&body).unwrap();
    assert_eq!(converted["tool_choice"]["function"]["name"], "lookup");
    assert_eq!(converted["tools"][0]["function"]["strict"], true);
    assert_eq!(converted["parallel_tool_calls"], false);
    assert_eq!(converted["stream_options"]["include_usage"], true);
    assert_eq!(converted["reasoning_effort"], "ultra");
    assert_eq!(converted["max_completion_tokens"], 512);
    assert_eq!(
        converted["response_format"]["json_schema"]["name"],
        "status"
    );
    body["tool_choice"]["name"] = json!("missing");
    assert!(crate::compat::request(&body).is_err());
}

async fn mock(headers: HeaderMap, Json(body): Json<Value>) -> Response {
    if body["input"].to_string().contains("queue-delay-fixture") {
        tokio::time::sleep(Duration::from_millis(1700)).await;
    }
    if headers["authorization"] == "Bearer cold" {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    }
    if headers["authorization"] == "Bearer down" {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    if body["model"] != "mock-v1" {
        return StatusCode::BAD_REQUEST.into_response();
    }
    if body["stream"] != true {
        return Json(json!({"key":headers["authorization"].to_str().unwrap()})).into_response();
    }
    let input = body["input"].as_array().unwrap();
    let user_text = input
        .iter()
        .rev()
        .find(|v| v["role"] == "user")
        .map(Value::to_string)
        .unwrap_or_default();
    if user_text.contains("explicit-second-provider") && headers["authorization"] != "Bearer second"
    {
        return StatusCode::BAD_REQUEST.into_response();
    }
    if user_text.contains("input_image")
        && !input.iter().any(|v| v["type"] == "image_generation_call")
    {
        let item = json!({"type":"image_generation_call","id":"ig_fixture","status":"completed","result":"iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="});
        return mock_sse(&[
            json!({"type":"response.created","response":{"id":"resp_image","status":"in_progress"}}),
            json!({"type":"response.output_item.done","output_index":0,"item":item}),
            json!({"type":"response.completed","response":{"id":"resp_image","status":"completed","output":[item]}}),
        ]);
    }
    if user_text.contains("hold-background-process-091")
        && !input.iter().any(|v| v["call_id"] == "held_terminal")
    {
        let tools = body["tools"].as_array().unwrap();
        let mut call = json!({"type":"function_call","id":"fc_hold","call_id":"held_terminal",
            "name":"exec_command","arguments":json!({"cmd":"Start-Sleep -Seconds 19","yield_time_ms":10000}).to_string()});
        if let Some(ns) = tools.iter().find(|v| {
            v["tools"]
                .as_array()
                .is_some_and(|group| group.iter().any(|t| t["name"] == "exec_command"))
        }) {
            call["namespace"] = ns["name"].clone();
        }
        return mock_sse(&[
            json!({"type":"response.created","response":{"id":"resp_hold","status":"in_progress"}}),
            json!({"type":"response.output_item.added","output_index":0,"item":call}),
            json!({"type":"response.output_item.done","output_index":0,"item":call}),
            json!({"type":"response.completed","response":{"id":"resp_hold","status":"completed","output":[call]}}),
        ]);
    }
    if user_text.contains("spawn-fixture-worker")
        && !input.iter().any(|v| v["call_id"] == "agent_fixture")
    {
        let tools = body["tools"].as_array().unwrap();
        let namespace = tools.iter().find(|v| {
            v["tools"]
                .as_array()
                .is_some_and(|items| items.iter().any(|tool| tool["name"] == "spawn_agent"))
        });
        let mut call = json!({"type":"function_call","id":"fc_spawn","call_id":"agent_fixture",
            "name":"spawn_agent","arguments":json!({"task_name":"example","message":"child-fixture-task","fork_turns":"none"}).to_string()});
        if let Some(ns) = namespace {
            call["namespace"] = ns["name"].clone();
        } else {
            assert!(
                tools.iter().any(|tool| tool["name"] == "spawn_agent"),
                "missing built-in spawn_agent"
            );
        }
        return mock_sse(&[
            json!({"type":"response.created","response":{"id":"resp_spawn","status":"in_progress"}}),
            json!({"type":"response.output_item.added","output_index":0,"item":call}),
            json!({"type":"response.output_item.done","output_index":0,"item":call}),
            json!({"type":"response.completed","response":{"id":"resp_spawn","status":"completed","output":[call]}}),
        ]);
    }
    if user_text.contains("summary-fixture") {
        let item = json!({"id":"rs_public","type":"reasoning","summary":[{"type":"summary_text","text":"Inspecting files"}]});
        let answer = json!({"id":"msg_done","type":"message","role":"assistant","content":[{"type":"output_text","text":"Complete"}]});
        return mock_sse(&[
            json!({"type":"response.created","response":{"id":"resp_summary","status":"in_progress"}}),
            json!({"type":"response.output_item.added","output_index":0,"item":{"id":"rs_public","type":"reasoning","summary":[]}}),
            json!({"type":"response.reasoning_summary_part.added","item_id":"rs_public","output_index":0,"summary_index":0,"part":{"type":"summary_text","text":""}}),
            json!({"type":"response.reasoning_summary_text.delta","item_id":"rs_public","output_index":0,"summary_index":0,"delta":"Inspecting files"}),
            json!({"type":"response.output_item.done","output_index":0,"item":item}),
            json!({"type":"response.output_item.added","output_index":1,"item":answer}),
            json!({"type":"response.output_item.done","output_index":1,"item":answer}),
            json!({"type":"response.completed","response":{"id":"resp_summary","status":"completed","output":[item,answer]}}),
        ]);
    }
    if body["input"].to_string().contains("fixture-model-call") {
        let completed = body["input"].as_array().unwrap().iter().find(|item| {
            item["type"] == "function_call_output" && item["call_id"] == "call_fixture"
        });
        if let Some(item) = completed {
            assert!(
                item["output"].to_string().contains("echo-model-roundtrip"),
                "{item}"
            );
        } else {
            assert!(
                body["tools"].as_array().unwrap().iter().any(
                    |item| item["name"] == "mcp__fixture" && item["tools"][0]["name"] == "echo"
                )
            );
            let call = json!({"type":"function_call","id":"fc_fixture","call_id":"call_fixture","namespace":"mcp__fixture","name":"echo","arguments":r#"{"message":"echo-model-roundtrip"}"#});
            let chunks = [
                json!({"type":"response.created","response":{"id":"resp_fixture","status":"in_progress"}}),
                json!({"type":"response.output_item.added","output_index":0,"item":call}),
                json!({"type":"response.output_item.done","output_index":0,"item":call}),
                json!({"type":"response.completed","response":{"id":"resp_fixture","status":"completed","output":[call]}}),
            ];
            return mock_sse(&chunks);
        }
    }
    let item = json!({"id":"msg_mock","type":"message","role":"assistant","content":[{"type":"output_text","text":"Hello native"}]});
    let events = [
        json!({"type":"response.created","response":{"id":"resp_local","status":"in_progress"}}),
        json!({"type":"response.output_item.added","output_index":0,"item":{"id":"msg_mock","type":"message","role":"assistant","content":[]}}),
        json!({"type":"response.output_text.delta","item_id":"msg_mock","output_index":0,"content_index":0,"delta":"Hello native"}),
        json!({"type":"response.output_item.done","output_index":0,"item":item}),
        json!({"type":"response.completed","response":{"id":"resp_local","status":"completed","output":[item],"usage":{"input_tokens":10,"output_tokens":2,"total_tokens":12}}}),
    ];
    mock_sse(&events)
}

fn mock_sse(events: &[Value]) -> Response {
    let sse: String = events
        .iter()
        .map(|event| {
            format!(
                "event: {}\ndata: {event}\n\n",
                event["type"].as_str().unwrap()
            )
        })
        .collect();
    ([("content-type", "text/event-stream")], sse).into_response()
}

async fn fixture(keys: &[&[&str]], strategy: Strategy) -> (Settings, Gateway) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let app = Router::new()
        .route("/v1/responses", post(mock))
        .route("/v1/chat/completions", post(mock_chat))
        .route(
            "/v1/models",
            get(|| async { Json(json!({"data":[{"id":"mock-v1"}]})) }),
        );
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let settings = Settings {
        strategy,
        providers: keys
            .iter()
            .enumerate()
            .map(|(index, keys)| Provider {
                name: format!("test{index}"),
                base: base.clone(),
                models: vec![crate::config::Mapping::parse("native-test=mock-v1")],
                keys: keys.iter().map(|key| key.to_string()).collect(),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    settings.validate().unwrap();
    let gateway = Gateway::new(settings.clone()).unwrap();
    (settings, gateway)
}

async fn mock_chat(Json(payload): Json<Value>) -> Response {
    if payload["model"] != "mock-v1" || payload["stream"] != true {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let completed = payload["messages"]
        .as_array()
        .unwrap()
        .iter()
        .any(|message| message["role"] == "tool" && message["tool_call_id"] == "call_test");
    let mcp = payload["messages"]
        .to_string()
        .contains("fixture-model-call");
    let chunks = if completed {
        if mcp {
            let messages = payload["messages"].as_array().unwrap();
            assert!(messages.iter().any(
                |message| message["tool_calls"][0]["function"]["name"] == "mcp__fixture__echo"
            ));
            assert!(messages.iter().any(|message| {
                message["role"] == "tool"
                    && message["content"]
                        .to_string()
                        .contains("echo-model-roundtrip")
            }));
        }
        vec![
            json!({"delta":{"content":"测试"}}),
            json!({"delta":{"content":"成功"},"finish_reason":"stop"}),
        ]
    } else if mcp {
        assert!(
            payload["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|tool| tool["function"]["name"] == "mcp__fixture__echo")
        );
        vec![
            json!({"delta":{"tool_calls":[{"index":0,"id":"call_test","type":"function","function":{"name":"mcp__fixture__echo","arguments":r#"{"message":"echo-model-roundtrip"}"#}}]},"finish_reason":"tool_calls"}),
        ]
    } else {
        let tools = payload["tools"].as_array().unwrap();
        if !tools
            .iter()
            .any(|tool| tool["function"]["name"] == "list_agent_models")
        {
            return StatusCode::UNPROCESSABLE_ENTITY.into_response();
        }
        vec![
            json!({"delta":{"tool_calls":[{"index":0,"id":"call_test","type":"function","function":{"name":"list_agent_models","arguments":"{"}}]}}),
            json!({"delta":{"tool_calls":[{"index":0,"function":{"arguments":"}"}}]},"finish_reason":"tool_calls"}),
        ]
    };
    let mut sse = String::new();
    for choice in chunks {
        sse.push_str(&format!("data: {}\r\n\r\n", json!({"choices":[choice]})));
    }
    sse.push_str("data: [DONE]\r\n\r\n");
    ([("content-type", "text/event-stream")], sse).into_response()
}

#[tokio::test]
async fn chat_completions_tool_roundtrip() {
    let (mut settings, gateway) = fixture(&[&["live"]], Strategy::Priority).await;
    let home = tempfile::tempdir().unwrap();
    settings.projects.push(home.path().display().to_string());
    settings.model = "native-test".into();
    settings.pool = true;
    settings.providers[0].chat_api = true;
    gateway.configure(settings.clone());
    let mut chat = crate::chat::Chat::with_engine(
        Engine::launch(
            Default::default(),
            gateway.clone(),
            Some(home.path().to_owned()),
        ),
        &settings,
    );
    settle(&mut chat, |chat| chat.ready).await;
    chat.draft = "local function test".into();
    chat.send();
    settle(&mut chat, |chat| !chat.busy).await;
    assert!(chat.entries.iter().any(|entry| entry.body == "测试成功"));
    assert_eq!(gateway.events().len(), 2);
}

#[tokio::test]
async fn save_and_use_routes_the_same_alias_only_to_the_selected_chat_endpoint() {
    // Two separate servers advertise the same alias. The Chat Completions
    // provider was added with just the origin, the API lives under /v1.
    let (mut edit, gateway) = fixture(&[&["first"]], Strategy::Priority).await;
    let (other, _) = fixture(&[&["second"]], Strategy::Priority).await;
    let mut chat_provider = other.providers[0].clone();
    chat_provider.base = chat_provider.base.trim_end_matches("/v1").to_owned();
    chat_provider.chat_api = true;
    chat_provider.name = "chat-only".into();
    let id = chat_provider.id.clone();
    assert_eq!(
        gateway.discover(chat_provider.clone()).await.unwrap(),
        ["mock-v1"]
    );
    edit.providers.push(chat_provider);
    let mut selected = Settings::default()
        .provider_changes(&edit, Some(&id))
        .unwrap();
    assert_eq!(selected.model, format!("cpx-{id}/native-test"));
    let home = tempfile::tempdir().unwrap();
    selected
        .projects
        .push(home.path().to_string_lossy().into_owned());
    gateway.configure(selected.clone());
    let mut chat = crate::chat::Chat::with_engine(
        Engine::launch(
            Default::default(),
            gateway.clone(),
            Some(home.path().into()),
        ),
        &selected,
    );
    settle(&mut chat, |c| c.ready).await;
    chat.draft = "local chat only".into();
    chat.send();
    settle(&mut chat, |c| !c.busy).await;
    assert!(
        chat.entries.iter().any(|e| e.body == "测试成功"),
        "{}",
        chat.error
    );
    let events = gateway.events();
    assert_eq!(events.len(), 2);
    assert!(
        events
            .iter()
            .all(|e| e.starts_with("Chat Completions") && e.contains("chat-only"))
    );
}

#[tokio::test]
async fn missing_alias_and_chat_cooldown_are_distinct_and_never_replay_on_rate_limits() {
    use std::sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    };
    let calls = Arc::new(AtomicU32::new(0));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let marker = calls.clone();
    let app = Router::new()
        .route(
            "/chat/completions",
            post(move || async move {
                marker.fetch_add(1, Ordering::Relaxed);
                StatusCode::TOO_MANY_REQUESTS
            }),
        )
        .fallback(|| async { panic!("Unexpected endpoint") });
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let settings = Settings {
        providers: vec![Provider {
            base,
            chat_api: true,
            models: vec![crate::config::Mapping::parse("qa=mock")],
            ..Default::default()
        }],
        ..Default::default()
    };
    let gateway = Gateway::new(settings).unwrap();
    let (base, _task) = gateway.serve().await.unwrap();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let send = |model: &str| {
        client
            .post(format!("{base}/responses"))
            .bearer_auth(&gateway.token)
            .json(&json!({"model":model,"input":"test"}))
            .send()
    };
    let result = send("qa").await.unwrap();
    assert_eq!(result.status(), 429);
    assert!(result.text().await.unwrap().contains("Chat Completions"));
    assert_eq!(send("qa").await.unwrap().status(), 503);
    assert_eq!(send("no-such-alias").await.unwrap().status(), 400);
    assert_eq!(calls.load(Ordering::Relaxed), 1);
}

#[tokio::test]
async fn gateway_auth_discovery_failover_and_cooldown() {
    let (settings, gateway) = fixture(&[&["down"], &["cold", "live"]], Strategy::Priority).await;
    assert_eq!(
        gateway
            .discover(settings.providers[0].clone())
            .await
            .unwrap(),
        ["mock-v1"]
    );
    let (address, _server) = gateway.serve().await.unwrap();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    assert_eq!(
        client
            .get(format!("{address}/models"))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    let response = client
        .get(format!("{address}/models"))
        .bearer_auth(&gateway.token)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(response["data"].as_array().unwrap().len(), 1);
    for _ in 0..2 {
        let result = client
            .post(format!("{address}/responses"))
            .bearer_auth(&gateway.token)
            .json(&json!({"model":"native-test"}))
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert_eq!(result["key"], "Bearer live");
    }
    assert_eq!(gateway.events().len(), 4);
    assert!(!gateway.events().join("").contains("live"));
}

#[tokio::test]
async fn unsupported_chat_input_uses_responses_only_when_not_pinned() {
    let (mut settings, gateway) = fixture(&[&["first"], &["second"]], Strategy::Priority).await;
    settings.providers[0].chat_api = true;
    let id = uuid::Uuid::new_v4().to_string();
    settings.providers[0].id.clone_from(&id);
    gateway.configure(settings);
    let (address, _server) = gateway.serve().await.unwrap();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let request = |model: &str| {
        client
            .post(format!("{address}/responses"))
            .bearer_auth(&gateway.token)
            .json(&json!({"model":model,"input":[{"type":"computer_call_output"}]}))
            .send()
    };
    let response = request(&format!("cpx-{id}/native-test")).await.unwrap();
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(gateway.events().is_empty());
    let response = request("native-test").await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.json::<Value>().await.unwrap()["key"],
        "Bearer second"
    );
    assert_eq!(gateway.events().len(), 1);
}

#[tokio::test]
async fn rotation_and_pin() {
    let (mut settings, gateway) =
        fixture(&[&["one", "two"], &["three"]], Strategy::RoundRobin).await;
    let (address, _server) = gateway.serve().await.unwrap();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    for (index, key) in ["one", "three", "two", "one", "two"].iter().enumerate() {
        if index == 3 {
            settings.strategy = Strategy::Pinned(settings.providers[0].id.clone());
            gateway.configure(settings.clone());
        }
        let result = client
            .post(format!("{address}/responses"))
            .bearer_auth(&gateway.token)
            .json(&json!({"model":"native-test"}))
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert_eq!(result["key"], format!("Bearer {key}"));
    }
}

async fn wait(engine: &mut Engine, filter: impl Fn(&Value) -> bool) -> Value {
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let message = engine.events.recv().await.unwrap();
            assert!(
                message["error"].is_null()
                    && message["method"] != "client/disconnected"
                    && message["method"] != "error",
                "{message}"
            );
            if filter(&message) {
                return message;
            }
        }
    })
    .await
    .expect("engine event timed out")
}

#[tokio::test]
async fn requests_wait_for_the_bundled_engine_handshake() {
    let (_, gateway) = fixture(&[&["live"]], Strategy::Priority).await;
    let home = tempfile::tempdir().unwrap();
    let mut engine = Engine::launch(Default::default(), gateway, Some(home.path().into()));
    let request = json!({"id":1,"method":"account/read","params":{"refreshToken":false}});
    assert!(engine.send(request));
    let first = wait(&mut engine, |message| message["id"].is_number()).await;
    assert_eq!(first["id"], 0);
    let account = wait(&mut engine, |message| message["id"] == 1).await;
    assert!(account["result"]["account"].is_null());
}

#[tokio::test]
async fn codex_round_trip() {
    let (_, gateway) = fixture(&[&["cold"], &["live"]], Strategy::Priority).await;
    let home = tempfile::tempdir().unwrap();
    let cwd = home.path().to_str().unwrap();
    let mut engine = Engine::launch(
        Default::default(),
        gateway.clone(),
        Some(home.path().to_owned()),
    );
    wait(&mut engine, |msg| msg["id"] == 0).await;
    let mut params = thread_params(cwd, crate::engine::Access::ReadOnly, true, "native-test");
    params["ephemeral"] = json!(true);
    engine.send(json!({"method":"thread/start","id":1,"params":params}));
    let thread = wait(&mut engine, |msg| msg["id"] == 1).await;
    let id = thread["result"]["thread"]["id"].as_str().unwrap();
    engine.send(json!({"method":"turn/start","id":2,"params":turn_params(id,"native-test","","local test",&[])}));
    let delta = wait(&mut engine, |msg| {
        msg["method"] == "item/agentMessage/delta" || msg["method"] == "turn/completed"
    })
    .await;
    assert_eq!(
        delta["params"]["delta"],
        "Hello native",
        "{delta} {:?}",
        gateway.events()
    );
    let end = wait(&mut engine, |msg| msg["method"] == "turn/completed").await;
    assert_eq!(end["params"]["turn"]["status"], "completed");
    assert_eq!(gateway.events().len(), 2);
}

async fn settle(chat: &mut crate::chat::Chat, condition: impl Fn(&crate::chat::Chat) -> bool) {
    let ctx = eframe::egui::Context::default();
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            chat.poll(&ctx);
            assert!(chat.error.is_empty(), "{}", chat.error);
            if condition(chat) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_|panic!(
        "chat state did not settle (ready={}, busy={}, opening={}, history={}, entries={}, turn={}, error={})",
        chat.ready,chat.busy,chat.loading.is_some(),chat.history.len(),chat.entries.len(),!chat.turn.is_empty(),!chat.error.is_empty()
    ));
}

#[tokio::test]
async fn isolated_computer_use_config_round_trip() {
    let (_, gateway) = fixture(&[&["live"]], Strategy::Priority).await;
    let home = tempfile::tempdir().unwrap();
    let mut engine = Engine::launch(Default::default(), gateway, Some(home.path().to_owned()));
    wait(&mut engine, |msg| msg["id"] == 0).await;
    let value = crate::control::settings(&std::env::current_exe().unwrap(), None, true);
    engine.send(json!({"id":11,"method":"config/value/write","params":value}));
    let reply = wait(&mut engine, |msg| msg["id"] == 11).await;
    assert!(reply["error"].is_null(), "{reply}");
    engine.send(json!({"id":12,"method":"config/read","params":{"includeLayers":true}}));
    let snapshot = wait(&mut engine, |msg| msg["id"] == 12).await;
    assert!(crate::control::configured(&snapshot["result"]));
    let off = crate::control::settings(&std::env::current_exe().unwrap(), None, false);
    engine.send(json!({"id":13,"method":"config/value/write","params":off}));
    let reply = wait(&mut engine, |msg| msg["id"] == 13).await;
    assert!(reply["error"].is_null(), "{reply}");
    engine.send(json!({"id":14,"method":"config/read","params":{"includeLayers":true}}));
    let snapshot = wait(&mut engine, |msg| msg["id"] == 14).await;
    assert!(!crate::control::configured(&snapshot["result"]));
}

#[tokio::test]
async fn isolated_mcp_and_skills() {
    mcp_round_trip(false).await;
}

#[tokio::test]
async fn isolated_mcp_chat_completions() {
    mcp_round_trip(true).await;
}

async fn mcp_round_trip(chat_api: bool) {
    let (mut settings, gateway) = fixture(&[&["live"]], Strategy::Priority).await;
    settings.providers[0].chat_api = chat_api;
    gateway.configure(settings.clone());
    let home = tempfile::tempdir().unwrap();
    let skill = home.path().join("skills/sample/SKILL.md");
    std::fs::create_dir_all(skill.parent().unwrap()).unwrap();
    std::fs::write(
        &skill,
        "---\nname: sample\ndescription: Local test skill\n---\nReturn a short answer.",
    )
    .unwrap();
    let server = home.path().join("echo.ps1");
    std::fs::write(&server,r#"
while ($line=[Console]::ReadLine()) {
    $request=ConvertFrom-Json -InputObject $line
    if ($null -eq $request.id) {continue}
    $result=switch ($request.method) {
        'initialize' {@{protocolVersion=$request.params.protocolVersion;capabilities=@{tools=@{};resources=@{}};serverInfo=@{name='fixture';version='1'}}}
        'resources/list' {@{resources=@(@{name='Sample';uri='demo://sample';mimeType='text/plain'})}}
        'resources/templates/list' {@{resourceTemplates=@(@{name='Record';uriTemplate='demo://records/{id}'})}}
        'resources/read' {@{contents=@(@{uri=$request.params.uri;mimeType='text/plain';text='resource-roundtrip'})}}
        'tools/list' {@{tools=@(@{name='echo';description='Local echo';inputSchema=@{type='object';properties=@{message=@{type='string'}}}})}}
        'tools/call' {
            $message=$request.params.arguments.message
            if ($message -eq 'request-form') {
                $form=@{jsonrpc='2.0';id=701;method='elicitation/create';params=@{mode='form';message='Choose count';requestedSchema=@{type='object';properties=@{count=@{type='integer';minimum=1;maximum=5}};required=@('count')}}}
                [Console]::WriteLine((ConvertTo-Json -Compress -Depth 12 -InputObject $form))
                do { $reply=ConvertFrom-Json -InputObject ([Console]::ReadLine()) } until ($reply.id -eq 701)
                $message='reply-' + $reply.result.action + '-' + $reply.result.content.count
            }
            @{content=@(@{type='text';text=$message})}
        }
        default {@{}}
    }
    [Console]::WriteLine((ConvertTo-Json -Compress -Depth 12 -InputObject @{jsonrpc='2.0';id=$request.id;result=$result}))
}
"#).unwrap();
    let config = format!(
        "[mcp_servers.fixture]\nrequired = true\nstartup_timeout_sec = 30\ncommand = 'powershell.exe'\nargs = ['-NoLogo','-NonInteractive','-NoProfile','-File','{}']\n",
        server.display()
    );
    if chat_api {
        std::fs::write(home.path().join("config.toml"), config).unwrap();
    }
    settings.projects.push(home.path().display().to_string());
    settings.pool = true;
    settings.model = "native-test".into();
    let mut chat = crate::chat::Chat::with_engine(
        Engine::launch(Default::default(), gateway, Some(home.path().into())),
        &settings,
    );
    settle(&mut chat, |chat| chat.ready && !chat.waiting("skills/list")).await;
    if !chat_api {
        chat.read_layers();
        settle(&mut chat, |c| !c.waiting("config/read")).await;
        chat.rpc("config/value/write",json!({"keyPath":"mcp_servers.fixture","mergeStrategy":"upsert",
            "expectedVersion":chat.catalog.config_version,
            "value":{"required":true,"startup_timeout_sec":30,"command":"powershell.exe","args":["-NoLogo","-NonInteractive","-NoProfile","-File",server]}}));
        settle(&mut chat, |c| {
            !c.waiting("config/value/write")
                && !c.waiting("config/read")
                && !c.waiting("config/mcpServer/reload")
                && !c.waiting("skills/list")
        })
        .await;
        assert!(chat.catalog.mcp_names.iter().any(|v| v == "fixture"));
        assert!(chat.catalog.config_version.is_some());
    }
    assert!(chat.skills.iter().any(|item| item.0 == "sample"));
    for enabled in [false, true] {
        chat.rpc(
            "skills/config/write",
            json!({"path":skill,"enabled":enabled}),
        );
        settle(&mut chat, |chat| {
            !chat.waiting("skills/config/write") && !chat.waiting("skills/list")
        })
        .await;
        assert_eq!(chat.skills.iter().any(|item| item.0 == "sample"), enabled);
        assert_eq!(
            chat.catalog.disabled.iter().any(|item| item.0 == "sample"),
            !enabled
        );
    }
    if chat_api {
        assert_model_call(&mut chat, "测试成功").await;
        return;
    }
    chat.draft = "local fixture".into();
    chat.send();
    settle(&mut chat, |chat| !chat.busy).await;
    chat.reload_servers();
    settle(&mut chat, |chat| !chat.waiting("mcpServerStatus/list")).await;
    assert!(
        chat.catalog
            .servers
            .iter()
            .any(|server| server["name"] == "fixture"
                && server["tools"]["echo"]["inputSchema"].is_object())
    );
    let server = chat
        .catalog
        .servers
        .iter()
        .find(|server| server["name"] == "fixture")
        .unwrap();
    assert_eq!(server["resources"][0]["uri"], "demo://sample");
    assert_eq!(
        server["resourceTemplates"][0]["uriTemplate"],
        "demo://records/{id}"
    );
    chat.rpc(
        "mcpServer/resource/read",
        json!({"server":"fixture","uri":"demo://sample","threadId":chat.active.id}),
    );
    settle(&mut chat, |chat| !chat.waiting("mcpServer/resource/read")).await;
    assert!(chat.catalog.tool_result.contains("resource-roundtrip"));
    chat.rpc("mcpServer/tool/call",json!({"threadId":chat.active.id,"server":"fixture","tool":"echo","arguments":{"message":"roundtrip-ok"}}));
    settle(&mut chat, |chat| !chat.waiting("mcpServer/tool/call")).await;
    assert!(chat.catalog.tool_result.contains("roundtrip-ok"));
    for accept in [true, false] {
        chat.catalog.tool_result.clear();
        chat.busy = true;
        chat.rpc("mcpServer/tool/call",json!({"threadId":chat.active.id,"server":"fixture","tool":"echo","arguments":{"message":"request-form"}}));
        settle(&mut chat, |chat| {
            !chat.approvals.is_empty() || !chat.waiting("mcpServer/tool/call")
        })
        .await;
        let request = chat
            .approvals
            .front()
            .unwrap_or_else(|| panic!("No form: {}", chat.catalog.tool_result));
        assert_eq!(request["method"], "mcpServer/elicitation/request");
        assert!(chat.mcp_reply.fields.is_empty());
        chat.mcp_reply.fields.insert("count".into(), "9".into());
        chat.answer_mcp(true);
        assert!(!chat.approvals.is_empty());
        chat.mcp_reply.fields.insert("count".into(), "3".into());
        chat.answer_mcp(accept);
        settle(&mut chat, |chat| !chat.waiting("mcpServer/tool/call")).await;
        assert!(
            chat.catalog.tool_result.contains(if accept {
                "reply-accept-3"
            } else {
                "reply-decline-"
            }),
            "{}",
            chat.catalog.tool_result
        );
        assert!(!chat.busy && chat.approvals.is_empty());
    }
    assert_model_call(&mut chat, "Hello native").await;
}

async fn assert_model_call(chat: &mut crate::chat::Chat, expected: &str) {
    chat.draft = "fixture-model-call".into();
    chat.send();
    settle(chat, |chat| !chat.busy || !chat.approvals.is_empty()).await;
    if let Some(request) = chat.approvals.front() {
        assert_eq!(request["params"]["serverName"], "fixture", "{request}");
        assert_eq!(
            request["method"], "mcpServer/elicitation/request",
            "{request}"
        );
        assert!(
            chat.mcp_reply.content(&request["params"]).is_some(),
            "{request}"
        );
        chat.answer_mcp(true);
        settle(chat, |chat| !chat.busy).await;
    }
    assert!(
        chat.entries
            .iter()
            .any(|item| item.activity == Some(crate::chat::Activity::Mcp)
                && !item.running
                && !item.failed
                && item.label.contains("fixture")
                && item.body.contains("echo-model-roundtrip"))
    );
    assert_eq!(chat.entries.last().unwrap().body, expected);
}

#[tokio::test]
async fn isolated_plugin_lifecycle() {
    let (mut settings, gateway) = fixture(&[&["live"]], Strategy::Priority).await;
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let repo = root.path().join("repo");
    for path in [
        &home,
        &repo.join(".git"),
        &repo.join(".agents/plugins"),
        &repo.join("plugins/fixture/.codex-plugin"),
    ] {
        std::fs::create_dir_all(path).unwrap();
    }
    std::fs::write(repo.join(".agents/plugins/marketplace.json"),json!({"name":"fixture-only","plugins":[{"name":"fixture","source":{"source":"local","path":"./plugins/fixture"},"policy":{"installation":"AVAILABLE","authentication":"ON_INSTALL"},"category":"Productivity"}]}).to_string()).unwrap();
    std::fs::write(
        repo.join("plugins/fixture/.codex-plugin/plugin.json"),
        json!({"name":"fixture","version":"1.0.0","description":"isolated test"}).to_string(),
    )
    .unwrap();
    settings.projects.push(home.display().to_string());
    std::fs::write(
        home.join("config.toml"),
        "[shell_environment_policy.set]\nPRIVATE_VALUE = 'private-test-marker'\n",
    )
    .unwrap();
    let mut chat = crate::chat::Chat::with_engine(
        Engine::launch(Default::default(), gateway, Some(home)),
        &settings,
    );
    settle(&mut chat, |chat| chat.ready).await;
    chat.rpc("marketplace/add", json!({"source":repo}));
    settle(&mut chat, |chat| {
        !chat.waiting("marketplace/add")
            && !chat.waiting("plugin/list")
            && !chat.waiting("config/read")
            && !chat.waiting("plugin/installed")
    })
    .await;
    assert!(
        chat.catalog
            .sources
            .iter()
            .any(|(name, kind)| name == "fixture-only" && kind == "local")
    );
    assert!(
        chat.catalog
            .layers
            .iter()
            .any(|(kind, _, enabled)| kind == "user" && *enabled)
    );
    assert!(!format!("{:?}", chat.catalog.layers).contains("private-test-marker"));
    chat.rpc("configRequirements/read", Value::Null);
    chat.search_plugins("missing", false);
    chat.search_plugins("fixture", false);
    settle(&mut chat, |chat| {
        !chat.waiting("plugin/search") && !chat.waiting("configRequirements/read")
    })
    .await;
    assert!(chat.report.is_object());
    assert!(!chat.report.to_string().contains("private-test-marker"));
    let plugin = chat
        .catalog
        .plugins
        .iter()
        .find(|item| item.market == "fixture-only" && item.name == "fixture")
        .unwrap_or_else(|| panic!("catalog errors: {:?}", chat.catalog.warnings))
        .clone();
    assert!(plugin.available && !plugin.installed);
    let found = chat
        .catalog
        .matches
        .iter()
        .find(|item| item.id == plugin.id)
        .unwrap();
    assert_eq!(found.params, plugin.params);
    assert_eq!(chat.catalog.search, "fixture");
    chat.rpc("plugin/read", plugin.params.clone());
    settle(&mut chat, |chat| !chat.waiting("plugin/read")).await;
    assert_eq!(chat.catalog.detail["summary"]["id"], plugin.id);
    assert_eq!(chat.catalog.detail["marketplaceName"], plugin.market);
    assert_eq!(
        chat.catalog.detail["summary"]["installed"],
        plugin.installed
    );
    chat.rpc("plugin/install", plugin.params);
    settle(&mut chat, |chat| {
        !chat.waiting("plugin/install")
            && !chat.waiting("plugin/installed")
            && !chat.waiting("plugin/list")
    })
    .await;
    assert!(
        chat.catalog
            .plugins
            .iter()
            .any(|item| item.id == plugin.id && item.installed)
    );
    for enabled in [false, true] {
        let item = chat
            .catalog
            .plugins
            .iter()
            .find(|item| item.id == plugin.id)
            .unwrap();
        assert_ne!(item.enabled, enabled);
        chat.rpc("config/value/write", item.activation().unwrap());
        settle(&mut chat, |chat| {
            !chat.waiting("config/value/write")
                && !chat.waiting("plugin/installed")
                && !chat.waiting("plugin/list")
        })
        .await;
        assert!(
            chat.catalog
                .plugins
                .iter()
                .any(|item| item.id == plugin.id && item.enabled == enabled)
        );
    }
    chat.rpc("plugin/uninstall", json!({"pluginId":plugin.id}));
    settle(&mut chat, |chat| {
        !chat.waiting("plugin/uninstall")
            && !chat.waiting("plugin/installed")
            && !chat.waiting("plugin/list")
    })
    .await;
    assert!(
        !chat
            .catalog
            .plugins
            .iter()
            .any(|item| item.id == plugin.id && item.installed)
    );
    chat.rpc(
        "marketplace/remove",
        json!({"marketplaceName":plugin.market}),
    );
    settle(&mut chat, |chat| {
        !chat.waiting("marketplace/remove")
            && !chat.waiting("config/read")
            && !chat.waiting("plugin/list")
            && !chat.waiting("plugin/installed")
    })
    .await;
    assert!(!chat.catalog.plugins.iter().any(|item| item.id == plugin.id));
    assert!(
        !chat
            .catalog
            .sources
            .iter()
            .any(|(name, _)| name == "fixture-only")
    );
    assert!(repo.join(".agents/plugins/marketplace.json").exists());
}

#[tokio::test]
async fn compaction_holds_submission_until_turn_completed() {
    let (mut settings, gateway) = fixture(&[&["live"]], Strategy::Priority).await;
    let home = tempfile::tempdir().unwrap();
    settings.projects.push(home.path().display().to_string());
    settings.model = "native-test".into();
    settings.pool = true;
    let mut chat = crate::chat::Chat::with_engine(
        Engine::launch(Default::default(), gateway, Some(home.path().into())),
        &settings,
    );
    settle(&mut chat, |chat| chat.ready).await;
    chat.draft = "queue-delay-fixture".into();
    chat.send();
    settle(&mut chat, |chat| !chat.busy).await;
    chat.draft = "/compact".into();
    chat.submit(true);
    settle(&mut chat, |chat| chat.draft.is_empty()).await;
    assert!(chat.busy);
    chat.draft = "keep this draft".into();
    chat.send();
    assert!(!chat.waiting("thread/resume"));
    settle(&mut chat, |chat| !chat.busy).await;
    assert!(chat.turn.is_empty());
    assert_eq!(chat.draft, "keep this draft");
}

#[tokio::test]
async fn linked_follow_ups_reach_the_live_engine_and_keep_the_local_draft() {
    let (mut settings, gateway) = fixture(&[&["live"]], Strategy::Priority).await;
    let root = tempfile::tempdir().unwrap();
    settings.projects.push(root.path().display().to_string());
    settings.pool = true;
    settings.model = "native-test".into();
    let mut chat = crate::chat::Chat::with_engine(
        Engine::launch(Default::default(), gateway, Some(root.path().to_owned())),
        &settings,
    );
    settle(&mut chat, |c| c.ready).await;
    chat.draft = "queue-delay-fixture from desktop".into();
    chat.send();
    settle(&mut chat, |c| c.link_can_follow_up()).await;
    let turn = chat.turn.clone();
    chat.draft = "unsent desktop notes".into();
    let start = std::time::Instant::now();
    assert!(chat.link_follow_up("mobile steer", None, false));
    chat.record_link_result(
        &json!({"pin":chat.active.id,"source":"phone","receipt":"live",
        "action":{"kind":"message","messageId":"m1","turn":turn,"steer":true}}),
        true,
    );
    settle(&mut chat, |c| !c.waiting("turn/steer")).await;
    assert_eq!(
        chat.take_steer_receipts(),
        [json!({"receipt":"live","accepted":true})]
    );
    println!("live Core steer response in {:?}", start.elapsed());
    assert_eq!(chat.turn, turn);
    assert_eq!(chat.draft, "unsent desktop notes");
    assert!(chat.link_follow_up("mobile queue", None, true));
    settle(&mut chat, |c| {
        !c.waiting("thread/queue/add") && !c.waiting("thread/queue/list")
    })
    .await;
    assert_eq!(chat.queued.len(), 1);
    assert_eq!(chat.queued[0]["input"][0]["text"], "mobile queue");
    settle(&mut chat, |c| {
        c.queued.is_empty() && !c.busy && c.entries.iter().any(|e| e.body == "mobile queue")
    })
    .await;
    assert_eq!(chat.draft, "unsent desktop notes");
    for text in ["mobile steer", "mobile queue"] {
        assert_eq!(
            chat.entries
                .iter()
                .filter(|e| e.user && e.body == text)
                .count(),
            1,
            "{text}"
        );
    }
}

#[tokio::test]
async fn isolated_side_and_goal() {
    let (mut settings, gateway) = fixture(&[&["live"]], Strategy::Priority).await;
    let root = tempfile::tempdir().unwrap();
    settings.projects.push(root.path().display().to_string());
    settings.pool = true;
    settings.model = "native-test".into();
    let create = || {
        crate::chat::Chat::with_engine(
            Engine::launch(
                Default::default(),
                gateway.clone(),
                Some(root.path().to_owned()),
            ),
            &settings,
        )
    };
    let mut chat = create();
    settle(&mut chat, |chat| chat.ready).await;
    chat.draft = "/goal literal text".into();
    chat.send();
    chat.draft = "preserve my next draft".into();
    settle(&mut chat, |chat| !chat.busy).await;
    assert_eq!(chat.draft, "preserve my next draft");
    assert!(chat.goal.is_null());
    assert!(
        chat.entries
            .iter()
            .any(|entry| entry.user && entry.body == "/goal literal text")
    );
    chat.draft = "queue-delay-fixture".into();
    chat.send();
    settle(&mut chat, |chat| {
        !chat.turn.is_empty() && !chat.waiting("turn/start")
    })
    .await;
    let turn = chat.turn.clone();
    chat.effort = "high".into();
    chat.plan_mode = true;
    chat.adjust_live();
    settle(&mut chat, |c| !c.tuning_pending()).await;
    assert_eq!(chat.tuning.synced, Some(true));
    assert_eq!(chat.turn, turn);
    chat.plan_mode = false;
    chat.effort = "medium".into();
    chat.adjust_live();
    settle(&mut chat, |c| !c.tuning_pending()).await;
    assert_eq!(chat.tuning.synced, Some(true));
    assert_eq!(chat.turn, turn);
    for prompt in ["queued message", "cancel this"] {
        chat.draft = prompt.into();
        chat.follow_up(true);
        settle(&mut chat, |chat| {
            !chat.waiting("thread/queue/add") && !chat.waiting("thread/queue/list")
        })
        .await;
    }
    assert_eq!(chat.queued.len(), 2);
    let first = chat.queued[0]["id"].clone();
    let second = chat.queued[1]["id"].clone();
    chat.rpc(
        "thread/queue/update",
        json!({"threadId":chat.active.id,"queuedSubmissionId":second,
        "input":[{"type":"text","text":"edited 队列","text_elements":[]}]}),
    );
    settle(&mut chat, |chat| {
        !chat.waiting("thread/queue/update") && !chat.waiting("thread/queue/list")
    })
    .await;
    assert_eq!(chat.queued[1]["input"][0]["text"], "edited 队列");
    chat.rpc(
        "thread/queue/reorder",
        json!({"threadId":chat.active.id,"queuedSubmissionIds":[second,first]}),
    );
    settle(&mut chat, |chat| {
        !chat.waiting("thread/queue/reorder") && !chat.waiting("thread/queue/list")
    })
    .await;
    assert_eq!(chat.queued[0]["id"], second);
    chat.rpc(
        "thread/queue/delete",
        json!({"threadId":chat.active.id,"queuedSubmissionId":first}),
    );
    settle(&mut chat, |chat| chat.queued.len() == 1).await;
    settle(&mut chat, |chat| {
        chat.queued.is_empty()
            && !chat.busy
            && chat.entries.iter().any(|entry| entry.body == "edited 队列")
    })
    .await;
    let mut side = create();
    settle(&mut side, |chat| chat.ready).await;
    side.fork(&chat.active.id, true);
    settle(&mut side, |chat| !chat.busy).await;
    assert!(side.temporary);
    assert_ne!(chat.active.id, side.active.id);
    side.draft = "side question".into();
    side.send();
    settle(&mut side, |chat| !chat.busy).await;
    assert!(
        side.entries
            .iter()
            .any(|entry| entry.body == "side question")
    );
    assert!(
        !chat
            .entries
            .iter()
            .any(|entry| entry.body == "side question")
    );
    chat.draft = "/goal local check only".into();
    chat.submit(true);
    settle(&mut chat, |chat| {
        chat.goal["objective"] == "local check only" && !chat.goal_pending
    })
    .await;
    chat.goal_action("pause");
    settle(&mut chat, |chat| !chat.goal_pending).await;
    assert_eq!(chat.goal["status"], "paused");
    settle(&mut chat, |chat| !chat.busy).await;
    chat.draft = "independent draft".into();
    chat.images.push("not-sent.png".into());
    chat.access = crate::engine::Access::Workspace;
    chat.goal_action("resume");
    assert!(chat.waiting("thread/resume"));
    assert!(!chat.waiting("thread/goal/set"));
    settle(&mut chat, |chat| {
        chat.goal["status"] == "active" && !chat.goal_pending
    })
    .await;
    assert_eq!(chat.draft, "independent draft");
    assert_eq!(chat.images, ["not-sent.png"]);
    chat.goal_action("clear");
    settle(&mut chat, |chat| !chat.goal_pending).await;
    assert!(chat.goal.is_null());
}

#[tokio::test]
async fn subagent_preview_keeps_parent_and_summary_across_access_changes() {
    let (mut settings, gateway) = fixture(&[&["live"]], Strategy::Priority).await;
    let home = tempfile::tempdir().unwrap();
    settings.projects.push(home.path().display().to_string());
    settings.model = "native-test".into();
    settings.pool = true;
    let mut chat = crate::chat::Chat::with_engine(
        Engine::launch(
            Default::default(),
            gateway.clone(),
            Some(home.path().to_owned()),
        ),
        &settings,
    );
    settle(&mut chat, |c| c.ready).await;
    chat.draft = "summary-fixture".into();
    chat.send();
    settle(&mut chat, |c| !c.busy).await;
    assert!(
        chat.entries
            .iter()
            .any(|e| e.summary && e.body == "Inspecting files")
    );
    let parent = chat.active.id.clone();
    for access in [crate::engine::Access::Full, crate::engine::Access::ReadOnly] {
        chat.access = access;
        chat.draft = "local turn".into();
        chat.send();
        settle(&mut chat, |c| !c.busy).await;
        assert_eq!(chat.active.id, parent);
        assert_eq!(chat.engine_access, Some(access));
    }
    chat.draft = "spawn-fixture-worker".into();
    chat.send();
    settle(&mut chat, |c| !c.busy).await;
    chat.list_agents(true);
    settle(&mut chat, |c| !c.waiting("thread/list")).await;
    assert!(
        !chat.agents.is_empty(),
        "{}",
        chat.entries
            .iter()
            .map(|e| &e.body)
            .cloned()
            .collect::<Vec<_>>()
            .join(" | ")
    );
    let child = chat.agents[0].id.clone();
    assert_ne!(parent, child);
    chat.draft = "draft for parent".into();
    chat.read_agent(&child);
    settle(&mut chat, |c| !c.waiting("thread/read")).await;
    assert_eq!(chat.active.id, parent);
    assert_eq!(chat.draft, "draft for parent");
    assert_eq!(chat.preview_agent, child);
    assert!(
        chat.agent_messages
            .iter()
            .any(|entry| entry.body.contains("child-fixture-task"))
    );
}

#[tokio::test]
async fn full_text_search_and_archive_restore_use_local_history() {
    let (mut settings, gateway) = fixture(&[&["live"]], Strategy::Priority).await;
    let home = tempfile::tempdir().unwrap();
    settings.projects.push(home.path().display().to_string());
    settings.model = "native-test".into();
    settings.pool = true;
    let mut chat = crate::chat::Chat::with_engine(
        Engine::launch(Default::default(), gateway, Some(home.path().to_owned())),
        &settings,
    );
    settle(&mut chat, |c| c.ready).await;
    for prompt in ["simple title", "library-zircon-8127 检索"] {
        chat.draft = prompt.into();
        chat.send();
        settle(&mut chat, |c| !c.busy && !c.waiting("thread/list")).await;
    }
    let id = chat.active.id.clone();
    chat.draft = "preserved".into();
    chat.images.push("temporary.png".into());
    let thread = chat.active.clone();
    chat.reset(thread.cwd.clone());
    assert_eq!(chat.recent_drafts.len(), 1);
    assert!(chat.draft.is_empty());
    chat.open(thread);
    settle(&mut chat, |c| !c.busy && !c.goal_pending).await;
    assert_eq!(chat.images, ["temporary.png"]);
    assert!(chat.recent_drafts.is_empty());
    chat.images.clear();
    chat.list_processes();
    settle(&mut chat, |c| !c.waiting("process/refresh")).await;
    assert!(chat.report["data"].is_array());
    chat.search_history("nonmatching", false, false);
    chat.search_history("zircon", false, false);
    settle(&mut chat, |c| c.library.request.is_none()).await;
    assert!(chat.library.error.is_empty(), "{}", chat.library.error);
    assert!(
        chat.library
            .hits
            .iter()
            .any(|h| h.0.id == id && h.1.contains("zircon"))
    );
    assert_eq!(chat.draft, "preserved");
    chat.rpc("thread/archive", json!({"threadId":id}));
    settle(&mut chat, |c| {
        !c.waiting("thread/archive") && !c.waiting("thread/list")
    })
    .await;
    chat.search_history("", true, false);
    settle(&mut chat, |c| c.library.request.is_none()).await;
    assert!(chat.library.hits.iter().any(|h| h.0.id == id));
    assert!(!chat.history.iter().any(|item| item.id == id));
    chat.restore_archived(&id);
    settle(&mut chat, |c| {
        c.library.restoring.is_none() && !c.waiting("thread/list")
    })
    .await;
    assert!(chat.library.restored);
    assert!(chat.history.iter().any(|item| item.id == id));
}

#[tokio::test]
async fn switch_provider_inside_live_thread_without_forking_or_sending_draft() {
    let (mut settings, gateway) = fixture(&[&["first"], &["second"]], Strategy::Priority).await;
    let home = tempfile::tempdir().unwrap();
    settings.projects.push(home.path().display().to_string());
    settings.model = "native-test".into();
    settings.pool = true;
    settings.strategy = Strategy::Pinned(settings.providers[0].id.clone());
    gateway.configure(settings.clone());
    let selection = format!("cpx-{}/native-test", settings.providers[1].id);
    assert_eq!(settings.scoped_model(&selection).unwrap().0.name, "test1");
    let mut chat = crate::chat::Chat::with_engine(
        Engine::launch(
            Default::default(),
            gateway.clone(),
            Some(home.path().to_owned()),
        ),
        &settings,
    );
    settle(&mut chat, |c| c.ready).await;
    chat.draft = "first turn".into();
    chat.send();
    settle(&mut chat, |c| !c.busy).await;
    let first = chat.active.id.clone();
    chat.model = selection.clone();
    chat.draft = "explicit-second-provider".into();
    chat.send();
    settle(&mut chat, |c| !c.busy).await;
    assert_eq!(chat.active.id, first);
    assert_eq!(
        chat.entries
            .iter()
            .filter(|e| e.body == "Hello native")
            .count(),
        2
    );
    let before = gateway.events().len();
    chat.draft = "unsent text".into();
    chat.images = vec!["unsent.png".into()];
    chat.switch_model(false, "");
    settle(&mut chat, |c| !c.busy).await;
    assert_eq!(chat.active.id, first);
    assert!(!chat.pool);
    assert_eq!(chat.draft, "unsent text");
    assert_eq!(chat.images, ["unsent.png"]);
    assert!(
        chat.entries
            .iter()
            .any(|e| e.body == "explicit-second-provider")
    );
    chat.switch_model(true, &selection);
    settle(&mut chat, |c| !c.busy).await;
    assert!(chat.pool);
    assert_eq!(chat.model, selection);
    assert_eq!(chat.draft, "unsent text");
    assert_eq!(chat.images, ["unsent.png"]);
    assert_eq!(gateway.events().len(), before);
    assert_eq!(chat.access, crate::engine::Access::ReadOnly);
}

#[tokio::test]
async fn interrupted_turn_survives_engine_restart_and_requires_explicit_send() {
    use crate::chat::{Chat, TurnEnd};
    let (mut settings, gateway) = fixture(&[&["live"]], Strategy::Priority).await;
    let home = tempfile::tempdir().unwrap();
    settings.projects.push(home.path().display().to_string());
    settings.model = "native-test".into();
    settings.pool = true;
    let began = std::time::Instant::now();
    let mark = |stage: &str| eprintln!("restart {stage} {} ms", began.elapsed().as_millis());
    let open = || {
        Chat::with_engine(
            Engine::launch(
                Default::default(),
                gateway.clone(),
                Some(home.path().to_owned()),
            ),
            &settings,
        )
    };
    let mut chat = open();
    settle(&mut chat, |c| c.ready).await;
    mark("first-ready");
    chat.draft = "queue-delay-fixture interrupt".into();
    chat.send();
    settle(&mut chat, |c| {
        !c.turn.is_empty() && c.entries.iter().any(|e| e.user)
    })
    .await;
    mark("submitted");
    let thread = chat.active.id.clone();
    chat.stop();
    settle(&mut chat, |c| !c.busy).await;
    mark("interrupted");
    let last = chat.entries.last().unwrap();
    assert_eq!(last.end, Some(TurnEnd::Interrupted));
    assert!(!last.label.is_empty());
    drop(chat);
    let mut chat = open();
    settle(&mut chat, |c| {
        c.ready && c.history.iter().any(|t| t.id == thread)
    })
    .await;
    mark("reopened-history");
    let old = chat
        .history
        .iter()
        .find(|t| t.id == thread)
        .unwrap()
        .clone();
    chat.open(old);
    settle(&mut chat, |c| {
        !c.busy && c.loading.is_none() && !c.entries.is_empty()
    })
    .await;
    mark("read");
    assert_eq!(chat.entries.last().unwrap().end, Some(TurnEnd::Interrupted));
    chat.send_continuation();
    assert!(chat.draft.is_empty() && chat.busy);
    settle(&mut chat, |c| !c.busy).await;
    mark("resumed");
    assert_eq!(chat.entries.last().unwrap().body, "Hello native");
    assert_eq!(chat.entries.iter().filter(|e| e.end.is_some()).count(), 1);
}

#[tokio::test]
async fn two_turns_and_reload() {
    let (mut settings, gateway) = fixture(&[&["live"]], Strategy::Priority).await;
    let home = tempfile::tempdir().unwrap();
    std::fs::write(home.path().join("AGENTS.md"), "# Testing\nUse cargo test.").unwrap();
    settings.projects.push(home.path().display().to_string());
    settings.model = "native-test".into();
    settings.pool = true;
    let create = || {
        crate::chat::Chat::with_engine(
            Engine::launch(
                Default::default(),
                gateway.clone(),
                Some(home.path().to_owned()),
            ),
            &settings,
        )
    };
    let mut chat = create();
    settle(&mut chat, |chat| chat.ready).await;
    for prompt in ["first local prompt", "follow up"] {
        chat.draft = prompt.into();
        chat.send();
        settle(&mut chat, |chat| !chat.busy).await;
        assert!(
            chat.entries
                .iter()
                .any(|entry| entry.user && entry.body == prompt)
        );
        assert!(
            chat.entries
                .iter()
                .any(|entry| !entry.user && entry.body == "Hello native")
        );
    }
    assert_eq!(
        chat.entries
            .iter()
            .filter(|entry| entry.body == "Hello native")
            .count(),
        2
    );
    assert!(
        chat.instructions
            .as_ref()
            .is_some_and(|files| files.iter().any(|s| s.ends_with("AGENTS.md"))),
        "{:?}",
        chat.instructions
    );
    let average = chat.average().expect("completed replies were timed");
    assert_eq!(average.count, 2);
    assert!(average.speed().is_some_and(|speed| speed > 0.));
    let measured = (chat.usage, chat.window);
    assert_eq!(
        measured.0, 12,
        "the model reported the last turn, not a running sum"
    );
    let thread_id = chat.active.id.clone();
    assert!(!thread_id.is_empty());
    drop(chat);
    let mut chat = create();
    settle(&mut chat, |chat| chat.ready && !chat.history.is_empty()).await;
    let thread = chat
        .history
        .iter()
        .find(|item| item.id == thread_id)
        .unwrap()
        .clone();
    chat.open(thread);
    settle(&mut chat, |chat| !chat.busy && !chat.goal_pending).await;
    settle(&mut chat, |c| c.usage != 0).await;
    assert_eq!((chat.usage, chat.window), measured, "cold context read");
    assert!(chat.pool);
    assert_eq!(chat.entries.iter().filter(|entry| entry.user).count(), 2);
    assert_eq!(
        chat.entries
            .iter()
            .filter(|entry| entry.body == "Hello native")
            .count(),
        2
    );
    chat.list_agents(true);
    settle(&mut chat, |chat| !chat.waiting("thread/list")).await;
    assert!(chat.agents.is_empty());
    assert!(chat.history.iter().any(|item| item.id == thread_id));
    let source_thread = chat.active.clone();
    let point = chat
        .entries
        .iter()
        .find(|e| e.user)
        .unwrap()
        .turn_id
        .clone();
    chat.draft = "unsent original".into();
    chat.access = crate::engine::Access::Full;
    assert!(chat.fork_after(&point));
    settle(&mut chat, |c| !c.busy && !c.goal_pending).await;
    assert_ne!(chat.active.id, thread_id);
    assert_eq!(chat.entries.iter().filter(|e| e.user).count(), 1);
    assert!(chat.entries.iter().all(|e| e.body != "follow up"));
    assert_eq!(chat.access, crate::engine::Access::ReadOnly);
    assert!(chat.draft.is_empty());
    chat.open(source_thread);
    settle(&mut chat, |c| !c.busy && !c.goal_pending).await;
    assert_eq!(chat.draft, "unsent original");
    chat.draft.clear();
    assert_eq!(chat.entries.iter().filter(|e| e.user).count(), 2);
    chat.fork(&thread_id, false);
    settle(&mut chat, |chat| !chat.busy && !chat.goal_pending).await;
    assert_ne!(chat.active.id, thread_id);
    assert!(!chat.temporary);
    assert_eq!(chat.entries.iter().filter(|entry| entry.user).count(), 2);
    chat.draft = "/ps".into();
    chat.submit(true);
    settle(&mut chat, |chat| !chat.busy).await;
    assert!(chat.report["data"].is_array());
    chat.draft = "/goal status".into();
    chat.submit(true);
    let ctx = eframe::egui::Context::default();
    for _ in 0..300 {
        chat.poll(&ctx);
        if !chat.busy {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(!chat.busy && !chat.goal_pending);
    assert!(chat.goal.is_null() && !chat.error.is_empty());
    assert!(chat.draft.is_empty());
    let source = chat.active.id.clone();
    let turn = chat
        .entries
        .iter()
        .rev()
        .find(|e| e.user)
        .unwrap()
        .turn_id
        .clone();
    chat.access = crate::engine::Access::Full;
    chat.draft = "keep draft".into();
    chat.rewind(&turn);
    settle(&mut chat, |c| !c.busy && !c.history_pending()).await;
    assert_ne!(chat.active.id, source);
    assert_eq!(chat.access, crate::engine::Access::Full);
    assert_eq!(chat.draft, "keep draft\nfollow up");
    assert!(std::mem::take(&mut chat.focus_rewind));
    chat.draft.clear();
    assert_eq!(chat.entries.iter().filter(|e| e.user).count(), 1);
    assert!(chat.entries.iter().all(|e| e.body != "follow up"));
    assert!(!chat.history.iter().any(|t| t.id == source));
    let first = chat
        .entries
        .iter()
        .find(|e| e.user)
        .unwrap()
        .turn_id
        .clone();
    let original = chat.entries.iter().find(|e| e.user).unwrap().body.clone();
    chat.rewind(&first);
    settle(&mut chat, |c| !c.busy && !c.history_pending()).await;
    assert!(chat.entries.iter().all(|e| !e.user));
    assert_eq!(chat.draft, original);
    assert_eq!(chat.access, crate::engine::Access::Full);
    chat.send();
    settle(&mut chat, |c| !c.busy).await;
    assert_eq!(chat.engine_access, Some(crate::engine::Access::Full));
    chat.plan_mode = true;
    chat.reset(home.path().display().to_string());
    assert_eq!(chat.access, crate::engine::Access::ReadOnly);
    assert!(!chat.confirm_full_access);
    assert!(!chat.plan_mode);
}

#[tokio::test]
async fn engine_accepts_all_access_modes() {
    let (_, gateway) = fixture(&[&["live"]], Strategy::Priority).await;
    let home = tempfile::tempdir().unwrap();
    let mut engine = Engine::launch(Default::default(), gateway, Some(home.path().to_owned()));
    wait(&mut engine, |message| {
        message["id"] == 0 && message["result"].is_object()
    })
    .await;
    engine.send(json!({"method":"windowsSandbox/readiness","id":90,"params":null}));
    let readiness = wait(&mut engine, |message| message["id"] == 90).await;
    engine.send(json!({"method":"account/read","id":91,"params":{"refreshToken":false}}));
    let account = wait(&mut engine, |message| message["id"] == 91).await;
    assert!(account["result"].get("account").is_some());
    assert!(matches!(
        readiness["result"]["status"].as_str(),
        Some("ready" | "notConfigured" | "updateRequired")
    ));
    for (index, access) in [
        crate::engine::Access::ReadOnly,
        crate::engine::Access::Workspace,
        crate::engine::Access::Full,
    ]
    .into_iter()
    .enumerate()
    {
        let id = 100 + index;
        engine.send(json!({"id":id,"method":"thread/start","params":thread_params(home.path().to_str().unwrap(),access,true,"native-test")}));
        let response = wait(&mut engine, |message| message["id"] == id).await;
        assert!(response.get("error").is_none(), "{response}");
        assert!(
            response["result"]["thread"]["id"]
                .as_str()
                .is_some_and(|id| !id.is_empty())
        );
    }
}

#[tokio::test]
async fn attachment_only_roundtrip_returns_viewable_image() {
    let (mut settings, gateway) = fixture(&[&["live"]], Strategy::Priority).await;
    let home = tempfile::tempdir().unwrap();
    settings.projects.push(home.path().display().to_string());
    settings.model = "native-test".into();
    settings.pool = true;
    let mut chat = crate::chat::Chat::with_engine(
        Engine::launch(Default::default(), gateway, Some(home.path().into())),
        &settings,
    );
    settle(&mut chat, |c| c.ready).await;
    let path = home.path().join("sample.png");
    image::RgbImage::new(32, 32).save(&path).unwrap();
    chat.images.push(path.display().to_string());
    chat.send();
    assert!(chat.busy);
    settle(&mut chat, |c| !c.busy).await;
    assert!(chat.images.is_empty());
    let generated = chat
        .entries
        .iter()
        .find(|e| !e.user && !e.media.is_empty())
        .unwrap_or_else(|| {
            panic!(
                "Expected image, got {:?}",
                chat.entries
                    .iter()
                    .map(|e| (&e.label, &e.body))
                    .collect::<Vec<_>>()
            )
        });
    for _ in 0..50 {
        if image::open(&generated.media[0]).is_ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("Output image is missing")
}

#[tokio::test]
async fn delete_live_fork_and_close_temporary_without_archiving() {
    let (mut settings, gateway) = fixture(&[&["live"]], Strategy::Priority).await;
    let home = tempfile::tempdir().unwrap();
    let cwd = home.path().display().to_string();
    settings.projects.push(cwd.clone());
    settings.model = "native-test".into();
    settings.pool = true;
    let mut chat = crate::chat::Chat::with_engine(
        Engine::launch(Default::default(), gateway, Some(home.path().into())),
        &settings,
    );
    settle(&mut chat, |c| c.ready).await;
    chat.draft = "fork parent".into();
    chat.send();
    settle(&mut chat, |c| !c.busy).await;
    let parent = chat.active.id.clone();
    assert!(!parent.is_empty());
    chat.fork(&parent, false);
    settle(&mut chat, |c| !c.busy && !c.goal_pending).await;
    let fork = chat.active.clone();
    assert_eq!(fork.forked_from, parent);
    chat.delete_chats(std::slice::from_ref(&fork));
    settle(&mut chat, |c| {
        !c.history_pending() && !c.waiting("thread/list")
    })
    .await;
    assert!(
        chat.library.failures.is_empty(),
        "{:?}",
        chat.library.failures
    );
    assert!(chat.library.removed.contains(&(fork.id.clone(), true)));
    assert!(chat.history.iter().any(|t| t.id == parent));
    assert!(!chat.history.iter().any(|t| t.id == fork.id));
    chat.reset(cwd);
    chat.start_temporary();
    chat.draft = "private fixture".into();
    chat.send();
    settle(&mut chat, |c| !c.busy).await;
    assert!(
        chat.active.ephemeral && !chat.active.id.is_empty(),
        "{}",
        chat.error
    );
    let temp = chat.active.clone();
    chat.close_temporary(&temp.draft_key);
    chat.list(false);
    settle(&mut chat, |c| !c.waiting("thread/list")).await;
    assert!(!chat.history.iter().any(|t| t.id == temp.id));
}

#[tokio::test]
async fn switch_while_starting_then_navigate_and_manage_inactive_thread() {
    let (mut settings, gateway) = fixture(&[&["live"]], Strategy::Priority).await;
    let home = tempfile::tempdir().unwrap();
    let cwd = home.path().display().to_string();
    settings.projects.push(cwd.clone());
    settings.model = "native-test".into();
    settings.pool = true;
    let mut chat = crate::chat::Chat::with_engine(
        Engine::launch(Default::default(), gateway, Some(home.path().into())),
        &settings,
    );
    settle(&mut chat, |c| c.ready).await;
    chat.draft = "queue-delay-fixture A".into();
    chat.send();
    chat.reset(cwd);
    chat.pool = true;
    chat.model = "native-test".into();
    chat.draft = "quick B".into();
    chat.send();
    settle(&mut chat, |c| {
        !c.busy && !c.background[0].active.id.is_empty()
    })
    .await;
    let b = chat.active.clone();
    let a = chat.background[0].active.clone();
    assert_ne!(a.id, b.id);
    chat.draft = "B draft".into();
    chat.navigate(a.clone());
    settle(&mut chat, |c| !c.busy).await;
    assert!(
        chat.entries
            .iter()
            .any(|e| e.body == "queue-delay-fixture A")
    );
    assert!(chat.entries.iter().all(|e| e.body != "quick B"));
    chat.navigate(b.clone());
    assert!(chat.loading.is_none() && chat.active.id == b.id && chat.draft == "B draft");
    chat.navigate(crate::chat::Thread {
        id: "missing".into(),
        ..Default::default()
    });
    assert_eq!(chat.active.id, b.id);
    chat.navigate(a.clone());
    settle(&mut chat, |c| {
        c.loading.is_none() && !c.waiting("thread/list")
    })
    .await;
    assert_eq!(chat.active.id, a.id);
    chat.change_history(&b.id, "thread/name/set", "renamed B");
    settle(&mut chat, |c| !c.history_pending()).await;
    chat.change_history(&b.id, "thread/archive", "");
    settle(&mut chat, |c| !c.history_pending()).await;
    assert_eq!(chat.active.id, a.id);
    assert!(chat.entries.iter().any(|e| e.body == "Hello native"));
    assert!(!chat.background.iter().any(|s| s.active.id == b.id));
    chat.library.removed.clear();
    chat.change_history(&b.id, "thread/delete", "");
    settle(&mut chat, |c| !c.history_pending()).await;
    assert_eq!(
        chat.library.removed.last().map(|(id, _)| id.as_str()),
        Some(b.id.as_str()),
        "{}",
        chat.error
    );
    assert_eq!(chat.active.id, a.id);
}

#[tokio::test]
#[ignore = "requires a freshly built worker executable and an isolated LOCALAPPDATA directory"]
async fn live_worker_reconnect_without_replay() {
    let local = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap());
    assert!(
        local
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("isolated-worker")
    );
    let (mut settings, gateway) = fixture(&[&["live"]], Strategy::Priority).await;
    let home = tempfile::tempdir().unwrap();
    settings.projects.push(home.path().display().to_string());
    settings.model = "native-test".into();
    settings.pool = true;
    settings.save().unwrap();
    let create = || {
        crate::chat::Chat::with_engine(
            Engine::transport(Default::default(), gateway.clone(), None, true),
            &settings,
        )
    };
    let mut chat = create();
    settle(&mut chat, |c| c.ready).await;
    chat.draft = "queue-delay-fixture worker".into();
    chat.send();
    assert!(chat.submitting());
    chat.handoff().await;
    assert!(!chat.turn.is_empty(), "immediate close lost the turn");
    let thread = chat.active.id.clone();
    let turn = chat.turn.clone();
    assert!(chat.detachable());
    drop(chat);
    tokio::time::sleep(Duration::from_millis(220)).await;
    let mut transport = Engine::transport(Default::default(), gateway.clone(), None, true);
    let greeting = tokio::time::timeout(Duration::from_secs(8), transport.events.recv())
        .await
        .unwrap()
        .unwrap();
    let state = &greeting["workerState"];
    assert_eq!(
        state["returning"], true,
        "worker was replaced during handoff"
    );
    assert_eq!(
        state["ids"],
        json!([thread]),
        "worker did not retain the active thread"
    );
    assert_eq!(
        state["live"][&thread], turn,
        "worker did not retain the turn"
    );
    let mut rejoined = crate::chat::Chat::with_engine(transport, &settings);
    rejoined.dispatch_packet(&Default::default(), greeting);
    settle(&mut rejoined, |c| c.ready && !c.waiting("thread/read")).await;
    assert_eq!(rejoined.active.id, thread);
    assert_eq!(rejoined.turn, turn);
    assert!(rejoined.busy);
    settle(&mut rejoined, |c| !c.busy).await;
    assert_eq!(
        rejoined
            .entries
            .iter()
            .filter(|e| e.body == "Hello native")
            .count(),
        1
    );
    rejoined.worker_request("stats");
    settle(&mut rejoined, |_| gateway.remote.lock().unwrap().is_some()).await;
    assert_eq!(gateway.route_stats().unwrap().total.requests, 1);
    rejoined.draft = "queue-delay-fixture again".into();
    rejoined.send();
    settle(&mut rejoined, |c| !c.turn.is_empty()).await;
    drop(rejoined);
    tokio::time::sleep(Duration::from_secs(7)).await;
    let mut cold = create();
    settle(&mut cold, |c| {
        c.ready && !c.busy && !c.waiting("thread/read")
    })
    .await;
    assert_eq!(cold.active.id, thread);
    assert_eq!(
        cold.entries
            .iter()
            .filter(|e| e.body == "Hello native")
            .count(),
        2
    );
}

#[tokio::test]
#[ignore = "requires a freshly built worker executable and an isolated LOCALAPPDATA directory"]
async fn live_worker_proxy_switch_preserves_draft_access_and_exactly_one_turn() {
    let local = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap());
    assert!(
        local
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("isolated-worker")
    );
    let (mut settings, gateway) = fixture(&[&["live"]], Strategy::Priority).await;
    let home = tempfile::tempdir().unwrap();
    settings.projects.push(home.path().display().to_string());
    settings.model = "native-test".into();
    settings.pool = true;
    settings.save().unwrap();
    let mut chat = crate::chat::Chat::with_engine(
        Engine::transport(Default::default(), gateway.clone(), None, true),
        &settings,
    );
    settle(&mut chat, |c| c.can_restart_network()).await;
    assert_eq!(
        chat.core_route,
        Some(codex_link::network::Route::system(true))
    );
    chat.draft = "queue-delay-fixture proxy".into();
    chat.send();
    settle(&mut chat, |c| !c.turn.is_empty()).await;
    let thread = chat.active.id.clone();
    settings.disable_proxy = true;
    settings.save().unwrap();
    codex_link::network::set_route(codex_link::network::Route::system(false));
    chat.worker_request("network");
    assert!(!chat.can_restart_network());
    chat.restart_network();
    assert!(chat.ready && chat.busy && !chat.turn.is_empty());
    // Even if the UI closes right after changing the setting, reconnecting
    // to the old worker must not submit another message with the old route.
    drop(chat);
    let mut chat = crate::chat::Chat::with_engine(
        Engine::transport(Default::default(), gateway.clone(), None, true),
        &settings,
    );
    settle(&mut chat, |c| c.ready && !c.waiting("thread/read")).await;
    assert_eq!(
        chat.core_route,
        Some(codex_link::network::Route::system(true))
    );
    assert!(chat.proxy_restart_pending);
    assert!(!chat.check_send_route());
    chat.error.clear();
    settle(&mut chat, |c| c.can_restart_network()).await;
    assert_eq!(
        chat.entries
            .iter()
            .filter(|e| e.body == "Hello native")
            .count(),
        1
    );
    chat.access = crate::engine::Access::Full;
    chat.draft = "preserve unsent draft".into();
    chat.temporary = true;
    assert!(!chat.can_restart_network());
    chat.temporary = false;
    for system in [false, true] {
        if system {
            codex_link::network::set_route(codex_link::network::Route::system(true));
            settings.disable_proxy = false;
            settings.save().unwrap();
            chat.worker_request("network");
        }
        chat.restart_network();
        assert!(!chat.ready);
        settle(&mut chat, |c| c.can_restart_network()).await;
        assert_eq!(
            chat.core_route,
            Some(codex_link::network::Route::system(system))
        );
        assert!(!chat.proxy_restart_pending && chat.check_send_route());
        assert_eq!(chat.draft, "preserve unsent draft");
        assert_eq!(chat.active.id, thread);
        assert_eq!(chat.access, crate::engine::Access::Full);
        assert_eq!(
            chat.entries
                .iter()
                .filter(|e| e.body == "Hello native")
                .count(),
            1
        );
        assert!(!chat.loaded);
    }
    chat.worker_request("stats");
    settle(&mut chat, |_| gateway.remote.lock().unwrap().is_some()).await;
    assert_eq!(gateway.route_stats().unwrap().total.requests, 1);
    chat.send();
    settle(&mut chat, |c| !c.busy).await;
    assert_eq!(chat.active.id, thread);
    assert_eq!(
        chat.entries
            .iter()
            .filter(|e| e.body == "Hello native")
            .count(),
        2
    );
}

#[tokio::test]
#[ignore = "requires old and current worker binaries and a fresh isolated LOCALAPPDATA"]
async fn live_worker_upgrade_waits_for_old_turn_and_preserves_draft() {
    use crate::chat::{Chat, WorkerUpdate};
    use crate::config::continuity;
    use std::process::Stdio;
    let local = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap());
    assert!(
        local
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("isolated-worker")
    );
    assert_eq!(std::env::var_os("APPDATA").unwrap(), local.as_os_str());
    assert!(!local.join("codex.rs").exists());
    let (mut settings, gateway) = fixture(&[&["live"]], Strategy::Priority).await;
    let home = tempfile::tempdir().unwrap();
    settings.projects.push(home.path().display().to_string());
    settings.model = "native-test".into();
    settings.pool = true;
    settings.save().unwrap();
    let mut old = tokio::process::Command::new(std::env::var_os("CODEX_RS_LEGACY_WORKER").unwrap())
        .arg("--session-worker")
        .env("NO_PROXY", "*")
        .creation_flags(0x0800_0000)
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let pid = old.id().unwrap();
    let owner = || {
        continuity::read("engine-v1.dpapi").unwrap_or_default()["pid"]
            .as_u64()
            .unwrap_or_default() as u32
    };
    tokio::time::timeout(Duration::from_secs(12), async {
        while owner() != pid {
            assert!(old.try_wait().unwrap().is_none());
            tokio::time::sleep(Duration::from_millis(80)).await;
        }
    })
    .await
    .unwrap();
    let create = |s: &Settings| {
        Chat::with_engine(
            Engine::transport(Default::default(), gateway.clone(), None, true),
            s,
        )
    };
    let mut chat = create(&settings);
    settle(&mut chat, |c| c.ready).await;
    assert_eq!(chat.worker_update, WorkerUpdate::Pending);
    chat.draft = "queue-delay-fixture migrating".into();
    chat.send();
    settle(&mut chat, |c| !c.turn.is_empty()).await;
    let id = chat.active.id.clone();
    let turn = chat.turn.clone();
    drop(chat);
    settings.disable_proxy = true;
    settings.save().unwrap();
    codex_link::network::set_route(codex_link::network::Route::system(false));
    let mut chat = create(&settings);
    settle(&mut chat, |c| c.ready && !c.waiting("thread/read")).await;
    assert!(!chat.check_send_route());
    chat.error.clear();
    assert!(chat.busy && chat.turn == turn);
    chat.restart_network();
    assert!(chat.ready && chat.busy && owner() == pid);
    settle(&mut chat, |c| c.can_restart_network()).await;
    assert_eq!(
        chat.entries
            .iter()
            .filter(|e| e.body == "Hello native")
            .count(),
        1
    );
    chat.draft = "next draft pending".into();
    chat.send();
    assert!(!chat.busy && !chat.error.is_empty());
    assert_eq!(chat.draft, "next draft pending");
    chat.error.clear();
    chat.access = crate::engine::Access::Full;
    chat.restart_network();
    assert_eq!(chat.worker_update, WorkerUpdate::Renewing);
    assert!(!chat.ready);
    let start = std::time::Instant::now();
    settle(&mut chat, |c| c.can_restart_network()).await;
    assert_eq!(chat.worker_update, WorkerUpdate::Current);
    assert!(owner() != pid && owner() != 0);
    assert!(old.try_wait().unwrap().is_some());
    println!("Worker replaced after {:?}", start.elapsed());
    assert_eq!(chat.active.id, id);
    assert_eq!(chat.access, crate::engine::Access::Full);
    assert_eq!(chat.draft, "next draft pending");
    assert_eq!(
        chat.core_route,
        Some(codex_link::network::Route::system(false))
    );
    assert!(!chat.loaded);
    assert_eq!(
        chat.entries
            .iter()
            .filter(|e| e.body == "Hello native")
            .count(),
        1
    );
    chat.send();
    settle(&mut chat, |c| !c.busy).await;
    assert_eq!(chat.active.id, id);
    assert_eq!(
        chat.entries
            .iter()
            .filter(|e| e.body == "Hello native")
            .count(),
        2
    );
    chat.worker_request("stats");
    settle(&mut chat, |_| gateway.remote.lock().unwrap().is_some()).await;
    assert_eq!(gateway.route_stats().unwrap().total.requests, 1);
}

#[tokio::test]
#[ignore = "requires an isolated session worker and an actual background terminal"]
async fn live_worker_checks_background_processes_before_switching() {
    let local = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap());
    assert!(
        local
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("isolated-worker")
    );
    let (mut settings, gateway) = fixture(&[&["live"]], Strategy::Priority).await;
    let project = tempfile::tempdir().unwrap();
    settings.projects.push(project.path().display().to_string());
    settings.model = "native-test".into();
    settings.pool = true;
    settings.save().unwrap();
    let mut chat = crate::chat::Chat::with_engine(
        Engine::transport(Default::default(), gateway.clone(), None, true),
        &settings,
    );
    settle(&mut chat, |c| c.can_restart_network()).await;
    chat.access = crate::engine::Access::Full;
    chat.draft = "hold-background-process-091".into();
    chat.send();
    settle(&mut chat, |c| c.can_restart_network()).await;
    chat.list_processes();
    settle(&mut chat, |c| c.can_restart_network()).await;
    assert_eq!(
        chat.report["data"].as_array().unwrap().len(),
        1,
        "{:?}",
        chat.entries
            .iter()
            .map(|v| v.body.clone())
            .collect::<Vec<_>>()
    );
    let id = chat.report["data"][0]["processId"].clone();
    let thread = chat.active.clone();
    chat.reset(thread.cwd.clone());
    settle(&mut chat, |c| c.can_restart_network()).await;
    settings.disable_proxy = true;
    settings.save().unwrap();
    codex_link::network::set_route(codex_link::network::Route::system(false));
    chat.worker_request("network");
    chat.restart_network();
    settle(&mut chat, |c| c.can_restart_network()).await;
    assert!(chat.check_terminals);
    assert_eq!(
        chat.core_route,
        Some(codex_link::network::Route::system(true))
    );
    chat.open(thread);
    settle(&mut chat, |c| c.can_restart_network()).await;
    chat.list_processes();
    settle(&mut chat, |c| c.can_restart_network()).await;
    assert_eq!(chat.report["data"][0]["processId"], id);
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            tokio::time::sleep(Duration::from_millis(300)).await;
            chat.list_processes();
            settle(&mut chat, |c| c.can_restart_network()).await;
            if chat.report["data"].as_array().unwrap().is_empty() {
                break;
            }
        }
    })
    .await
    .unwrap();
    chat.restart_network();
    settle(&mut chat, |c| c.can_restart_network()).await;
    assert!(!chat.check_terminals);
    assert_eq!(
        chat.core_route,
        Some(codex_link::network::Route::system(false))
    );
}
