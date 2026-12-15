//! End-to-end scheduling experiment. Only run via server/tests/pin_latency.py.
//! The two private fixture accounts exist for the lifetime of a loopback relay.
use super::*;
use crate::Link;
#[cfg(test)]
use std::time::Instant;

/// Desktop integration tests pass a disposable account created on the local
/// relay. This transport has no endpoint option and cannot follow redirects.
#[cfg(feature = "loopback-fixture")]
impl Link {
    pub fn loopback_fixture(mut account: V) -> Self {
        let token = account["token"].take().as_str().unwrap().to_owned();
        account["token"] = json!("loopback");
        let mut link = Link::new(account, false);
        link.net = Some(peer(token, Duration::from_millis(60)));
        link
    }
}

pub(crate) fn peer(token: String, delay: Duration) -> Transport {
    delayed_peer(token, delay, Duration::ZERO)
}

fn delayed_peer(token: String, delay: Duration, slow_upload: Duration) -> Transport {
    let (tx, rx) = queue::channel(24);
    let (events, read) = mpsc::channel();
    tokio::task::spawn_local(async move {
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(21))
            .build()
            .unwrap();
        run(
            token,
            rx,
            |event| {
                let _ = events.send(event);
            },
            async |token, body| {
                if !delay.is_zero() {
                    tokio::time::sleep(delay / 2).await;
                }
                if body["op"] == "publish" && body["view"]["slow"] == true {
                    tokio::time::sleep(slow_upload).await;
                }
                let r = client
                    .post("http://127.0.0.1:29186/api")
                    .bearer_auth(token)
                    .json(body)
                    .send()
                    .await
                    .unwrap();
                assert_eq!(r.status(), StatusCode::OK, "operation {}", body["op"]);
                let data = r.json::<V>().await.unwrap();
                // An asymmetric stall can hit either side. The host receipt
                // should reach the UI before this HTTP reply finishes.
                if body["op"] == "send" && !slow_upload.is_zero() {
                    tokio::time::sleep(slow_upload).await;
                    return Err(Failure::Temporary);
                }
                if !delay.is_zero() {
                    tokio::time::sleep(delay / 2).await;
                }
                Ok(data)
            },
        )
        .await;
    });
    Transport { tx, events: read }
}

#[tokio::test]
#[ignore = "run with a disposable local relay using server/tests/pin_latency.py"]
async fn independent_read_to_phone() {
    tokio::task::LocalSet::new().run_until(experiment()).await;
}

#[cfg(test)]
async fn experiment() {
    let var = |name: &str| std::env::var(name).unwrap();
    let pc = var("LINK_QA_DESKTOP");
    let token = var("LINK_QA_HOST_TOKEN");
    let latency = Duration::from_millis(var("LINK_QA_RTT").parse().unwrap());
    let mut host = Link::new(json!({"token":token,"id":pc}), false);
    host.net = Some(peer(token, latency));
    let phone = peer(var("LINK_QA_PHONE_TOKEN"), latency);
    let ctx = egui::Context::default();
    let mut frame = tokio::time::interval(Duration::from_millis(16));
    frame.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut samples = [Vec::new(), Vec::new()];
    for (group, immediate) in [false, true, true, false].into_iter().enumerate() {
        for ms in [15, 95, 301, 516, 720, 966] {
            let name = format!("chat-{group}-{ms}");
            let start = Instant::now();
            phone
                .tx
                .send(json!({"op":"watch","device":pc,"pin":name}))
                .await
                .unwrap();
            let mut due = None;
            let mut ready = false;
            'wait: loop {
                frame.tick().await;
                assert!(
                    start.elapsed() < Duration::from_secs(5),
                    "pin {name} timed out"
                );
                while let Ok(event) = phone.events.try_recv() {
                    let Event::State(data) = event else {
                        panic!("phone disconnected")
                    };
                    if data["pin"] != name || data["view"]["loading"] == true {
                        continue;
                    }
                    assert_eq!(data["view"]["thread"], name);
                    assert_eq!(data["view"]["rows"][0]["text"], name);
                    let after = Instant::now()
                        .checked_duration_since(due.unwrap())
                        .unwrap()
                        .as_millis();
                    samples[usize::from(immediate)].push(after);
                    println!(
                        "wake={immediate} read_ms={ms} total_ms={} ready_to_phone_ms={after}",
                        start.elapsed().as_millis()
                    );
                    break 'wait;
                }
                assert!(host.tick(&ctx).is_empty());
                let Some(watcher) = host.watchers().iter().find(|w| w["pin"] == name) else {
                    continue;
                };
                let viewer = watcher["id"].as_str().unwrap().to_owned();
                let completes =
                    *due.get_or_insert_with(|| Instant::now() + Duration::from_millis(ms));
                if !ready && Instant::now() >= completes {
                    ready = true;
                    if immediate {
                        host.prioritize_publish();
                    }
                }
                host.publish(&ctx,|| {
                    let view=if ready {
                        json!({"independent":true,"thread":name,"rows":[{"text":name}]})
                    }else{json!({"independent":true,"loading":true})};
                    json!({"independent":true,"thread":"home","private":{viewer:{"pin":name,"view":view}}})
                });
            }
        }
    }
    let [before, after] = samples.map(|mut values| {
        values.sort_unstable();
        (values[values.len() / 2], values[values.len() - 1])
    });
    println!(
        "rtt={} ms, ready-to-phone (upper median, max) before={before:?} after={after:?}",
        latency.as_millis()
    );
    assert!(after.1 < before.1 && after.0 < before.0);
}

