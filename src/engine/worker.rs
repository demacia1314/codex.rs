//! A UI can detach from its app-server while an actual turn is alive. The worker
//! owns stdio AND the relay. Only IDs survive worker exit, never replay prompts.
use super::*;
use crate::config::{Settings, continuity as store};
use anyhow::ensure;
use std::{
    collections::{BTreeMap, HashMap},
    os::windows::io::AsRawHandle,
};
use tokio::{
    io::AsyncReadExt,
    net::windows::named_pipe::{ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions},
    time::{sleep, timeout},
};
use windows_sys::Win32::System::Pipes::GetNamedPipeServerProcessId;

mod idle;

const TICKET: &str = "engine-v1.dpapi";
const BOOKMARK: &str = "resume-v1.dpapi";
const MAX: usize = 128 * 1024 * 1024;
const PAUSE: Duration = Duration::from_millis(75);
fn pipe_name(id: &str) -> String {
    format!(r"\\.\pipe\codex.rs.v1.{id}")
}

async fn write(out: &mut (impl AsyncWrite + Unpin), msg: &Value, buf: &mut Vec<u8>) -> Result<()> {
    serde_json::to_writer(&mut *buf, msg)?;
    ensure!(buf.len() <= MAX, "Worker packet too large");
    buf.push(b'\n');
    out.write_all(buf).await?;
    recycle(buf);
    Ok(())
}
// read_until is cancellation safe when the buffer lives across select! calls.
async fn read(input: &mut (impl AsyncBufRead + Unpin), buf: &mut Vec<u8>) -> Result<Value> {
    let remaining = (MAX + 1).saturating_sub(buf.len());
    let n = (&mut *input)
        .take(remaining as u64)
        .read_until(b'\n', buf)
        .await?;
    ensure!(n > 0 && buf.last() == Some(&b'\n'), "Session pipe closed");
    let packet = serde_json::from_slice(buf)?;
    recycle(buf);
    Ok(packet)
}
fn ticket() -> Option<(NamedPipeClient, String)> {
    let t = store::read(TICKET).ok()?;
    let id = uuid::Uuid::parse_str(t["id"].as_str()?).ok()?;
    let connection = ClientOptions::new()
        .open(pipe_name(&id.simple().to_string()))
        .ok()?;
    let mut pid = 0;
    if unsafe { GetNamedPipeServerProcessId(connection.as_raw_handle(), &mut pid) } == 0
        || t["pid"] != pid
    {
        return None;
    }
    Some((connection, t["secret"].as_str()?.to_owned()))
}
async fn attach() -> Result<NamedPipeClient> {
    let mut launched = false;
    for _ in 0..120 {
        if let Some((mut pipe, secret)) = ticket() {
            pipe.write_all(secret.as_bytes()).await?;
            return Ok(pipe);
        }
        if !launched && store::lock().is_ok() {
            #[cfg(test)]
            let exe = env::var_os("CODEX_RS_TEST_WORKER")
                .context("Set a worker executable for integration tests")?;
            #[cfg(not(test))]
            let exe = env::current_exe()?;
            Command::new(exe)
                .arg("--session-worker")
                .creation_flags(HIDDEN)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?;
            launched = true;
        }
        sleep(PAUSE).await;
    }
    bail!(
        "{}",
        if crate::i18n::english() {
            "Session worker unavailable. Check for another open window."
        } else {
            "无法连接后台引擎，请检查是否有其他窗口正在使用。"
        }
    )
}

pub(super) async fn connect(
    ctx: &UiContext,
    gateway: &Gateway,
    mut recv: mpsc::UnboundedReceiver<Value>,
    send: &mpsc::Sender<Value>,
) -> Result<()> {
    loop {
        let pipe = attach().await?;
        if !pump(ctx, gateway, &mut recv, send, pipe).await? {
            return Ok(());
        }
        // Drop the previous pipe first. Older workers keep their ticket
        // for four seconds after the UI detaches. Do not attach during
        // that grace period or it will start over. A worker that has since
        // received a turn remains alive and can be reattached normally.
        for _ in 0..72 {
            if store::lock().is_ok() {
                break;
            }
            sleep(PAUSE).await;
        }
        *gateway.remote.lock().unwrap() = None;
    }
}

