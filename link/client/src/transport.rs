use crate::network::Clients;
use reqwest::StatusCode;
use serde_json::{Value as V, json};
use std::{sync::mpsc, time::Duration};
use tokio::sync::mpsc::{self as queue, Sender};
pub(super) const OFFLINE: &str = "Connection lost · reconnecting";
const ENDPOINT: &str = "https://sub.demacia1314.icu/codex-link/api";
pub enum Event {
    Account(V),
    State(V),
    SyncLost,
    Published(Result<(), Duration>),
    Done,
    MessageResult(bool),
    TextRejected(String),
    ForkRejected(String),
    // Relay acceptance is not a desktop receipt. Include the upload id so a
    // late network failure can never consume a subsequently submitted draft.
    #[cfg(any(target_os = "android", test))]
    UploadRejected {
        id: String,
        definite: bool,
    },
    FriendResult(bool),
    ConfigResult(V),
    ConfigFailed {
        section: String,
        message: String,
        retry_after: Option<u64>,
        conflict: bool,
    },
    ResetSent,
    ResetDone(String),
    EmailCodeSent,
    EmailUpdated(String),
    ProviderFailed(String),
    Error(String),
    Expired,
}
pub struct Transport {
    pub tx: Sender<V>,
    pub events: mpsc::Receiver<Event>,
}
pub fn start(ctx: egui::Context, session: &V) -> Transport {
    let (tx, rx) = queue::channel::<V>(24);
    // Backpressure while Android has suspended the renderer.
    let (events, read) = mpsc::sync_channel(12);
    let token = session["token"].as_str().unwrap_or("").to_owned();
    std::thread::spawn(move || {
        let emit = |e| {
            let _ = events.send(e);
            // The root frame drains the transport, including when the desktop
            // Link viewport has been closed while the request was in flight.
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        };
        let Ok(rt) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        else {
            return emit(Event::Error("Network unavailable".into()));
        };
        rt.block_on(async move {
            let Ok(client) = Clients::new(|b| {
                b.https_only(true)
                    .redirect(reqwest::redirect::Policy::none())
                    // A lost reply is not proof that a remote action did not run.
                    .retry(reqwest::retry::never())
                    .connect_timeout(Duration::from_secs(6))
                    .timeout(Duration::from_secs(23))
            }) else {
                return emit(Event::Error("TLS unavailable".into()));
            };
            run(token, rx, emit, async |token, body| {
                post(&client, token, body).await
            })
            .await;
        });
    });
    Transport { tx, events: read }
}

pub(super) enum Failure {
    Temporary,
    Limited(u64),
    Rejected(String),
    Expired,
}

#[derive(Default)]
struct Retry(u8);

impl Retry {
    fn delay(&mut self, failure: &Failure) -> Duration {
        self.0 = self.0.saturating_add(1);
        let power = 1_u64 << (self.0 - 1).min(5);
        match failure {
            Failure::Temporary if self.0 == 1 => Duration::from_millis(160),
            Failure::Temporary => Duration::from_secs(power / 2),
            Failure::Limited(after) => Duration::from_secs((3 * power).max(*after).min(300)),
            _ => Duration::from_secs(30),
        }
    }
}

