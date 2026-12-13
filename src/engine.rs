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

pub async fn binary(override_path: &str) -> Result<PathBuf> {
    if !override_path.is_empty() {
        let path = PathBuf::from(override_path);
        if path.is_absolute() && path.is_file() {
            return Ok(path);
        }
        if crate::i18n::english() {
            bail!("The selected codex.exe does not exist")
        } else {
            bail!("指定的 codex.exe 不存在")
        };
    }
    if let Some(path) = env::var_os("CODEX_APP_RUNTIME_CLI_PATH")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute() && path.is_file())
    {
        return Ok(path);
    }
    if let Some(root) = env::var_os("SystemRoot") {
        let shell = PathBuf::from(root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        if let Ok(result) = Command::new(shell)
            .creation_flags(HIDDEN)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "(Get-AppxPackage -Name OpenAI.Codex | Select-Object -First 1).InstallLocation",
            ])
            .output()
            .await
        {
            let root = String::from_utf8_lossy(&result.stdout);
            let path = PathBuf::from(root.trim()).join(r"app\resources\codex.exe");
            if path.is_absolute() && path.is_file() {
                return Ok(path);
            }
        }
    }
    if let Some(root) = env::var_os("APPDATA") {
        let vendor = PathBuf::from(root).join(r"npm\node_modules\@openai\codex\node_modules\@openai\codex-win32-x64\vendor\x86_64-pc-windows-msvc");
        for relative in [r"bin\codex.exe", r"codex\codex.exe"] {
            let path = vendor.join(relative);
            if path.is_file() {
                return Ok(path);
            }
        }
    }
    if let Some(paths) = env::var_os("PATH") {
        for base in env::split_paths(&paths).filter(|base| base.is_absolute()) {
            let path = base.join("codex.exe");
            if path.is_file() {
                return Ok(path);
            }
        }
    }
    if crate::i18n::english() {
        bail!("Codex engine not found. Select codex.exe in settings")
    } else {
        bail!("未找到 Codex 引擎，请在设置中选择 codex.exe")
    }
}

impl Engine {
    pub fn launch(ctx: UiContext, gateway: Gateway, path: String, home: Option<PathBuf>) -> Self {
        let (outbound, recv) = mpsc::unbounded_channel();
        let (send, events) = mpsc::channel(512);
        let handle = tokio::spawn(async move {
            let result = run(&ctx, &gateway, &path, home.as_deref(), recv, &send).await;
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
    path: &str,
    home: Option<&Path>,
    mut recv: mpsc::UnboundedReceiver<Value>,
    send: &mpsc::Sender<Value>,
) -> Result<()> {
    let executable = binary(path).await?;
    let (address, task) = gateway.serve().await?;
    let _listener = Listener(task);
    let config = format!(
        r#"model_providers.{POOL}={{name="codex-relay",base_url="{address}",env_key="{RELAY_KEY}",wire_api="responses",request_max_retries=0,stream_max_retries=0,supports_websockets=false}}"#
    );
    let mut command = Command::new(executable);
    command
        .args(["app-server", "-c", &config])
        .env(RELAY_KEY, &gateway.token)
        .env_remove("CODEX_THREAD_ID")
        .env_remove("CODEX_SESSION_ID")
        .env_remove("CODEX_INTERNAL_ORIGINATOR_OVERRIDE")
        .creation_flags(HIDDEN)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    if let Some(home) = home {
        command.env("CODEX_HOME", home).current_dir(home);
    }
    let mut child = command
        .spawn()
        .context(crate::i18n::text("启动 Codex 失败"))?;
    let mut input = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let initialize = json!({"id":0,"method":"initialize","params":{"clientInfo":{"name":env!("CARGO_PKG_NAME"),"title":crate::APP_NAME,"version":env!("CARGO_PKG_VERSION")},"capabilities":{"experimentalApi":true}}});
    input
        .write_all(format!("{initialize}\n").as_bytes())
        .await?;
    loop {
        tokio::select! {
            packet = recv.recv() => {
                let Some(packet) = packet else {return Ok(())};
                let mut buf = serde_json::to_vec(&packet)?;
                buf.push(b'\n');
                input.write_all(&buf).await?;
            },
            line = lines.next_line() => {
                let Some(line) = line? else {if crate::i18n::english() { bail!("Codex exited. Check the engine path and configuration") } else { bail!("Codex 进程已退出，请检查引擎路径和配置") }};
                let Ok(message) = serde_json::from_str::<Value>(&line) else {continue};
                if message["id"] == 0 && message.get("result").is_some() {
                    input.write_all(b"{\"method\":\"initialized\",\"params\":{}}\n").await?;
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
