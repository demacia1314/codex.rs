use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};

const BLOCK: usize = 240 * 1024;
const MAX: usize = 48 * 1024 * 1024;
const ID: &str = "0123456789abcdef0123456789abcdef";

fn upload(bytes: &[u8], offset: usize, total: usize) -> V {
    json!({"op":"upload","device":"pc","pin":"one","id":ID,
        "offset":offset,"total":total,"data":STANDARD.encode(bytes)})
}
fn send(bytes: &[u8]) -> V {
    json!({"op":"send","device":"pc","pin":"one","action":{"kind":"message","attachment":{
        "id":ID,"name":"照片.png","size":bytes.len(),"sha256":format!("{:x}",Sha256::digest(bytes))
    }}})
}
fn download(source: &str, offset: usize) -> V {
    json!({"op":"download","source":source,"pin":"one","id":ID,"offset":offset})
}

#[test]
fn refreshing_preserves_queued_attachments_without_replaying_acknowledged_actions() {
    let r = Relay::new();
    let bytes = b"queued while working";
    r.watch("a", "one");
    r.call("a", upload(bytes, 0, bytes.len())).unwrap();
    let mut message = send(bytes);
    message["action"]["queue"] = json!(true);
    r.call("a", message.clone()).unwrap();
    let first = r.sync("pc");
    let actions = &first["actions"];
    assert_eq!(actions[0]["action"], message["action"]);
    r.refresh("a", "one");
    let second = r.sync("pc");
    assert_eq!(second["actions"], *actions);
    let ack = json!({"op":"sync","ack":[actions[0]["receipt"]]});
    assert_eq!(r.call("pc", ack).unwrap()["actions"], json!([]));
    let part = r.call("pc", download("a", 0)).unwrap();
    assert_eq!(
        STANDARD.decode(part["data"].as_str().unwrap()).unwrap(),
        bytes
    );
    r.viewer("a", |v| v.refresh.as_mut().unwrap().at -= REFRESH_INTERVAL);
    r.refresh("a", "one");
    assert_eq!(r.sync("pc")["actions"], json!([]));
    assert!(r.call("a", message).is_err());
}

#[test]
fn chunks_and_delivery_are_ordered_idempotent_and_isolated() {
    let r = Relay::new();
    for id in ["a", "b"] {
        r.watch(id, "one");
    }
    let (tx, mut rx) = watch::channel(1);
    r.0.signals.lock().unwrap().insert("owner".into(), tx);
    let bytes = [vec![6; BLOCK], vec![11; BLOCK], vec![23; 7]].concat();
    let upload_part = |i: usize| upload(&bytes[i..(i + BLOCK).min(bytes.len())], i, bytes.len());
    let first = r.call("a", upload_part(0)).unwrap();
    assert_eq!(first, json!({"offset":BLOCK,"complete":false}));
    assert_eq!(r.call("a", upload_part(0)).unwrap(), first);
    assert_eq!(
        r.call("a", upload(&vec![0; BLOCK], 0, bytes.len()))
            .unwrap_err()
            .0,
        StatusCode::CONFLICT
    );
    assert!(r.call("a", upload_part(2 * BLOCK)).is_err());
    assert!(r.call("a", send(&bytes)).is_err());
    r.call("a", upload_part(BLOCK)).unwrap();
    let last = r.call("a", upload_part(2 * BLOCK)).unwrap();
    assert_eq!(last, json!({"offset":bytes.len(),"complete":true}));
    assert_eq!(r.call("a", upload_part(2 * BLOCK)).unwrap(), last);
    assert!(!rx.has_changed().unwrap());
    assert_eq!(r.call("pc", download("a", 0)), Err(DENY));
    assert!(r.call("b", send(&bytes)).is_err());
    r.call("a", send(&bytes)).unwrap();
    assert!(rx.has_changed().unwrap());
    assert!(r.call("a", send(&bytes)).is_err());
    assert!(r.call("a", upload_part(2 * BLOCK)).is_err());
    assert_eq!(r.call("pc", download("a", 0)), Err(DENY));
    let host = r.sync("pc");
    let action = &host["actions"][0];
    assert_eq!(action["source"], "a");
    assert_eq!(action["pin"], "one");
    assert_eq!(action["action"], send(&bytes)["action"]);
    assert_eq!(r.call("b", download("a", 0)), Err(DENY));
    assert_eq!(r.call("pc", download("b", 0)), Err(DENY));
    assert!(r.call("pc", download("a", BLOCK)).is_err());
    rx.borrow_and_update();
    let mut result = Vec::new();
    for start in [0, BLOCK, 2 * BLOCK] {
        let part = r.call("pc", download("a", start)).unwrap();
        let data = STANDARD.decode(part["data"].as_str().unwrap()).unwrap();
        result.extend_from_slice(&data);
        assert_eq!(part["offset"], result.len());
        assert_eq!(part["total"], bytes.len());
        assert_eq!(part["complete"], result.len() == bytes.len());
        assert_eq!(r.call("pc", download("a", start)).unwrap(), part);
        if start == BLOCK {
            assert_eq!(r.sync("pc")["actions"], host["actions"]);
            assert!(r.call("pc", download("a", 0)).is_err());
        }
    }
    assert_eq!(result, bytes);
    let discard = json!({"op":"discard","source":"a","pin":"one","id":ID});
    for _ in 0..2 {
        r.call("pc", discard.clone()).unwrap();
    }
    assert!(!rx.has_changed().unwrap());
    assert!(r.sync("pc")["actions"].as_array().unwrap().is_empty());
    assert!(r.call("a", upload_part(0)).is_err());
    assert!(r.call("a", send(&bytes)).is_err());
    assert_eq!(r.call("pc", download("a", 0)), Err(DENY));
}

