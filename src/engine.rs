use crate::gateway::Gateway;
use anyhow::{Context, Result, bail};
use eframe::egui::Context as UiContext;
use serde_json::{Value, json};
use std::{
    env,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    process::Command,
    sync::mpsc,
    task::JoinHandle,
};

pub mod worker;

// Scope proxy overrides to the engine process, never the multithreaded UI or
// other apps. Keep loopback relay keys off proxies, including on first launch.
fn core_network(command: &mut Command, route: &codex_link::network::Route) {
    use codex_link::network::Route;
    if let Route::Custom(_) = route {
        for name in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"] {
            command.env(name, route.as_str());
        }
        command.env("NO_PROXY", "localhost,127.0.0.0/8,127.0.0.1,::1");
        return;
    }
    if *route == Route::Direct {
        for name in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"] {
            command.env_remove(name);
        }
        // hyper-util matches names and IP ranges separately.
        command.env("NO_PROXY", "*,0.0.0.0/0,::/0");
        return;
    }
    let mut bypass = env::var("NO_PROXY").unwrap_or_default();
    if bypass.is_empty()
        && let Ok(internet) = windows_registry::CURRENT_USER
            .open(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings")
        && internet.get_u32("ProxyEnable").unwrap_or(0) != 0
    {
        bypass = internet
            .get_string("ProxyOverride")
            .unwrap_or_default()
            .replace(';', ",")
            .replace("*.", "");
    }
    for host in ["127.0.0.1", "localhost", "::1"] {
        if !bypass
            .split(',')
            .any(|h| h.trim().eq_ignore_ascii_case(host))
        {
            if !bypass.is_empty() {
                bypass.push(',');
            }
            bypass.push_str(host);
        }
    }
    command.env("NO_PROXY", bypass);
}

pub const POOL: &str = "codex_relay";
const RELAY_KEY: &str = "CODEX_RELAY_KEY";
const HIDDEN: u32 = 0x08000000;

pub struct Engine {
    pub events: mpsc::Receiver<Value>,
    pub persistent: bool,
    pub(super) local_route: Option<codex_link::network::Route>,
    pub(super) sessions: Option<PathBuf>,
    outbound: mpsc::UnboundedSender<Value>,
    handle: JoinHandle<()>,
}

struct Listener(JoinHandle<()>);

impl Drop for Listener {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl Engine {
    #[cfg(test)]
    pub fn test_channel() -> (Self, mpsc::UnboundedReceiver<Value>) {
        let (outbound, wire) = mpsc::unbounded_channel();
        let (_, events) = mpsc::channel(1);
        (
            Self {
                outbound,
                events,
                persistent: false,
                local_route: None,
                sessions: None,
                handle: tokio::spawn(async {}),
            },
            wire,
        )
    }
    pub fn desktop(ctx: UiContext, gateway: Gateway) -> Self {
        Self::transport(ctx, gateway, None, !cfg!(any(test, feature = "ui-smoke")))
    }
    pub fn launch(ctx: UiContext, gateway: Gateway, home: Option<PathBuf>) -> Self {
        Self::transport(ctx, gateway, home, false)
    }
    pub(crate) fn transport(
        ctx: UiContext,
        gateway: Gateway,
        home: Option<PathBuf>,
        persistent: bool,
    ) -> Self {
        let (outbound, recv) = mpsc::unbounded_channel();
        let (send, events) = mpsc::channel(512);
        let sessions = home
            .clone()
            .or_else(|| crate::runtime::home().ok())
            .map(|dir| dir.join("sessions"));
        let route = codex_link::network::route();
        let local_route = (!persistent).then(|| route.clone());
        let handle = tokio::spawn(async move {
            let result = if persistent {
                worker::connect(&ctx, &gateway, recv, &send).await
            } else {
                run(&ctx, &gateway, home.as_deref(), recv, &send, &route).await
            };
            if let Err(error) = result {
                let _ = send.send(json!({"method":"client/disconnected","params":{"message":format!("{error:#}")}})).await;
                ctx.request_repaint();
            }
        });
        Self {
            events,
            persistent,
            local_route,
            sessions,
            outbound,
            handle,
        }
    }