// Retry only reads and idempotent snapshots. The timer belongs to the poll
// branch so watch, leave and logout remain responsive even under rate limits.
async fn run(
    mut token: String,
    mut rx: queue::Receiver<V>,
    emit: impl Fn(Event),
    request: impl AsyncFn(&str, &V) -> Result<V, Failure>,
) {
    let lifetime = uuid::Uuid::new_v4().simple().to_string();
    let mut ack: Vec<V> = Vec::new();
    let mut deliveries: Vec<V> = vec![];
    let mut target = String::new();
    let mut pin = String::new();
    let mut refresh = false;
    let mut cursor = V::Null;
    let mut revision = V::Null;
    let mut sync = Retry::default();
    let mut publish = Retry::default();
    let mut resume = tokio::time::Instant::now();
    let mut next_wake = resume;
    let mut transient = false;
    let mut recheck = false;
    // Keep one read and at most one upload alive independently. A large
    // snapshot must not cancel (or delay starting) the poll carrying a
    // phone's stop, approval or steer request. No queue of stale snapshots.
    let mut reading = None;
    let mut writing = None;
    let mut steering = None;
    let mut flight = String::new();
    let mut file = false;
    let start_request = |body: V, auth: String, due: Option<tokio::time::Instant>| {
        let request = &request;
        Box::pin(async move {
            if let Some(at) = due {
                tokio::time::sleep_until(at).await;
            }
            request(&auth, &body).await
        })
    };
    loop {
        if reading.is_none() && !token.is_empty() {
            let mut req = json!({"op":"sync","lifetime":lifetime,"providerProtocol":1,"configProtocol":1,"ack":ack,"device":target,"pin":pin,"cursor":cursor,"revision":revision});
            if refresh {
                req["refresh"] = V::Bool(true);
            }
            if !deliveries.is_empty() {
                req["deliveries"] = json!(deliveries);
            }
            reading = Some(start_request(
                req,
                token.clone(),
                (sync.0 > 0).then_some(resume),
            ));
        }
        let reply = tokio::select! {
            data = async { reading.as_mut().unwrap().await }, if reading.is_some() => {
                reading=None;
                data
            },
            result=async {steering.as_mut().unwrap().await}, if steering.is_some()=>{
                steering=None;
                match result {
                    Ok(_)=>continue,
                    Err(Failure::Expired)=>Err(Failure::Expired),
                    Err(Failure::Temporary)=>{
                        // The relay may have committed this request. Re-read
                        // its private receipt without ever replaying the send.
                        reading=None;
                        cursor=V::Null;
                        revision=V::Null;
                        continue;
                    }
                    Err(_)=>{
                        #[cfg(any(target_os="android",test))]
                        if file {
                            emit(Event::UploadRejected{id:flight.clone(),definite:true});
                            continue;
                        }
                        emit(Event::TextRejected(flight.clone()));
                        continue;
                    }
                }
            },
            response = async { writing.as_mut().unwrap().await }, if writing.is_some() => {
                writing=None;
                match response {
                    Err(Failure::Expired) => Err(Failure::Expired),
                    res => {
                        match res {
                            Ok(_) => {
                                publish = Retry::default();
                                emit(Event::Published(Ok(())));
                            }
                            Err(e) => {
                                emit(Event::Published(Err(publish.delay(&e))));
                                if let Failure::Rejected(reason) = e {
                                    emit(Event::Error(reason));
                                }
                            }
                        }
                        continue;
                    }
                }
            },
            cmd = rx.recv() => {
                let Some(body) = cmd else { break };
                let op = body["op"].as_str().unwrap_or_default();
                if op=="publish" {
                    if !token.is_empty() && sync.0==0 && writing.is_none() {
                        writing=Some(start_request(body,token.clone(),None));
                    } else {
                        emit(Event::Published(Err(publish.delay(&Failure::Temporary))));
                    }
                    continue;
                }
                // A controller has at most one outstanding message. Keep its
                // receive path live even if the POST reply is delayed or lost.
                let a=&body["action"];
                if op=="send" && a["kind"]=="message" && a["steer"]==true
                    && !token.is_empty() && !pin.is_empty() && body["pin"]==pin && body["device"]==target
                    && sync.0==0 && !recheck && steering.is_none()
                    && let Some(id)=a["messageId"].as_str().or_else(||a["attachment"]["id"].as_str())
                        .filter(|id|!id.is_empty()) {
                    flight=id.into();
                    file=a["attachment"].is_object();
                    steering=Some(start_request(body,token.clone(),None));
                    continue;
                }
                // A change of subscription, foreground wake or explicit RPC
                // supersedes the saved cursor. Receipts survive cancellation.
                reading=None;
                if op=="deliveries" {
                    if let Some(items)=body["items"].as_array() {
                        deliveries.extend(items.iter().take(4).cloned());
                        if deliveries.len()>8 { deliveries.drain(..deliveries.len()-8); }
                    }
                    cursor=V::Null;
                    continue;
                }
                if op == "watch" {
                    let device = body["device"].as_str().unwrap_or_default();
                    let chat = body["pin"].as_str().unwrap_or_default();
                    if body["wake"] == true {
                        // Interrupt an obsolete long poll or a network failure.
                        // Never shorten Retry-After or clear the offline guard.
                        if transient {
                            resume = resume.min(next_wake);
                            next_wake = tokio::time::Instant::now() + Duration::from_millis(800);
                        }
                        recheck = true;
                    }
                    // A resume/watch can preempt a forced read. Preserve its
                    // intent only for the exact same pending subscription.
                    refresh = !chat.is_empty()
                        && (body["refresh"] == true || (refresh && device == target && chat == pin));
                    target = device.into();
                    pin = chat.into();
                    revision = V::Null;
                    cursor = V::Null;
                    continue;
                }
                if token.is_empty()
                    && !matches!(op, "login" | "register" | "resetRequest" | "resetConfirm")
                {
                    continue;
                }
                let message = op == "send"
                    && matches!(body["action"]["kind"].as_str(), Some("message" | "note"));
                #[cfg(any(target_os = "android", test))]
                let upload = body["action"]["attachment"]["id"].as_str().filter(|_| message);
                let message_id = body["action"]["messageId"].as_str().filter(|id| message && !id.is_empty());
                // Also block commands already queued between the first failed
                // poll and the UI learning that its last snapshot is stale.
                let result = if op == "logout" {
                    tokio::time::timeout(Duration::from_secs(4), request(&token, &body))
                        .await.unwrap_or(Err(Failure::Temporary))
                } else if (sync.0 > 0
                    && matches!(
                        op,
                        "send" | "permit" | "providers" | "configRead" | "configWrite" | "emailCode" | "setEmail"
                    ))
                    || (recheck
                        && matches!(
                            op,
                            "send" | "permit" | "providers" | "configRead" | "configWrite" | "emailCode" | "setEmail"
                        ))
                {
                    Err(Failure::Temporary)
                } else {
                    request(&token, &body).await
                };
                match result {
                    result if op == "logout" => {
                        // Local sign-out must also work when the relay is unreachable.
                        token.clear();
                        emit(Event::Account(V::Null));
                        if !matches!(result, Ok(_) | Err(Failure::Expired)) {
                            emit(Event::Error("LOGOUT_UNCONFIRMED".into()));
                        }
                    }
                    Ok(data) if matches!(op, "login" | "register") => {
                        token = data["token"].as_str().unwrap_or("").to_owned();
                        emit(Event::Account(data));
                    }
                    Ok(_) if op == "resetRequest" => {
                        emit(Event::ResetSent);
                        continue;
                    }
                    Ok(data) if op == "resetConfirm" => {
                        emit(Event::ResetDone(
                            data["user"].as_str().unwrap_or_default().to_owned(),
                        ));
                        continue;
                    }
                    Ok(_) if op == "emailCode" => {
                        emit(Event::EmailCodeSent);
                        continue;
                    }
                    Ok(data) if op == "setEmail" => {
                        emit(Event::EmailUpdated(
                            data["email"].as_str().unwrap_or_default().to_owned(),
                        ));
                        cursor = V::Null;
                        continue;
                    }
                    Ok(data) if matches!(op, "configRead" | "configWrite") => {
                        emit(Event::ConfigResult(data));
                    }
                    Ok(_) => {
                        #[cfg(any(target_os = "android", test))]
                        if upload.is_some() {
                            // Only the host can confirm receipt of the complete file.
                            cursor = V::Null;
                            continue;
                        }
                        if op=="providers" {cursor=V::Null;continue;}
                        if message {
                            // A queued relay command may still be refused by the host.
                            if message_id.is_none() {
                                emit(Event::MessageResult(true));
                            }
                        } else if op == "request" {
                            emit(Event::FriendResult(true));
                        } else {
                            emit(Event::Done);
                        }
                        cursor = V::Null;
                        continue;
                    }
                    Err(Failure::Expired) => {
                        token.clear();
                        emit(Event::Expired);
                    }
                    Err(e) => {
                        revision = V::Null;
                        cursor = V::Null;
                        if matches!(op, "configRead" | "configWrite") {
                            let (message, retry_after, conflict) = match e {
                                Failure::Rejected(reason) => {
                                    let conflict = reason.contains("Configuration changed");
                                    (reason, None, conflict)
                                }
                                Failure::Limited(secs) => {
                                    ("Slow down and try again".into(), Some(secs.max(3)), false)
                                }
                                _ => (OFFLINE.into(), None, false),
                            };
                            emit(Event::ConfigFailed {
                                section: body["section"].as_str().unwrap_or_default().to_owned(),
                                message,
                                retry_after,
                                conflict,
                            });
                            continue;
                        }
                        if op=="providers" {
                            if let Some(id)=body["transfer"].as_str(){emit(Event::ProviderFailed(id.to_owned()));}
                            continue;
                        }
                        #[cfg(any(target_os = "android", test))]
                        if let Some(id) = upload {
                            emit(Event::UploadRejected {
                                id: id.to_owned(),
                                definite: !matches!(e, Failure::Temporary),
                            });
                            continue;
                        }
                        if op=="send" && body["action"]["kind"]=="fork" && let Some(id)=body["action"]["forkId"].as_str() {
                            emit(Event::ForkRejected(id.into()));
                            continue;
                        }
                        if let Some(id) = message_id {
                            emit(Event::TextRejected(id.to_owned()));
                            continue;
                        } else if message {
                            emit(Event::MessageResult(false));
                        } else if op == "request" {
                            emit(Event::FriendResult(false));
                        }
                        emit(Event::Error(match e {
                            Failure::Limited(_) => "Slow down and try again".into(),
                            Failure::Rejected(reason) => reason,
                            _ => OFFLINE.into(),
                        }));
                        continue;
                    }
                }
                writing=None;
                steering=None;
                target.clear();
                pin.clear();
                refresh = false;
                deliveries.clear();
                ack.clear();
                sync = Retry::default();
                transient = false;
                recheck = false;
                publish = Retry::default();
                revision = V::Null;
                cursor = V::Null;
                continue;
            }
        };
        match reply {
            Ok(mut data) => {
                sync = Retry::default();
                transient = false;
                deliveries.clear();
                cursor = data["cursor"].take();
                // Never cache a revision for content that the UI must discard.
                // Retain the cursor to avoid a hot poll while the host is loading.
                let matches = data["device"].as_str().unwrap_or_default() == target
                    && data["pin"].as_str().unwrap_or_default() == pin;
                let view = &data["view"];
                let stale = view["independent"] == true
                    && view["unavailable"] != true
                    && !pin.is_empty()
                    && !pin.starts_with("draft-")
                    && view["thread"] != pin;
                if matches {
                    let key = if file { "uploadAck" } else { "messageAck" };
                    if steering.is_some()
                        && [&data["delivery"], view]
                            .iter()
                            .any(|r| r[key]["id"] == flight && r[key]["accepted"].is_boolean())
                    {
                        steering = None;
                    }
                    recheck = false;
                    refresh = false;
                }
                // A heartbeat may omit an unchanged view. It cannot attest
                // to a *new* revision the client has never been able to draw.
                let known = target.is_empty()
                    || view.is_object()
                    || (data.get("view").is_none() && data["revision"] == revision);
                revision = if matches && known && view["loading"] != true && !stale {
                    data["revision"].clone()
                } else {
                    V::Null
                };
                if let Some(items) = data["actions"].as_array_mut() {
                    let receipts = items.iter().map(|item| item["receipt"].clone()).collect();
                    items.retain(|item| !ack.contains(&item["receipt"]));
                    ack = receipts;
                    if !ack.is_empty() {
                        cursor = V::Null;
                    }
                }
                emit(Event::State(data));
            }
            Err(Failure::Expired) => {
                reading = None;
                token.clear();
                writing = None;
                steering = None;
                target.clear();
                pin.clear();
                refresh = false;
                deliveries.clear();
                ack.clear();
                sync = Retry::default();
                transient = false;
                recheck = false;
                publish = Retry::default();
                revision = V::Null;
                cursor = V::Null;
                emit(Event::Expired);
            }
            Err(e) => {
                // A fresh snapshot also bypasses the 14 s long poll.
                revision = V::Null;
                cursor = V::Null;
                transient = matches!(e, Failure::Temporary);
                let mut delay = sync.delay(&e);
                // A brief relay interruption need not imply a change in the
                // default network. Keep a selected chat responsive for the
                // first half minute, then let the normal battery-saving cap win.
                if transient && !target.is_empty() && sync.0 <= 10 {
                    delay = delay.min(Duration::from_secs(4));
                }
                resume = tokio::time::Instant::now() + delay;
                if sync.0 > 1 || !matches!(e, Failure::Temporary) {
                    emit(Event::SyncLost);
                }
                if let Failure::Rejected(reason) = e {
                    emit(Event::Error(reason));
                }
            }
        }
    }
}