async fn pump(
    ctx: &UiContext,
    gateway: &Gateway,
    recv: &mut mpsc::UnboundedReceiver<Value>,
    send: &mpsc::Sender<Value>,
    pipe: NamedPipeClient,
) -> Result<bool> {
    let (input, mut out) = tokio::io::split(pipe);
    let mut input = BufReader::new(input);
    let (to_probe, mut replies) = mpsc::channel(8);
    let writer = async {
        let mut buf = Vec::new();
        while let Some(msg) = recv.recv().await {
            if matches!(
                msg["worker"].as_str(),
                Some("retireIdle" | "restartNetwork")
            ) && !idle::idle(&mut out, &mut replies).await?
            {
                emit(
                    ctx,
                    send,
                    json!({"worker":"networkDeferred","checkTerminals":true}),
                    false,
                )
                .await?;
                continue;
            }
            write(&mut out, &msg, &mut buf).await?;
            if msg["worker"] == "retireIdle" {
                return Ok(true);
            }
        }
        Ok(false)
    };
    tokio::pin!(writer);
    let mut buf = Vec::new();
    loop {
        tokio::select! {
            result=&mut writer=>return result,
            result=read(&mut input,&mut buf)=>{
                let mut msg=result?;
                if idle::is_reply(&msg) {
                    // Never stall turns on a late reply to a timed-out check.
                    let _ = to_probe.try_send(msg);
                } else if msg["worker"]=="stats" {
                    *gateway.remote.lock().unwrap()=Some(msg.take());
                    ctx.request_repaint();
                }else{
                    let batch=Burst::eligible(&msg);
                    emit(ctx,send,msg,batch).await?;
                }
            }
        }
    }
}
#[derive(Default)]
struct Tracker {
    core_route: codex_link::network::Route,
    retire_idle: bool,
    // thread -> turn; approvals remain in RAM until an explicit response
    active: BTreeMap<String, String>,
    ephemeral: std::collections::HashSet<String>,
    approvals: Vec<Value>,
    refresh: Option<Value>,
    parents: HashMap<String, String>,
    starts: HashMap<u64, String>,
    init: Option<Value>,
    last: Vec<String>,
    foreground: String,
    serial: u64,
    attached: bool,
    detached: bool,
}
impl Tracker {
    fn observe(&mut self, msg: &Value) {
        for t in [&msg["result"]["thread"], &msg["params"]["thread"]] {
            if t["ephemeral"] == true
                && let Some(id) = t["id"].as_str()
            {
                self.ephemeral.insert(id.into());
            }
        }
        if msg["method"] == "thread/closed"
            && let Some(id) = msg["params"]["threadId"].as_str()
        {
            self.ephemeral.remove(id);
        }
        if msg.get("method").is_none() {
            if msg["id"] == 0 {
                self.init = Some(msg.clone());
            }
            // turn/start may acknowledge the ID well before turn/started
            // (e.g. while the engine prepares a new workspace). There must
            // be no gap in which neither table owns the live turn.
            if let Some(request) = msg["id"].as_u64()
                && let Some(thread) = self.starts.remove(&request)
                && let Some(turn) = msg["result"]["turn"]["id"]
                    .as_str()
                    .filter(|id| !id.is_empty())
                && matches!(
                    msg["result"]["turn"]["status"].as_str(),
                    None | Some("inProgress")
                )
            {
                self.active.entry(thread).or_insert_with(|| turn.to_owned());
            }
            return;
        }
        let p = &msg["params"];
        let id = p["threadId"].as_str().unwrap_or_default();
        let turn = p["turn"]["id"].as_str().unwrap_or_default();
        match msg["method"].as_str().unwrap_or_default() {
            "account/chatgptAuthTokens/refresh" if msg.get("id").is_some() => {
                self.refresh = Some(msg.clone())
            }
            "thread/started" => {
                if let (Some(child), Some(parent)) = (
                    p["thread"]["id"].as_str(),
                    p["thread"]["parentThreadId"].as_str(),
                ) {
                    self.parents.insert(child.into(), parent.into());
                }
            }
            "turn/started" if !id.is_empty() && !turn.is_empty() => {
                // A late reply must not resurrect an already completed turn.
                self.starts.retain(|_, thread| thread != id);
                self.active.insert(id.into(), turn.into());
            }
            "turn/completed" if self.active.get(id).is_some_and(|v| v == turn) => {
                self.active.remove(id);
                self.approvals.retain(|r| r["params"]["threadId"] != id);
            }
            "serverRequest/resolved" => self.approvals.retain(|r| r["id"] != p["requestId"]),
            _ if msg.get("id").is_some() && !id.is_empty() => self.approvals.push(msg.clone()),
            _ => {}
        }
    }
    fn sent(&mut self, msg: &Value) {
        if msg.get("method").is_none() {
            if self.refresh.as_ref().is_some_and(|r| r["id"] == msg["id"]) {
                self.refresh = None;
            }
            self.approvals.retain(|r| r["id"] != msg["id"]);
            return;
        }
        if let Some(n) = msg["id"].as_u64() {
            self.serial = self.serial.max(n);
            if matches!(
                msg["method"].as_str(),
                Some("turn/start" | "review/start" | "thread/queue/start" | "thread/compact/start")
            ) && let Some(id) = msg["params"]["threadId"].as_str()
            {
                self.starts.insert(n, id.into());
            }
        }
    }
    fn busy(&self) -> bool {
        !self.active.is_empty() || !self.starts.is_empty() || !self.approvals.is_empty()
    }
    fn can_refresh_core(&self) -> bool {
        self.init.is_some() && !self.busy() && self.refresh.is_none() && self.last.is_empty()
    }
    fn ids(&self) -> Vec<String> {
        let mut ids = Vec::new();
        for id in self
            .active
            .keys()
            .chain(self.starts.values())
            .chain(&self.last)
        {
            if !id.is_empty()
                && !self.ephemeral.contains(id)
                && !ids.contains(id)
                && !self
                    .parents
                    .get(id)
                    .is_some_and(|p| self.active.contains_key(p))
            {
                ids.push(id.clone());
            }
        }
        if let Some(index) = ids.iter().position(|id| *id == self.foreground) {
            let first = ids.remove(index);
            ids.push(first);
        }
        ids
    }
    fn greeting(&self) -> Value {
        let mut msg = self
            .init
            .clone()
            .unwrap_or_else(|| json!({"id":0,"result":{}}));
        msg["workerState"] = json!({"version":crate::update::VERSION,"systemProxy":self.core_route.is_system(),"proxyRoute":self.core_route.as_str(),"serial":self.serial,"ids":self.ids(),"live":self.active,"parents":self.parents,"approvals":self.approvals,"refresh":self.refresh,"returning":self.detached});
        msg
    }
    fn bookmark(&mut self) -> Result<()> {
        self.detached = true;
        self.last = self.ids();
        store::write(
            BOOKMARK,
            &if self.last.is_empty() {
                Value::Null
            } else {
                json!(self.last)
            },
        )
    }
}
async fn handle_worker(gateway: &Gateway, t: &mut Tracker, p: &Value) -> Result<Option<Value>> {
    match p["worker"].as_str() {
        Some("focus") => t.foreground = p["id"].as_str().unwrap_or_default().into(),
        Some("stats") => {
            return Ok(Some(
                json!({"worker":"stats","events":gateway.events(),"stats":gateway.route_stats()}),
            ));
        }
        Some("clearEvents") => gateway.clear_events(),
        Some("clearStats") => gateway.clear_route_stats(),
        Some(action @ ("network" | "configure")) => {
            let settings = tokio::task::spawn_blocking(Settings::load).await??;
            codex_link::network::set_route(settings.network_route());
            // A route change must not clear provider cooldowns, scores or stats.
            if action == "configure" {
                gateway.configure(settings);
            }
        }
        _ => {}
    }
    Ok(None)
}
async fn attached(
    pipe: &mut NamedPipeServer,
    key: &str,
    engine: &mut Engine,
    t: &mut Tracker,
    gateway: &Gateway,
) -> Result<()> {
    let mut secret = [0u8; 32];
    timeout(Duration::from_secs(2), pipe.read_exact(&mut secret)).await??;
    ensure!(key.as_bytes() == secret, "Invalid worker ticket");
    let (reader, mut writer) = tokio::io::split(pipe);
    let mut reader = BufReader::new(reader);
    let (mut input, mut output) = (Vec::new(), Vec::new());
    t.attached = true;
    if t.init.is_some() {
        write(&mut writer, &t.greeting(), &mut output).await?;
    }
    loop {
        tokio::select! {
            packet=read(&mut reader,&mut input)=>{
                let packet=packet?;
                if packet.get("worker").is_some(){
                    if packet["worker"]=="restored"{
                        t.last.clear();
                        let _=store::write(BOOKMARK,&Value::Null);
                    }else if packet["worker"]=="retireIdle" {
                        t.retire_idle=t.can_refresh_core();
                        return Ok(());
                    }else if packet["worker"]=="restartNetwork" {
                        // A turn or approval may have arrived after the UI checked.
                        // An idle process can be replaced without replaying any RPC.
                        let core_route = codex_link::network::route();
                        if t.can_refresh_core() && packet["proxyRoute"]==core_route.as_str() {
                            *t=Tracker{core_route, serial:t.serial,
                                foreground:std::mem::take(&mut t.foreground), attached:true,..Default::default()};
                            *engine=Engine::launch(UiContext::default(),gateway.clone(),None);
                        } else {
                            write(&mut writer,&json!({"worker":"networkDeferred"}),&mut output).await?;
                        }
                    }else if let Some(reply)=handle_worker(gateway,t,&packet).await?{
                        write(&mut writer,&reply,&mut output).await?;
                    }
                }else{
                    t.sent(&packet);
                    ensure!(engine.send(packet),"Worker engine stopped");
                }
            }
            event=engine.events.recv()=>{
                let event=event.context("Worker engine exited")?;
                t.observe(&event);
                let msg=if event["id"]==0 && event.get("method").is_none(){t.greeting()}else{event};
                timeout(Duration::from_secs(15),write(&mut writer,&msg,&mut output)).await??;
            }
        }
    }
}