    pub fn send(&self, message: Value) -> bool {
        self.outbound.send(message).is_ok()
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

// Keep draining stdout while a large prompt, image or tool result is queued on
// stdin. The child may itself be waiting for space to send notifications.
async fn write_requests(
    mut input: impl AsyncWrite + Unpin,
    mut recv: mpsc::UnboundedReceiver<Value>,
) -> Result<()> {
    input
        .write_all(b"{\"method\":\"initialized\",\"params\":{}}\n")
        .await?;
    let mut buf = Vec::with_capacity(4096);
    while let Some(packet) = recv.recv().await {
        serde_json::to_writer(&mut buf, &packet)?;
        drop(packet);
        buf.push(b'\n');
        input.write_all(&buf).await?;
        recycle(&mut buf);
    }
    Ok(())
}

const DELTA_WINDOW: Duration = Duration::from_millis(4);
const DELTA_BYTES: usize = 8 * 1024;
const DELTA_PARTS: usize = 64;
const BUFFER_KEEP: usize = 64 * 1024;

fn recycle(bytes: &mut Vec<u8>) {
    if bytes.capacity() > BUFFER_KEEP {
        *bytes = Vec::new();
    } else {
        bytes.clear();
    }
}

// Fast path for the exact notification shapes emitted by the embedded engine.
// New fields, RPC requests and future variants keep their full JSON envelopes.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Delta<'a> {
    method: &'a str,
    #[serde(borrow)]
    params: DeltaParams<'a>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DeltaParams<'a> {
    thread_id: &'a str,
    turn_id: &'a str,
    item_id: &'a str,
    #[serde(borrow)]
    delta: std::borrow::Cow<'a, str>,
    #[serde(default, deserialize_with = "summary_index")]
    summary_index: Option<u64>,
}

// Distinguish a missing index from an unexpected explicit null.
fn summary_index<'de, D: serde::Deserializer<'de>>(
    de: D,
) -> std::result::Result<Option<u64>, D::Error> {
    <u64 as serde::Deserialize>::deserialize(de).map(Some)
}

#[derive(Default)]
struct Burst {
    packet: Option<Value>,
    parts: usize,
}

impl Burst {
    fn take(&mut self) -> Option<Value> {
        self.parts = 0;
        self.packet.take()
    }

    fn append(&mut self, bytes: &[u8]) -> bool {
        let Some(packet) = self.packet.as_mut() else {
            return false;
        };
        let Ok(delta) = serde_json::from_slice::<Delta<'_>>(bytes) else {
            return false;
        };
        let part = delta.params;
        if packet["method"] != delta.method {
            return false;
        }
        let params = &mut packet["params"];
        if params["threadId"] != part.thread_id
            || params["turnId"] != part.turn_id
            || params["itemId"] != part.item_id
            || params["summaryIndex"].as_u64() != part.summary_index
        {
            return false;
        }
        let Value::String(text) = &mut params["delta"] else {
            return false;
        };
        if text.len() + part.delta.len() > DELTA_BYTES {
            return false;
        }
        text.push_str(&part.delta);
        self.parts += 1;
        true
    }

    fn eligible(message: &Value) -> bool {
        if message.as_object().is_none_or(|fields| fields.len() != 2) {
            return false;
        }
        let params = &message["params"];
        let fields = match message["method"].as_str() {
            Some(
                "item/agentMessage/delta" | "item/commandExecution/outputDelta" | "item/plan/delta",
            ) => 4,
            Some("item/reasoning/summaryTextDelta") if params["summaryIndex"].is_u64() => 5,
            _ => return false,
        };
        params.as_object().is_some_and(|obj| obj.len() == fields)
            && ["threadId", "turnId", "itemId"]
                .iter()
                .all(|&key| params[key].as_str().is_some_and(|s| !s.is_empty()))
            && params["delta"]
                .as_str()
                .is_some_and(|text| text.len() < DELTA_BYTES)
    }

    // At most two sends: flush earlier text, then deliver the control message.
    // No allocation for a Vec of events and no reordering across RPC boundaries.
    fn push(&mut self, line: &[u8]) -> Result<[Option<Value>; 2]> {
        if line.iter().all(u8::is_ascii_whitespace) {
            return Ok([None, None]);
        }
        if line.len() <= BUFFER_KEEP && self.append(line) {
            let full = self.parts >= DELTA_PARTS
                || self
                    .packet
                    .as_ref()
                    .and_then(|v| v["params"]["delta"].as_str())
                    .is_some_and(|s| s.len() >= DELTA_BYTES);
            return Ok([if full { self.take() } else { None }, None]);
        }
        let message: Value = serde_json::from_slice(line).context(if crate::i18n::english() {
            "Invalid engine response"
        } else {
            "内置引擎返回了无效消息"
        })?;
        if message["method"]
            .as_str()
            .is_some_and(|name| name.starts_with("codex/event/"))
        {
            return Ok([None, None]);
        }
        // The bundled server exposes image-only completions on this stream.
        // Drop other raw items before crossing the UI pipe or caching anything.
        if message["method"] == "rawResponseItem/completed"
            && message["params"]["item"]["type"] != "image_generation_call"
        {
            return Ok([None, None]);
        }
        let previous = self.take();
        if line.len() <= BUFFER_KEEP && Self::eligible(&message) {
            self.parts = 1;
            self.packet = Some(message);
            Ok([previous, None])
        } else {
            Ok([previous, Some(message)])
        }
    }
}

async fn emit(
    ctx: &UiContext,
    send: &mpsc::Sender<Value>,
    packet: Value,
    batched: bool,
) -> Result<()> {
    send.send(packet)
        .await
        .map_err(|_| anyhow::anyhow!("UI receiver closed"))?;
    // A single producer owns this channel. The UI drains it until empty or
    // explicitly schedules another frame when its per-frame budget expires.
    if !batched {
        ctx.request_repaint();
    } else if send.capacity() >= send.max_capacity() - 1 {
        ctx.request_repaint_after(DELTA_WINDOW);
    }
    Ok(())
}

async fn pump(
    ctx: &UiContext,
    send: &mpsc::Sender<Value>,
    mut reader: impl AsyncBufRead + Unpin,
    writer: impl std::future::Future<Output = Result<()>>,
) -> Result<()> {
    let deadline = tokio::time::sleep(Duration::from_secs(45));
    let flush = tokio::time::sleep(DELTA_WINDOW);
    tokio::pin!(writer, deadline, flush);
    let mut initialized = false;
    let mut buffer = Vec::with_capacity(4096);
    let mut burst = Burst::default();
    let result = async {
        loop {
            tokio::select! {
                _ = &mut deadline, if !initialized => {
                    bail!("{}", crate::i18n::text("内置引擎启动超时，请重新连接"));
                }
                result = &mut writer, if initialized => return result,
                _ = &mut flush, if burst.packet.is_some() => {
                    if let Some(text)=burst.take() {
                        emit(ctx,send,text,true).await?;
                    }
                }
                // read_until is cancellation-safe; a timer firing mid-line
                // leaves any partial UTF-8 sequence in the reusable buffer.
                read = reader.read_until(b'\n', &mut buffer) => {
                    if read? == 0 && buffer.is_empty() {
                        bail!("{}", crate::i18n::text("内置引擎已退出，请检查配置并重连"));
                    }
                    let was_empty = burst.packet.is_none();
                    let [text, control] = burst.push(&buffer)?;
                    recycle(&mut buffer);
                    if burst.packet.is_some() && (was_empty || text.is_some()) {
                        flush.as_mut().reset(tokio::time::Instant::now() + DELTA_WINDOW);
                    }
                    if let Some(text)=text {
                        emit(ctx,send,text,true).await?;
                    }
                    if let Some(message)=control {
                        if !initialized && message["id"] == 0 && message.get("method").is_none() {
                            if !message["result"].is_object() {
                                bail!("{}", message["error"]["message"].as_str().unwrap_or_else(|| crate::i18n::text("启动内置引擎失败")));
                            }
                            initialized = true;
                        }
                        emit(ctx,send,message,false).await?;
                    }
                }
            }
        }
    }.await;
    // Preserve the final fragments before reporting EOF or malformed input.
    if let Some(text) = burst.take() {
        emit(ctx, send, text, true).await?;
    }
    result
}

async fn run(
    ctx: &UiContext,
    gateway: &Gateway,
    home: Option<&Path>,
    recv: mpsc::UnboundedReceiver<Value>,
    send: &mpsc::Sender<Value>,
    route: &codex_link::network::Route,
) -> Result<()> {
    let home = match home {
        Some(home) => home.to_owned(),
        None => crate::runtime::home()?,
    };
    let executable = tokio::task::spawn_blocking(crate::runtime::prepare).await??;
    std::fs::create_dir_all(&home)?;
    let (address, task) = gateway.serve().await?;
    let _listener = Listener(task);
    let port = reqwest::Url::parse(&address)?
        .port()
        .context("Missing relay port")?;
    let mut paths = vec![
        executable
            .parent()
            .context("Missing runtime directory")?
            .to_owned(),
    ];
    paths.extend(env::split_paths(&env::var_os("PATH").unwrap_or_default()));
    let mut command = Command::new(executable);
    core_network(&mut command, route);
    command
        .current_dir(&home)
        .env("CODEX_HOME", &home)
        .env("PATH", env::join_paths(paths)?)
        .env("CODEX_RS_RELAY_PORT", port.to_string())
        .env(RELAY_KEY, &gateway.token)
        .env_remove("CODEX_SQLITE_HOME")
        .env_remove("CODEX_APP_RUNTIME_CLI_PATH")
        .env_remove("CODEX_ACCESS_TOKEN")
        .env_remove("CODEX_API_KEY")
        .env_remove("CODEX_THREAD_ID")
        .env_remove("CODEX_SESSION_ID")
        .env_remove("CODEX_TOOL_CALL_ID")
        .env_remove("CODEX_INTERNAL_ORIGINATOR_OVERRIDE")
        .env_remove("CODEX_WINDOWS_REGISTERED_CORE")
        .env_remove("CODEX_WINDOWS_SANDBOX_PACKAGE_FAMILY")
        .env_remove("CODEX_APP_TOOLS_PIPE_PATH")
        .env_remove("CODEX_MCP_NODE_PATH")
        .creation_flags(HIDDEN)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let mut child = command
        .spawn()
        .context(crate::i18n::text("启动内置引擎失败"))?;
    let mut input = child.stdin.take().unwrap();
    let reader = BufReader::with_capacity(32 * 1024, child.stdout.take().unwrap());
    let initialize = json!({"id":0,"method":"initialize","params":{"clientInfo":{"name":env!("CARGO_PKG_NAME"),"title":crate::APP_NAME,"version":env!("CARGO_PKG_VERSION")},"capabilities":{"experimentalApi":true}}});
    input
        .write_all(format!("{initialize}\n").as_bytes())
        .await?;
    pump(ctx, send, reader, write_requests(input, recv)).await
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum Access {
    #[default]
    ReadOnly,
    Workspace,
    Full,
}

impl Access {
    pub fn sandbox(self) -> &'static str {
        match self {
            Self::ReadOnly => "read-only",
            Self::Workspace => "workspace-write",
            Self::Full => "danger-full-access",
        }
    }

    pub fn approval(self) -> &'static str {
        if self == Self::Full {
            "never"
        } else {
            "on-request"
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::ReadOnly => crate::i18n::text("只读"),
            Self::Workspace => crate::i18n::text("工作区写入"),
            Self::Full => crate::i18n::text("完全访问"),
        }
    }
}

pub fn thread_params(cwd: &str, access: Access, pool: bool, model: &str) -> Value {
    let mut params = json!({"cwd":cwd,"sandbox":access.sandbox(),"approvalPolicy":access.approval(),"approvalsReviewer":"user"});
    if pool {
        params["modelProvider"] = json!(POOL);
    }
    if !model.is_empty() {
        params["model"] = json!(model);
    }
    params
}

pub fn turn_params(
    thread: &str,
    model: &str,
    effort: &str,
    text: &str,
    images: &[String],
) -> Value {
    let mut input: Vec<Value> = images
        .iter()
        .filter(|path| !crate::media::file(path))
        .map(|path| json!({"type":if crate::media::audio(path){"localAudio"}else{"localImage"},"path":path}))
        .collect();
    let text = crate::media::with_files(text, images);
    if !text.trim().is_empty() {
        let mut part = json!({"type":"text","text_elements":[]});
        part["text"] = Value::String(text);
        input.push(part);
    }
    let mut params = json!({"threadId":thread});
    params["input"] = Value::Array(input);
    if !model.is_empty() {
        params["model"] = json!(model);
    }
    if !effort.is_empty() {
        params["effort"] = json!(effort);
    }
    params
}

pub fn collaboration(plan: bool, model: &str, effort: &str) -> Value {
    json!({"mode":if plan {"plan"} else {"default"},"settings":{"model":model,"reasoning_effort":if effort.is_empty() {None} else {Some(effort)},"developer_instructions":null}})
}

#[cfg(test)]
#[tokio::test]
async fn writer_keeps_handshake_and_large_requests_in_order_under_backpressure() {
    let (writer, reader) = tokio::io::duplex(13);
    let (send, recv) = mpsc::unbounded_channel();
    let large = json!({"id":1, "params": {"text":"a\nβ".repeat(2048)}});
    send.send(large.clone()).unwrap();
    send.send(json!({"id":2})).unwrap();
    drop(send);
    let read = async {
        let mut lines = BufReader::new(reader).lines();
        for expected in [
            json!({"method":"initialized","params":{}}),
            large,
            json!({"id":2}),
        ] {
            let line = lines.next_line().await.unwrap().unwrap();
            assert_eq!(serde_json::from_str::<Value>(&line).unwrap(), expected);
        }
        assert!(lines.next_line().await.unwrap().is_none());
    };
    let (written, ()) = tokio::join!(write_requests(writer, recv), read);
    written.unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn document_attachments_are_quoted_references_and_audio_stays_native() {
        let files = [
            r"C:\project\测试 项目.PDF",
            r"C:\project\notes",
            r"C:\project\photo.jpg",
            r"C:\recording.WAV",
            r"C:\music.mp3",
        ]
        .map(String::from);
        let file_only = turn_params("thread", "", "", "", &files[..2]);
        assert_eq!(
            file_only["input"],
            json!([{"type":"text","text":"@\"C:\\project\\测试 项目.PDF\"\n@\"C:\\project\\notes\"","text_elements":[]}])
        );
        let msg = turn_params("thread", "", "", "Summarize", &files);
        let input = &msg["input"];
        assert_eq!(input.as_array().unwrap().len(), 4);
        assert_eq!(input[0], json!({"type":"localImage","path":files[2]}));
        assert_eq!(input[1], json!({"type":"localAudio","path":files[3]}));
        assert_eq!(input[2], json!({"type":"localAudio","path":files[4]}));
        assert_eq!(
            input[3]["text"],
            format!(
                "Summarize\n{}",
                file_only["input"][0]["text"].as_str().unwrap()
            )
        );

        let item =
            crate::chat::Entry::parse(&json!({"type":"userMessage","content":input}), "turn")
                .unwrap();
        assert_eq!(item.body, "Summarize");
        assert_eq!(
            item.media,
            [&files[2], &files[3], &files[4], &files[0], &files[1]].map(Clone::clone)
        );
        let item = crate::chat::Entry::parse(
            &json!({"type":"userMessage","content":file_only["input"]}),
            "turn",
        )
        .unwrap();
        assert!(item.body.is_empty());
        assert_eq!(item.media, files[..2]);
    }

    #[test]
    fn permission_modes_use_real_engine_policies() {
        for (access, sandbox, approval) in [
            (Access::ReadOnly, "read-only", "on-request"),
            (Access::Workspace, "workspace-write", "on-request"),
            (Access::Full, "danger-full-access", "never"),
        ] {
            let params = thread_params("C:\\work", access, true, "coding");
            assert_eq!(params["sandbox"], sandbox);
            assert_eq!(params["approvalPolicy"], approval);
            assert_eq!(params["approvalsReviewer"], "user");
            assert_eq!(params["modelProvider"], POOL);
        }
        assert!(
            thread_params("C:\\work", Access::ReadOnly, false, "")
                .get("modelProvider")
                .is_none()
        );
    }

    #[test]
    fn collaboration_mode_can_return_to_default() {
        let plan = collaboration(true, "coding", "high");
        assert_eq!(plan["mode"], "plan");
        assert_eq!(plan["settings"]["model"], "coding");
        assert_eq!(plan["settings"]["reasoning_effort"], "high");
        let normal = collaboration(false, "coding", "");
        assert_eq!(normal["mode"], "default");
        assert!(normal["settings"]["reasoning_effort"].is_null());
    }

    fn delta(method: &str, item: &str, text: &str) -> Value {
        json!({"method":method,"params":{"threadId":"线程","turnId":"第一轮","itemId":item,"delta":text}})
    }

    fn enqueue(burst: &mut Burst, packet: &Value, delivered: &mut Vec<Value>) {
        delivered.extend(
            burst
                .push(&serde_json::to_vec(packet).unwrap())
                .unwrap()
                .into_iter()
                .flatten(),
        );
    }

    #[test]
    fn dense_chinese_deltas_preserve_every_character_and_reduce_event_count() {
        let mut burst = Burst::default();
        let mut delivered = Vec::new();
        let pieces = ["正", "在", "处理", "。", "\n", "🦀", "\"", "组件\\接口"];
        let mut expected = String::new();
        for index in 0..4096 {
            let text = pieces[index % pieces.len()];
            expected.push_str(text);
            enqueue(
                &mut burst,
                &delta("item/agentMessage/delta", "消息", text),
                &mut delivered,
            );
        }
        delivered.extend(burst.take());
        let actual: String = delivered
            .iter()
            .map(|item| item["params"]["delta"].as_str().unwrap())
            .collect();
        assert_eq!(actual, expected);
        eprintln!(
            "Chinese RPC burst: 4096 deltas -> {} UI events, {} UTF-8 bytes preserved",
            delivered.len(),
            actual.len()
        );
        assert_eq!(delivered.len(), 64);
        assert!(
            delivered
                .iter()
                .all(|item| item["params"]["delta"].as_str().unwrap().len() <= DELTA_BYTES)
        );
    }

    #[test]
    fn flushes_before_control_packets_and_never_merges_different_scopes() {
        let a = delta("item/agentMessage/delta", "a", "甲");
        let mut turn = a.clone();
        turn["params"]["turnId"] = json!("第二轮");
        let mut thread = turn.clone();
        thread["params"]["threadId"] = json!("线程二");
        let mut item = thread.clone();
        item["params"]["itemId"] = json!("b");
        let mut method = item.clone();
        method["method"] = json!("item/commandExecution/outputDelta");
        let mut summary = delta("item/reasoning/summaryTextDelta", "a", "摘要");
        summary["params"]["summaryIndex"] = json!(0);
        let mut next = summary.clone();
        next["params"]["summaryIndex"] = json!(1);
        let mut extension = next.clone();
        extension["params"]["additionalField"] = json!(42);
        let mut request = a.clone();
        request["id"] = json!(7);
        let expected = vec![
            a.clone(),
            turn,
            thread,
            item,
            method,
            summary,
            next,
            extension.clone(),
            extension,
            a.clone(),
            request,
            a.clone(),
            json!({"method":"item/completed","params":{"item":{"id":"a"}}}),
            a.clone(),
            json!({"id":7,"result":{}}),
            a,
        ];
        let mut burst = Burst::default();
        let mut delivered = Vec::new();
        for msg in &expected {
            enqueue(&mut burst, msg, &mut delivered);
        }
        delivered.extend(burst.take());
        assert_eq!(delivered, expected);
    }

    #[test]
    fn oversized_deltas_are_passed_through_and_never_split_mid_character() {
        let near = delta("item/plan/delta", "p", &"中".repeat(DELTA_BYTES / 3));
        let small = delta("item/plan/delta", "p", "文");
        let large = delta("item/plan/delta", "p", &"测试".repeat(DELTA_BYTES));
        let mut burst = Burst::default();
        let mut delivered = Vec::new();
        for msg in [&near, &small, &large] {
            enqueue(&mut burst, msg, &mut delivered);
        }
        delivered.extend(burst.take());
        assert_eq!(delivered, [near, small, large]);
        let mut buffer = vec![0u8; BUFFER_KEEP + 1];
        recycle(&mut buffer);
        assert!(buffer.capacity() <= BUFFER_KEEP);
    }

    #[tokio::test]
    async fn timer_flushes_sparse_text_and_preserves_partial_lines_and_eof() {
        let ctx = UiContext::default();
        let (mut tx, rx) = tokio::io::duplex(4096);
        let (send, mut events) = mpsc::channel(16);
        let first = delta("item/agentMessage/delta", "item", "先");
        let last = delta("item/agentMessage/delta", "item", "后");
        let line = serde_json::to_vec(&last).unwrap();
        let split = line.iter().position(|&byte| byte >= 0x80).unwrap() + 1;
        let read = pump(&ctx, &send, BufReader::new(rx), std::future::pending());
        let feed = async {
            tx.write_all(format!("{first}\n").as_bytes()).await.unwrap();
            tx.write_all(&line[..split]).await.unwrap();
            // No additional bytes are written until the sparse packet arrives.
            assert_eq!(events.recv().await.unwrap(), first);
            tx.write_all(&line[split..]).await.unwrap();
            tx.write_all(b"\n").await.unwrap();
            drop(tx);
            assert_eq!(events.recv().await.unwrap(), last);
        };
        let (result, ()) =
            tokio::time::timeout(Duration::from_secs(3), async { tokio::join!(read, feed) })
                .await
                .unwrap();
        assert!(result.is_err());
        assert!(events.try_recv().is_err());
    }

    #[tokio::test]
    async fn invalid_json_does_not_discard_the_last_valid_delta() {
        let ctx = UiContext::default();
        let (send, mut events) = mpsc::channel(4);
        let first = delta("item/commandExecution/outputDelta", "terminal", "完成");
        let bytes = format!("{first}\ninvalid-data\n");
        let result = pump(&ctx, &send, bytes.as_bytes(), std::future::pending()).await;
        assert!(result.is_err());
        assert_eq!(events.try_recv().unwrap(), first);
    }
}