pub(super) async fn post(clients: &Clients, token: &str, body: &V) -> Result<V, Failure> {
    let client = clients.for_url(ENDPOINT).map_err(|_| Failure::Temporary)?;
    let mut req = client.post(ENDPOINT).bearer_auth(token).json(body);
    if body["op"] == "publish" || (body["op"] == "sync" && body["cursor"].is_null()) {
        req = req.timeout(Duration::from_secs(8));
    }
    let r = req.send().await.map_err(|_| Failure::Temporary)?;
    match r.status() {
        StatusCode::OK => r.json::<V>().await.map_err(|_| Failure::Temporary),
        StatusCode::UNAUTHORIZED => Err(Failure::Expired),
        StatusCode::TOO_MANY_REQUESTS => Err(Failure::Limited(
            r.headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|v| v.to_str().ok()?.parse().ok())
                .unwrap_or_default(),
        )),
        StatusCode::REQUEST_TIMEOUT => Err(Failure::Temporary),
        status
            if status.is_client_error()
                || (matches!(
                    status,
                    StatusCode::SERVICE_UNAVAILABLE | StatusCode::BAD_GATEWAY
                ) && matches!(body["op"].as_str(), Some("resetRequest" | "emailCode"))) =>
        {
            Err(Failure::Rejected(
                r.text()
                    .await
                    .unwrap_or_default()
                    .chars()
                    .take(110)
                    .collect(),
            ))
        }
        _ => Err(Failure::Temporary),
    }
}

