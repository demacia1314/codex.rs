use crate::gateway::Gateway;
use anyhow::{Context, Result, bail};
use eframe::egui::Context as UiContext;
use serde_json::{Value, json};
use std::{
    env,
    path::{Path, PathBuf},
    process::Stdio,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
    sync::mpsc,
    task::JoinHandle,
};

pub const POOL: &str = "codex_relay";
const RELAY_KEY: &str = "CODEX_RELAY_KEY";
const HIDDEN: u32 = 0x08000000;

pub struct Engine {
    pub events: mpsc::Receiver<Value>,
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
    pub fn launch(ctx: UiContext, gateway: Gateway, home: Option<PathBuf>) -> Self {
        let (outbound, recv) = mpsc::unbounded_channel();
        let (send, events) = mpsc::channel(512);
        let handle = tokio::spawn(async move {
            let result = run(&ctx, &gateway, home.as_deref(), recv, &send).await;
            if let Err(error) = result {
                let _ = send.send(json!({"method":"client/disconnected","params":{"message":format!("{error:#}")}})).await;
                ctx.request_repaint();
            }
        });
        Self {
            events,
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

async fn run(
    ctx: &UiContext,
    gateway: &Gateway,
    home: Option<&Path>,
    mut recv: mpsc::UnboundedReceiver<Value>,
    send: &mpsc::Sender<Value>,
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
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let initialize = json!({"id":0,"method":"initialize","params":{"clientInfo":{"name":env!("CARGO_PKG_NAME"),"title":crate::APP_NAME,"version":env!("CARGO_PKG_VERSION")},"capabilities":{"experimentalApi":true}}});
    input
        .write_all(format!("{initialize}\n").as_bytes())
        .await?;
    let deadline = tokio::time::sleep(std::time::Duration::from_secs(45));
    tokio::pin!(deadline);
    let mut initialized = false;
    loop {
        tokio::select! {
            _ = &mut deadline, if !initialized => {
                bail!("{}", crate::i18n::text("内置引擎启动超时，请重新连接"));
            },
            packet = recv.recv(), if initialized => {
                let Some(packet) = packet else {return Ok(())};
                let mut buf = serde_json::to_vec(&packet)?;
                buf.push(b'\n');
                input.write_all(&buf).await?;
            },
            line = lines.next_line() => {
                let Some(line) = line? else { bail!("{}", crate::i18n::text("内置引擎已退出，请检查配置并重连")) };
                let Ok(message) = serde_json::from_str::<Value>(&line) else {continue};
                if message["id"] == 0 && message.get("method").is_none() && !initialized {
                    if !message["result"].is_object() {
                        bail!("{}", message["error"]["message"].as_str().unwrap_or_else(|| crate::i18n::text("启动内置引擎失败")));
                    }
                    input.write_all(b"{\"method\":\"initialized\",\"params\":{}}\n").await?;
                    initialized = true;
                }
                if message["method"].as_str().is_some_and(|method| method.starts_with("codex/event/")) {continue;}
                if send.send(message).await.is_err() { return Ok(()); }
                ctx.request_repaint();
            }
        }
    }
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
        .map(|path| json!({"type":"localImage","path":path}))
        .collect();
    input.push(json!({"type":"text","text":text,"text_elements":[]}));
    let mut params = json!({"threadId":thread,"input":input});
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
mod tests {
    use super::*;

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
}
