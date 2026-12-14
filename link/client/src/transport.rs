use reqwest::{Client, StatusCode};
use serde_json::{Value as V, json};
use std::{sync::mpsc, time::Duration};
use tokio::sync::mpsc::{self as queue, Sender};
pub(super) const OFFLINE: &str = "Connection lost · reconnecting";
const ENDPOINT: &str = "https://sub.demacia1314.icu/codex-link/api";
pub enum Event {
    Account(V),
    State(V),
    Done,
    MessageResult(bool),
    FriendResult(bool),
    Error(String),
    Expired,
}
pub struct Transport {
    pub tx: Sender<V>,
    pub events: mpsc::Receiver<Event>,
}
pub fn start(ctx: egui::Context, session: &V) -> Transport {
    let (tx, mut rx) = queue::channel::<V>(24);
    // Backpressure while Android has suspended the renderer.
    let (events, read) = mpsc::sync_channel(12);
    let mut token = session["token"].as_str().unwrap_or("").to_owned();
    std::thread::spawn(move || {
        let emit = |e| {
            let _ = events.send(e);
            ctx.request_repaint();
        };
        let Ok(rt) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        else {
            return emit(Event::Error("Network unavailable".into()));
        };
        rt.block_on(async move {
            let Ok(client) = Client::builder()
                .https_only(true)
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(Duration::from_secs(6))
                .timeout(Duration::from_secs(23))
                .build() else {
                    return emit(Event::Error("TLS unavailable".into()));
                };
            let mut ack: Vec<V> = Vec::new();
            let mut target = String::new();
            let mut cursor = V::Null;
            let mut revision = V::Null;
            loop {
                let req = json!({"op":"sync","ack":ack,"device":target,"cursor":cursor,"revision":revision});
                // Only cancel the long poll. A mutation that has started must finish once.
                let reply = tokio::select! {
                    data = post(&client, &token, &req), if !token.is_empty() => data,
                    cmd = rx.recv() => {
                        let Some(body) = cmd else { break };
                        let op = body["op"].as_str().unwrap_or_default();
                        if op == "watch" {
                            target = body["device"].as_str().unwrap_or("").into();
                            revision = V::Null;
                            cursor = V::Null;
                            continue;
                        }
                        if token.is_empty() && !matches!(op, "login" | "register") {
                            continue;
                        }
                        let message = op == "send"
                            && matches!(body["action"]["kind"].as_str(), Some("message" | "note"));
                        match post(&client, &token, &body).await {
                            Ok(data) if matches!(op, "login" | "register" | "logout") => {
                                let account = if op == "logout" { V::Null } else { data };
                                token = account["token"].as_str().unwrap_or("").to_owned();
                                emit(Event::Account(account));
                            }
                            Ok(_) => {
                                if message {
                                    emit(Event::MessageResult(true));
                                } else if op == "request" {
                                    emit(Event::FriendResult(true));
                                } else if op != "publish" {
                                    emit(Event::Done);
                                }
                                cursor = V::Null;
                                continue;
                            }
                            Err(Event::Expired) => {
                                token.clear();
                                emit(Event::Expired);
                            }
                            Err(e) => {
                                if message {
                                    emit(Event::MessageResult(false));
                                } else if op == "request" {
                                    emit(Event::FriendResult(false));
                                }
                                // A lost response may invalidate the view in the UI. Force a
                                // complete snapshot even when the peer did not change.
                                revision = V::Null;
                                cursor = V::Null;
                                emit(e);
                                continue;
                            }
                        }
                        target.clear();
                        ack.clear();
                        revision = V::Null;
                        cursor = V::Null;
                        continue;
                    }
                };
                match reply {
                    Ok(mut data) => {
                        cursor = data["cursor"].take();
                        revision = data["revision"].clone();
                        if let Some(items) = data["actions"].as_array_mut() {
                            items.retain(|item| !ack.contains(&item["receipt"]));
                            ack = items.iter().map(|item| item["receipt"].clone()).collect();
                            if !ack.is_empty() { cursor = V::Null; }
                        }
                        emit(Event::State(data));
                    }
                    Err(Event::Expired) => {
                        token.clear();
                        target.clear();
                        ack.clear();
                        revision = V::Null;
                        cursor = V::Null;
                        emit(Event::Expired);
                    }
                    Err(e) => {
                        revision = V::Null;
                        cursor = V::Null;
                        emit(e);
                        tokio::time::sleep(Duration::from_secs(3)).await;
                    }
                }
            }
        });
    });
    Transport { tx, events: read }
}
async fn post(client: &Client, token: &str, body: &V) -> Result<V, Event> {
    let offline = || Event::Error(OFFLINE.into());
    let r = client
        .post(ENDPOINT)
        .bearer_auth(token)
        .json(body)
        .send()
        .await
        .map_err(|_| offline())?;
    match r.status() {
        StatusCode::OK => r.json::<V>().await.map_err(|_| offline()),
        StatusCode::UNAUTHORIZED => Err(Event::Expired),
        status if status.is_client_error() => Err(Event::Error(
            r.text()
                .await
                .unwrap_or_default()
                .chars()
                .take(110)
                .collect(),
        )),
        _ => Err(offline()),
    }
}