#[cfg(any(test, feature = "loopback-fixture"))]
pub(crate) mod latency;

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn retry_is_quick_once_then_bounded_and_respects_rate_limits() {
        let mut retry = Retry::default();
        assert_eq!(retry.delay(&Failure::Temporary), Duration::from_millis(160));
        for seconds in [1, 2, 4, 8, 16, 16] {
            assert_eq!(
                retry.delay(&Failure::Temporary),
                Duration::from_secs(seconds)
            );
        }
        assert_eq!(
            Retry::default().delay(&Failure::Limited(47)),
            Duration::from_secs(47)
        );
        assert_eq!(
            Retry::default().delay(&Failure::Limited(0)),
            Duration::from_secs(3)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn wake_preempts_temporary_backoff_but_cannot_release_writes_or_skip_a_limit() {
        let (tx, rx) = queue::channel(8);
        let (state, mut read) = queue::unbounded_channel();
        let (sent, mut outbound) = queue::unbounded_channel();
        let count = Cell::new(0);
        let worker = run(
            "fixture".into(),
            rx,
            |e| state.send(e).unwrap(),
            async |_, body| {
                assert_eq!(body["op"], "sync", "only sync may reach the wire");
                assert!(body.get("wake").is_none());
                if body["device"] != "pc" {
                    return std::future::pending().await;
                }
                assert_eq!(body["pin"], "chat");
                sent.send(tokio::time::Instant::now()).unwrap();
                match count.replace(count.get() + 1) {
                    0..=4 => Err(Failure::Temporary),
                    5 => Err(Failure::Limited(37)),
                    6 => Ok(
                        json!({"device":"pc","pin":"chat","view":{"thread":"chat"},"revision":2}),
                    ),
                    _ => std::future::pending().await,
                }
            },
        );
        let scenario = async {
            let wake = json!({"op":"watch","device":"pc","pin":"chat","wake":true});
            tx.send(wake.clone()).await.unwrap();
            let mut last = outbound.recv().await.unwrap();
            for _ in 1..5 {
                last = outbound.recv().await.unwrap();
            }
            tx.send(wake.clone()).await.unwrap();
            tx.send(json!({"op":"send","action":{"kind":"message"}}))
                .await
                .unwrap();
            let early = outbound.recv().await.unwrap();
            assert!(
                early - last < Duration::from_millis(500),
                "foreground recheck took {:?}",
                early - last
            );
            tx.send(wake).await.unwrap();
            let after_limit = outbound.recv().await.unwrap();
            assert!(after_limit - early >= Duration::from_secs(37));
            let mut rejected = false;
            loop {
                match read.recv().await.unwrap() {
                    Event::State(v) => {
                        assert_eq!(v["view"]["thread"], "chat");
                        assert!(rejected);
                        break;
                    }
                    Event::MessageResult(false) => rejected = true,
                    _ => {}
                }
            }
        };
        tokio::select! {
            _ = worker => panic!("worker stopped"),
            result = tokio::time::timeout(Duration::from_secs(160),scenario) => result.unwrap(),
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn gateway_retry_keeps_receipts_and_logout_interrupts_rate_limit() {
        let (tx, rx) = queue::channel(8);
        let (events, mut received) = queue::unbounded_channel();
        let calls = Cell::new(0);
        let worker = run(
            "fixture".into(),
            rx,
            |e| events.send(e).unwrap(),
            async |_, body| {
                if body["op"] == "logout" {
                    return Ok(V::Null);
                }
                assert_eq!(body["op"], "sync", "stale action escaped during backoff");
                match calls.replace(calls.get() + 1) {
                    0 => Ok(json!({"cursor":2,"revision":5,"actions":[{"receipt":"once"}]})),
                    1 => {
                        assert_eq!(body["revision"], 5);
                        Err(Failure::Temporary)
                    }
                    2 => {
                        assert!(body["cursor"].is_null() && body["revision"].is_null());
                        assert_eq!(body["ack"], json!(["once"]));
                        Ok(json!({"cursor":2,"revision":5,"actions":[{"receipt":"once"}]}))
                    }
                    3 => Err(Failure::Limited(60)),
                    _ => panic!("rate limit bypassed"),
                }
            },
        );
        let scenario = async {
            assert!(
                matches!(received.recv().await, Some(Event::State(v)) if v["actions"].as_array().unwrap().len()==1)
            );
            assert!(
                matches!(received.recv().await, Some(Event::State(v)) if v["actions"]==json!([]))
            );
            assert!(matches!(received.recv().await, Some(Event::SyncLost)));
            tx.send(json!({"op":"watch","device":"next"}))
                .await
                .unwrap();
            tx.send(json!({"op":"send","action":{"kind":"message"}}))
                .await
                .unwrap();
            tx.send(json!({"op":"logout"})).await.unwrap();
            assert!(matches!(
                received.recv().await,
                Some(Event::MessageResult(false))
            ));
            assert!(matches!(received.recv().await, Some(Event::Error(_))));
            assert!(matches!(
                received.recv().await,
                Some(Event::Account(V::Null))
            ));
        };
        tokio::select! {
            _ = worker => panic!("worker stopped"),
            result = tokio::time::timeout(Duration::from_secs(3),scenario) => result.unwrap(),
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn attachment_relay_success_is_not_a_receipt_and_late_errors_are_scoped() {
        let (tx, rx) = queue::channel(4);
        let (events, mut received) = queue::unbounded_channel();
        let worker = run(
            "fixture".into(),
            rx,
            |e| events.send(e).unwrap(),
            async |_, body| match body["op"].as_str() {
                Some("sync") => std::future::pending().await,
                Some("send") => match body["action"]["attachment"]["id"].as_str() {
                    Some("rejected") => Err(Failure::Rejected("expired".into())),
                    Some("lost") => Err(Failure::Temporary),
                    _ => Ok(V::Null),
                },
                _ => panic!("unexpected command"),
            },
        );
        for id in ["uploaded", "rejected", "lost"] {
            tx.send(json!({"op":"send","action":{"kind":"message","attachment":{"id":id}}}))
                .await
                .unwrap();
        }
        tx.send(json!({"op":"send","action":{"kind":"message","text":"next"}}))
            .await
            .unwrap();
        drop(tx);
        tokio::time::timeout(Duration::from_secs(2), worker)
            .await
            .unwrap();
        assert!(
            matches!(received.try_recv(),Ok(Event::UploadRejected { id, definite: true }) if id == "rejected")
        );
        assert!(
            matches!(received.try_recv(),Ok(Event::UploadRejected { id, definite: false }) if id == "lost")
        );
        assert!(matches!(
            received.try_recv(),
            Ok(Event::MessageResult(true))
        ));
        assert!(received.try_recv().is_err());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn resume_while_refresh_is_pending_preserves_only_the_same_subscription() {
        for (device, pin, same) in [
            ("pc", "one", true),
            ("pc", "two", false),
            ("other", "one", false),
        ] {
            let (tx, rx) = queue::channel(8);
            let (events, mut received) = queue::unbounded_channel();
            let calls = Cell::new(0);
            tx.try_send(json!({"op":"watch","device":"pc","pin":"one","refresh":true}))
                .unwrap();
            let worker = run(
                "fixture".into(),
                rx,
                |e| events.send(e).unwrap(),
                async |_, body| {
                    if body["device"] == "" {
                        return std::future::pending().await;
                    }
                    match calls.replace(calls.get() + 1) {
                        0 => {
                            assert_eq!(body["refresh"], true);
                            tx.try_send(json!({"op":"watch","device":device,"pin":pin}))
                                .unwrap();
                            std::future::pending().await
                        }
                        1 => {
                            assert_eq!(body["refresh"] == true, same);
                            assert_eq!(body["device"], device);
                            assert_eq!(body["pin"], pin);
                            Ok(json!({"device":device,"pin":pin,"cursor":42,"revision":6}))
                        }
                        2 => {
                            assert!(body["revision"].is_null());
                            assert_eq!(body["cursor"], 42);
                            assert!(body["refresh"].is_null());
                            Ok(
                                json!({"device":device,"pin":pin,"cursor":43,"revision":6,"view":{"thread":pin}}),
                            )
                        }
                        3 => {
                            assert_eq!(body["revision"], 6);
                            Ok(json!({"device":device,"pin":pin,"cursor":44,"revision":6}))
                        }
                        4 => {
                            assert_eq!(body["revision"], 6);
                            Ok(json!({}))
                        }
                        _ => std::future::pending().await,
                    }
                },
            );
            let scenario = async {
                for _ in 0..4 {
                    assert!(matches!(received.recv().await, Some(Event::State(_))));
                }
            };
            tokio::select! {
                _ = worker => panic!("worker stopped"),
                result = tokio::time::timeout(Duration::from_secs(3), scenario) => result.unwrap(),
            }
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn refresh_keeps_the_pin_and_never_marks_a_placeholder_as_synced() {
        let (tx, rx) = queue::channel(8);
        let (events, mut received) = queue::unbounded_channel();
        let polls = Cell::new(0);
        let worker = run(
            "fixture".into(),
            rx,
            |e| events.send(e).unwrap(),
            async |_, body| {
                if body["device"] != "desktop" {
                    return std::future::pending().await;
                }
                assert_eq!(body["pin"], "b");
                let poll = polls.replace(polls.get() + 1);
                assert_eq!(body["refresh"] == true, poll == 0);
                let view = match poll {
                    0 => json!({"independent":true,"loading":true}),
                    1 => json!({"independent":true,"thread":"a"}),
                    2 => json!({"independent":true,"thread":"b"}),
                    3 => {
                        assert_eq!(body["revision"], 7);
                        return Ok(json!({}));
                    }
                    _ => return std::future::pending().await,
                };
                assert!(body["revision"].is_null());
                Ok(json!({"device":"desktop","pin":"b","cursor":poll+1,"view":view,"revision":7}))
            },
        );
        tx.send(json!({"op":"watch","device":"desktop","pin":"b","refresh":true}))
            .await
            .unwrap();
        let scenario = async {
            for _ in 0..4 {
                assert!(matches!(received.recv().await, Some(Event::State(_))));
            }
        };
        tokio::select! {
            _ = worker => panic!("worker stopped"),
            result = tokio::time::timeout(Duration::from_secs(3),scenario) => result.unwrap(),
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn tracked_text_requires_the_host_receipt_and_rejects_only_its_own_id() {
        let (tx, rx) = queue::channel(8);
        let (events, mut received) = queue::unbounded_channel();
        for id in ["accepted", "lost"] {
            tx.send(json!({"op":"send","action":{"kind":"message","messageId":id}}))
                .await
                .unwrap();
        }
        drop(tx);
        run(
            "fixture".into(),
            rx,
            |e| events.send(e).unwrap(),
            async |_, body| {
                if body["op"] == "sync" {
                    return std::future::pending().await;
                }
                if body["action"]["messageId"] == "lost" {
                    Err(Failure::Temporary)
                } else {
                    Ok(json!({"ok":true}))
                }
            },
        )
        .await;
        assert!(matches!(received.try_recv(),Ok(Event::TextRejected(id)) if id=="lost"));
        assert!(received.try_recv().is_err());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn lost_message_reply_is_never_replayed() {
        let (tx, rx) = queue::channel(8);
        let (events, mut received) = queue::unbounded_channel();
        let sends = Cell::new(0);
        let worker = run(
            "fixture".into(),
            rx,
            |e| events.send(e).unwrap(),
            async |_, body| match body["op"].as_str() {
                Some("send") => {
                    assert_eq!(sends.replace(1), 0);
                    Err(Failure::Temporary)
                }
                Some("sync") if sends.get() == 1 => {
                    sends.set(2);
                    Ok(json!({"cursor":3}))
                }
                Some("sync") => std::future::pending().await,
                _ => panic!("unexpected command"),
            },
        );
        tx.send(json!({"op":"send","action":{"kind":"message"}}))
            .await
            .unwrap();
        let scenario = async {
            assert!(matches!(
                received.recv().await,
                Some(Event::MessageResult(false))
            ));
            assert!(matches!(received.recv().await, Some(Event::Error(_))));
            assert!(matches!(received.recv().await, Some(Event::State(_))));
        };
        tokio::select! {
            _ = worker => panic!("worker stopped"),
            result = tokio::time::timeout(Duration::from_secs(3),scenario) => result.unwrap(),
        }
    }
}