#[test]
fn unpinned_malformed_and_corrupt_messages_are_rejected() {
    let r = Relay::new();
    let data = b"voice sample";
    let packet = upload(data, 0, data.len());
    assert_eq!(r.call("a", packet.clone()), Err(DENY));
    r.watch("a", "one");
    for (key, value) in [
        ("offset", json!(-1)),
        ("offset", json!(2)),
        ("total", json!(0)),
        ("total", json!(MAX + 1)),
        ("pin", json!("")),
        ("pin", json!("two")),
        ("id", json!("abc")),
        ("id", json!("x".repeat(32))),
        ("data", json!("!".repeat(16))),
        ("source", json!("b")),
        ("data", json!("")),
    ] {
        let mut invalid = packet.clone();
        invalid[key] = value;
        assert!(r.call("a", invalid).is_err(), "{key}");
    }
    r.call("a", packet.clone()).unwrap();
    for (key, value) in [
        ("name", json!("../other")),
        ("name", json!("COM1.txt")),
        ("name", json!("bad\\path")),
        ("name", json!("file\u{202e}txt")),
        ("size", json!(1)),
        ("sha256", json!("0".repeat(64))),
    ] {
        let mut invalid = send(data);
        invalid["action"]["attachment"][key] = value;
        assert!(r.call("a", invalid).is_err(), "{key}");
    }
    let mut invalid = send(data);
    invalid["action"]["kind"] = json!("settings");
    assert!(r.call("a", invalid).is_err());
    invalid = send(data);
    invalid.as_object_mut().unwrap().remove("pin");
    assert!(r.call("a", invalid).is_err());
    assert_eq!(r.sync("pc")["actions"], json!([]));
    r.call("a", send(data)).unwrap();
    for _ in 0..2 {
        r.call(
            "a",
            json!({"op":"discard","device":"pc","pin":"one","id":ID}),
        )
        .unwrap();
    }
    assert_eq!(r.sync("pc")["actions"], json!([]));
    assert!(r.call("a", packet).is_err());
}

#[test]
fn disappearing_pin_or_consent_destroys_an_inflight_file() {
    let r = Relay::new();
    let data = b"sample";
    let packet = upload(data, 0, data.len());
    r.befriend();
    r.grant(1);
    r.consent();
    r.watch("phone", "one");
    assert_eq!(r.call("phone", packet.clone()), Err(DENY));
    r.grant(2);
    r.consent();
    for actor in ["phone", "a"] {
        r.watch(actor, "one");
        r.call(actor, packet.clone()).unwrap();
        r.call(actor, send(data)).unwrap();
        assert_eq!(r.sync("pc")["actions"].as_array().unwrap().len(), 1);
        if actor == "phone" {
            r.call("pc", json!({"op":"disconnect","device":"phone"}))
                .unwrap();
            r.consent();
        } else {
            r.watch(actor, "two");
        }
        r.watch(actor, "one");
        assert_eq!(r.call("pc", download(actor, 0)), Err(DENY));
        assert!(r.call(actor, send(data)).is_err());
        assert!(r.call(actor, packet.clone()).is_err());
        assert_eq!(r.sync("pc")["actions"], json!([]));
    }
}

#[test]
fn byte_reservations_are_bounded_and_released_on_cancel_or_offline() {
    let r = Relay::new();
    let big = upload(&vec![1; BLOCK], 0, MAX);
    for id in ["a", "b", "c", "d"] {
        r.watch(id, "one");
    }
    for id in ["a", "b", "c"] {
        r.call(id, big.clone()).unwrap();
    }
    assert_eq!(r.call("d", big.clone()), Err(BUSY));
    r.call(
        "a",
        json!({"op":"discard","device":"pc","id":ID,"pin":"one"}),
    )
    .unwrap();
    r.call("d", big.clone()).unwrap();
    let mut extra = big;
    extra["id"] = json!("c".repeat(32));
    r.0.lock().unwrap().live.get_mut("b").unwrap().seen = now() - 41;
    attachments::collect(&mut r.0.lock().unwrap());
    assert_eq!(r.call("d", extra.clone()), Err(BUSY));
    r.call("a", extra).unwrap();
}

#[test]
fn full_size_file_round_trips_under_transfer_rate_limits() {
    let r = Relay::new();
    r.watch("a", "one");
    let mut digest = Sha256::new();
    for start in (0..MAX).step_by(BLOCK) {
        let bytes = vec![(start / BLOCK) as u8; BLOCK.min(MAX - start)];
        digest.update(&bytes);
        let response = r.call("a", upload(&bytes, start, MAX)).unwrap();
        assert_eq!(response["offset"], start + bytes.len());
    }
    let digest = format!("{:x}", digest.finalize());
    r.call(
        "a",
        json!({"op":"send","device":"pc","pin":"one","action":{"kind":"message",
        "attachment":{"id":ID,"name":"full.mp4","size":MAX,"sha256":digest}}}),
    )
    .unwrap();
    let first = r.sync("pc");
    let receipt = &first["actions"][0]["receipt"];
    r.call("pc", json!({"op":"sync","ack":[receipt]})).unwrap();
    let mut actual = Sha256::new();
    for start in (0..MAX).step_by(BLOCK) {
        let response = r.call("pc", download("a", start)).unwrap();
        let bytes = STANDARD.decode(response["data"].as_str().unwrap()).unwrap();
        actual.update(&bytes);
        assert_eq!(response["offset"], start + bytes.len());
    }
    assert_eq!(digest, format!("{:x}", actual.finalize()));
    r.call(
        "pc",
        json!({"op":"discard","source":"a","id":ID,"pin":"one"}),
    )
    .unwrap();
}
