//! End-to-end scheduling experiment. Only run via server/tests/pin_latency.py.
//! The two private fixture accounts exist for the lifetime of a loopback relay.
use super::*;
use crate::Link;
use std::time::Instant;

fn peer(token: String, delay: Duration) -> Transport {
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
                let r = client
                    .post("http://127.0.0.1:29186/api")
                    .bearer_auth(token)
                    .json(body)
                    .send()
                    .await
                    .unwrap();
                assert_eq!(r.status(), StatusCode::OK, "operation {}", body["op"]);
                let data = r.json::<V>().await.unwrap();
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