// Hold a streaming host snapshot in flight while a phone sends to the same
// running turn. Measure host delivery separately from the Core receipt.
#[tokio::test]
#[ignore = "run with a disposable local relay using server/tests/pin_latency.py"]
async fn steer_during_streaming_publish() {
    tokio::task::LocalSet::new().run_until(async {
        let var=|name:&str|std::env::var(name).unwrap();
        let pc=var("LINK_QA_DESKTOP");
        let token=var("LINK_QA_HOST_TOKEN");
        let mobile=var("LINK_QA_PHONE_TOKEN");
        let delay=Duration::from_millis(var("LINK_QA_RTT").parse().unwrap());
        let stall=Duration::from_millis(640);
        let mut host=Link::new(json!({"token":token,"id":pc}),false);
        let mut phone=Link::new(json!({"token":mobile}),true);
        host.net=Some(delayed_peer(token,delay,stall));
        phone.net=Some(delayed_peer(mobile,delay,stall));
        let ctx=egui::Context::default();
        phone.target=pc;
        phone.select_remote(&ctx,"active",false);
        let mut frame=tokio::time::interval(Duration::from_millis(12));
        frame.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut received=vec![];
        let mut rows=vec![json!({"text":"Streaming...".repeat(1120)})];
        let mut ack=V::Null;
        let mut worst=0;
        for i in 0..5 {
            let start=Instant::now();
            let mut sent:Option<Instant>=None;
            let mut slow=false;
            let mut receipt=None;
            loop {
                frame.tick().await;
                assert!(start.elapsed()<Duration::from_secs(6),"trial {i}, offline={}, sent={}, received={}, pin={}, watch={}, error={}",!phone.online,sent.is_some(),received.len(),phone.pin,host.watchers().len(),phone.error);
                assert!(phone.tick(&ctx).is_empty());
                for envelope in host.tick(&ctx) {
                    let a=&envelope["action"];
                    assert_eq!(a["turn"],"working");
                    assert_eq!(a["steer"],true);
                    assert!(a["queue"].is_null());
                    assert_eq!(a["text"],format!("extra {i}"));
                    assert_eq!(received.len(),i);
                    received.push(a["messageId"].clone());
                    receipt=Some(Instant::now());
                    ack=json!({"id":a["messageId"],"accepted":true});
                    rows.push(json!({"user":true,"text":a["text"]}));
                    host.report_deliveries(&ctx,vec![json!({"receipt":envelope["receipt"],"accepted":true})]);
                    host.prioritize_publish();
                }
                if let Some(sent_at)=sent && !phone.pending_here(){
                    assert!(phone.error.is_empty() && phone.inputs[5].is_empty());
                    assert!(phone.view["messageAck"]==ack || phone.data["delivery"]["messageAck"]==ack);
                    assert!(sent_at.elapsed()<stall,"receipt waited for a stale publication");
                    let elapsed=receipt.unwrap().duration_since(sent_at).as_millis();
                    worst=worst.max(elapsed);
                    println!("rtt={} stream={} host_ms={elapsed} ack_ms={}",delay.as_millis(),stall.as_millis(),sent_at.elapsed().as_millis());
                    break;
                }
                let Some(viewer)=host.watchers().iter().find(|w|w["pin"]=="active").map(|w|w["id"].as_str().unwrap().to_owned()) else{continue};
                let ready=phone.supports_send(crate::SendMode::Steer) && !phone.binding_pin();
                if !slow && ready {host.prioritize_publish();}
                host.publish(&ctx,||{
                    let view=json!({"independent":true,"busy":true,"thread":"active","turn":"working","scope":"abc","rows":rows,
                        "messageAck":ack,"steerSupported":true,"queueSupported":true,"messageAckSupported":true});
                    json!({"independent":true,"thread":"home","slow":ready && !slow,"s":i,"private":{viewer:{"pin":"active","view":view}}})
                });
                if !slow && host.publishing.as_ref().is_some_and(|v|v["slow"]==true){
                    slow=true;
                    phone.inputs[5]=format!("extra {i}");
                    phone.send_message(&ctx,true,crate::SendMode::Steer);
                    assert!(phone.pending_here());
                    sent=Some(Instant::now());
                }
            }
        }
        assert_eq!(received.len(),5);
        assert!(worst<stall.as_millis(),"a snapshot blocked the host command for {worst}ms");
    }).await;
}
