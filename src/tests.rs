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
fn compatible_route_keeps_tool_and_reasoning_controls() {
    let mut body = json!({"model":"example","input":"test","tools":[{"type":"function","name":"lookup","strict":true,"parameters":{"type":"object"}}],"tool_choice":{"type":"function","name":"lookup"},"parallel_tool_calls":false,"reasoning":{"effort":"ultra"},"max_output_tokens":512,"text":{"format":{"type":"json_schema","name":"status","schema":{"type":"object"}}}});
    let converted = crate::compat::request(&body).unwrap();
    assert_eq!(converted["tool_choice"]["function"]["name"], "lookup");
    assert_eq!(converted["tools"][0]["function"]["strict"], true);
    assert_eq!(converted["parallel_tool_calls"], false);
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
        tokio::time::sleep(Duration::from_millis(850)).await;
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
    let item = json!({"id":"msg_mock","type":"message","role":"assistant","content":[{"type":"output_text","text":"Hello native"}]});
    let events = [
        json!({"type":"response.created","response":{"id":"resp_local","status":"in_progress"}}),
        json!({"type":"response.output_item.added","output_index":0,"item":{"id":"msg_mock","type":"message","role":"assistant","content":[]}}),
        json!({"type":"response.output_text.delta","item_id":"msg_mock","output_index":0,"content_index":0,"delta":"Hello native"}),
        json!({"type":"response.output_item.done","output_index":0,"item":item}),
        json!({"type":"response.completed","response":{"id":"resp_local","status":"completed","output":[item],"usage":{"input_tokens":10,"output_tokens":2,"total_tokens":12}}}),
    ];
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
                models: "native-test=mock-v1".into(),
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
    let chunks = if completed {
        vec![
            json!({"delta":{"content":"测试"}}),
            json!({"delta":{"content":"成功"},"finish_reason":"stop"}),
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
#[ignore = "requires the local Codex app-server binary"]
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
            String::new(),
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
#[ignore = "requires the local Codex app-server binary"]
async fn codex_round_trip() {
    let (_, gateway) = fixture(&[&["cold"], &["live"]], Strategy::Priority).await;
    let home = tempfile::tempdir().unwrap();
    let cwd = home.path().to_str().unwrap();
    let mut engine = Engine::launch(
        Default::default(),
        gateway.clone(),
        String::new(),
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
    .expect("chat state did not settle");
}

#[tokio::test]
#[ignore = "requires local Codex app-server and Windows PowerShell"]
async fn isolated_mcp_and_skills() {
    let (mut settings, gateway) = fixture(&[&["live"]], Strategy::Priority).await;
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
        'initialize' {@{protocolVersion=$request.params.protocolVersion;capabilities=@{tools=@{}};serverInfo=@{name='fixture';version='1'}}}
        'tools/list' {@{tools=@(@{name='echo';description='Local echo';inputSchema=@{type='object';properties=@{message=@{type='string'}}}})}}
        'tools/call' {@{content=@(@{type='text';text=$request.params.arguments.message})}}
        default {@{}}
    }
    [Console]::WriteLine((ConvertTo-Json -Compress -Depth 12 -InputObject @{jsonrpc='2.0';id=$request.id;result=$result}))
}
"#).unwrap();
    let config = format!(
        "[mcp_servers.fixture]\ncommand = 'powershell.exe'\nargs = ['-NoLogo','-NonInteractive','-NoProfile','-File','{}']\n",
        server.display()
    );
    std::fs::write(home.path().join("config.toml"), config).unwrap();
    settings.projects.push(home.path().display().to_string());
    settings.pool = true;
    settings.model = "native-test".into();
    let mut chat = crate::chat::Chat::with_engine(
        Engine::launch(
            Default::default(),
            gateway,
            String::new(),
            Some(home.path().into()),
        ),
        &settings,
    );
    settle(&mut chat, |chat| chat.ready && !chat.waiting("skills/list")).await;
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
    chat.rpc("mcpServer/tool/call",json!({"threadId":chat.active.id,"server":"fixture","tool":"echo","arguments":{"message":"roundtrip-ok"}}));
    settle(&mut chat, |chat| !chat.waiting("mcpServer/tool/call")).await;
    assert!(chat.catalog.tool_result.contains("roundtrip-ok"));
}

#[tokio::test]
#[ignore = "requires local Codex app-server"]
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
    settings.projects.push(repo.display().to_string());
    let mut chat = crate::chat::Chat::with_engine(
        Engine::launch(Default::default(), gateway, String::new(), Some(home)),
        &settings,
    );
    settle(&mut chat, |chat| chat.ready).await;
    chat.rpc(
        "plugin/list",
        json!({"cwds":[repo],"marketplaceKinds":["local"]}),
    );
    settle(&mut chat, |chat| !chat.waiting("plugin/list")).await;
    let plugin = chat
        .catalog
        .plugins
        .iter()
        .find(|item| item.market == "fixture-only" && item.name == "fixture")
        .unwrap_or_else(|| panic!("catalog errors: {:?}", chat.catalog.warnings))
        .clone();
    assert!(plugin.available && !plugin.installed);
    chat.rpc("plugin/read", plugin.params.clone());
    settle(&mut chat, |chat| !chat.waiting("plugin/read")).await;
    assert_eq!(chat.catalog.detail["summary"]["id"], plugin.id);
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
}

#[tokio::test]
#[ignore = "requires local Codex app-server"]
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
                String::new(),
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
    for prompt in ["queued message", "cancel this"] {
        chat.draft = prompt.into();
        chat.follow_up(true);
        settle(&mut chat, |chat| {
            !chat.waiting("thread/queue/add") && !chat.waiting("thread/queue/list")
        })
        .await;
    }
    assert_eq!(chat.queued.len(), 2);
    chat.rpc(
        "thread/queue/delete",
        json!({"threadId":chat.active.id,"queuedSubmissionId":chat.queued[1]["id"]}),
    );
    settle(&mut chat, |chat| chat.queued.len() == 1).await;
    settle(&mut chat, |chat| {
        chat.queued.is_empty()
            && !chat.busy
            && chat
                .entries
                .iter()
                .any(|entry| entry.body == "queued message")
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
    chat.goal_action("clear");
    settle(&mut chat, |chat| !chat.goal_pending).await;
    assert!(chat.goal.is_null());
}

#[tokio::test]
#[ignore = "requires the local Codex app-server binary"]
async fn two_turns_and_reload() {
    let (mut settings, gateway) = fixture(&[&["live"]], Strategy::Priority).await;
    let home = tempfile::tempdir().unwrap();
    settings.projects.push(home.path().display().to_string());
    settings.model = "native-test".into();
    settings.pool = true;
    let create = || {
        crate::chat::Chat::with_engine(
            Engine::launch(
                Default::default(),
                gateway.clone(),
                String::new(),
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
    chat.access = crate::engine::Access::Full;
    chat.plan_mode = true;
    chat.reset(home.path().display().to_string());
    assert_eq!(chat.access, crate::engine::Access::ReadOnly);
    assert!(!chat.confirm_full_access);
    assert!(!chat.plan_mode);
}

#[tokio::test]
#[ignore = "requires the local Codex app-server binary"]
async fn engine_accepts_all_access_modes() {
    let (_, gateway) = fixture(&[&["live"]], Strategy::Priority).await;
    let home = tempfile::tempdir().unwrap();
    let mut engine = Engine::launch(
        Default::default(),
        gateway,
        String::new(),
        Some(home.path().to_owned()),
    );
    wait(&mut engine, |message| {
        message["id"] == 0 && message["result"].is_object()
    })
    .await;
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