pub async fn serve(gateway: Gateway) -> Result<()> {
    let _lock = store::lock()?;
    let id = uuid::Uuid::new_v4().simple().to_string();
    let key = uuid::Uuid::new_v4().simple().to_string();
    let mut pipe = ServerOptions::new()
        .reject_remote_clients(true)
        .first_pipe_instance(true)
        .create(pipe_name(&id))?;
    store::write(
        TICKET,
        &json!({"id":id,"secret":key,"pid":std::process::id()}),
    )?;
    let mut tracker = Tracker {
        core_route: codex_link::network::route(),
        last: store::read(BOOKMARK)
            .ok()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default(),
        ..Default::default()
    };
    let mut engine = Engine::launch(UiContext::default(), gateway.clone(), None);
    let mut idle = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        tokio::select! {
            result=pipe.connect()=>{
                result?;
                let _=attached(&mut pipe,&key,&mut engine,&mut tracker,&gateway).await;
                let _=pipe.disconnect();
                if tracker.attached{
                    tracker.attached=false;
                    let _=tracker.bookmark();
                }
                let retire=std::mem::take(&mut tracker.retire_idle);
                if !tracker.busy() && (retire || tracker.core_route != codex_link::network::route()) {
                    break;
                }
                idle=tokio::time::Instant::now()+Duration::from_secs(4);
            }
            event=engine.events.recv()=>{
                let Some(event)=event else{break};
                let busy=tracker.busy();
                tracker.observe(&event);
                if tracker.detached && event["method"]=="turn/started"{let _=tracker.bookmark();}
                if busy && !tracker.busy(){idle=tokio::time::Instant::now()+Duration::from_secs(4);}
            }
            _=tokio::time::sleep_until(idle),if !tracker.busy()=>break,
        }
    }
    let _ = store::write(TICKET, &Value::Null);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn proxy_reload_never_preempts_start_approval_or_token_refresh() {
        let mut t = Tracker::default();
        assert!(!t.can_refresh_core());
        t.observe(&json!({"id":0,"result":{}}));
        assert!(t.can_refresh_core());
        t.sent(&json!({"id":5,"method":"turn/start","params":{"threadId":"a"}}));
        assert!(!t.can_refresh_core());
        t.observe(&json!({"id":5,"error":{}}));
        assert!(t.can_refresh_core());
        t.observe(&json!({"id":6,"method":"item/commandExecution/requestApproval","params":{"threadId":"a"}}));
        assert!(!t.can_refresh_core());
        t.sent(&json!({"id":6,"result":{}}));
        t.observe(&json!({"id":7,"method":"account/chatgptAuthTokens/refresh","params":{}}));
        assert!(!t.can_refresh_core());
        t.sent(&json!({"id":7,"result":{}}));
        assert!(t.can_refresh_core());
    }
    #[test]
    fn reconnect_between_turn_ack_and_start_notification() {
        for early in [true, false] {
            let mut t = Tracker::default();
            t.sent(&json!({"id":7,"method":"turn/start","params":{"threadId":"A"}}));
            let ack = json!({"id":7,"result":{"turn":{"id":"T","status":"inProgress"}}});
            let start =
                json!({"method":"turn/started","params":{"threadId":"A","turn":{"id":"T"}}});
            if early {
                t.observe(&ack)
            } else {
                t.observe(&start)
            }
            let snapshot = t.greeting();
            assert_eq!(snapshot["workerState"]["ids"], json!(["A"]));
            assert_eq!(snapshot["workerState"]["live"]["A"], "T");
            if early {
                t.observe(&start)
            }
            t.observe(
                &json!({"method":"turn/completed","params":{"threadId":"A","turn":{"id":"T"}}}),
            );
            if !early {
                t.observe(&ack)
            }
            assert!(!t.busy());
        }
    }
    #[test]
    fn reconnect_never_replays_prompts_or_resolves_approvals() {
        let mut t = Tracker::default();
        t.sent(&json!({"method":"turn/start","id":42,"params":{"threadId":"A","input":["secret prompt"]}}));
        t.observe(&json!({"method":"turn/started","params":{"threadId":"A","turn":{"id":"a"}}}));
        t.observe(&json!({"id":42,"result":{}}));
        t.observe(&json!({"method":"item/commandExecution/requestApproval","id":9,"params":{"threadId":"A"}}));
        t.observe(&json!({"method":"account/chatgptAuthTokens/refresh","id":10,"params":{"reason":"unauthorized"}}));
        let first = t.greeting();
        assert_eq!(first["workerState"]["refresh"]["id"], 10);
        t.sent(&json!({"id":10,"error":{"code":-1}}));
        assert!(t.greeting()["workerState"]["refresh"].is_null());
        assert!(!first.to_string().contains("secret prompt"));
        assert_eq!(first["workerState"]["approvals"][0]["id"], 9);
        t.observe(
            &json!({"method":"turn/completed","params":{"threadId":"A","turn":{"id":"stale"}}}),
        );
        assert!(t.busy());
        t.sent(&json!({"id":9,"result":{"decision":"decline"}}));
        assert!(t.approvals.is_empty());
        t.observe(&json!({"method":"turn/completed","params":{"threadId":"A","turn":{"id":"a"}}}));
        assert!(!t.busy());
    }
}
