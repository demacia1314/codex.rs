use super::*;
mod files;

struct Relay(App);

impl Relay {
    fn new() -> Self {
        let db = Connection::open_in_memory().unwrap();
        init(&db).unwrap();
        for (user, devices) in [
            ("owner", &["pc", "a", "b", "c", "d", "e"][..]),
            ("friend", &["phone", "tablet"][..]),
        ] {
            db.execute("INSERT INTO users(name,pass) VALUES(?,'')", [user])
                .unwrap();
            for &id in devices {
                db.execute(
                    "INSERT INTO devices VALUES(?,?,?, ?,unixepoch()+600)",
                    params![id, user, id, hash(&hash(id))],
                )
                .unwrap();
            }
        }
        let relay = Self(App::new(db, invite::Codes::test()));
        relay.publish(json!({"independent":true,"title":"main only","threads":["one","two"]}));
        relay
    }
    fn call(&self, id: &str, body: V) -> Result<V> {
        call(&self.0, &body, &hash(id), "test")
    }
    fn sync(&self, id: &str) -> V {
        self.call(id, json!({"op":"sync"})).unwrap()
    }
    fn watch(&self, id: &str, pin: &str) -> V {
        self.call(id, json!({"op":"sync","device":"pc","pin":pin}))
            .unwrap()
    }
    fn refresh(&self, id: &str, pin: &str) -> V {
        self.call(
            id,
            json!({"op":"sync","device":"pc","pin":pin,"refresh":true}),
        )
        .unwrap()
    }
    fn publish(&self, view: V) {
        self.call("pc", json!({"op":"publish","view":view}))
            .unwrap();
    }
    fn viewer<T>(&self, source: &str, update: impl FnOnce(&mut Viewer) -> T) -> T {
        let mut state = self.0.lock().unwrap();
        let host = state.live.get_mut("pc").unwrap();
        update(host.watchers.get_mut(source).unwrap())
    }
    fn grant(&self, level: i64) {
        self.call("pc", json!({"op":"grant","user":"friend","level":level}))
            .unwrap();
    }
    fn consent(&self) {
        self.call("phone", json!({"op":"connect","device":"pc"}))
            .unwrap();
        assert!(self.watch("phone", "one")["revision"].is_null());
        let r = self.sync("pc");
        self.call(
            "pc",
            json!({"op":"permit","device":"phone","request":r["links"][0]["request"]}),
        )
        .unwrap();
    }
    fn befriend(&self) {
        self.call("phone", json!({"op":"request","user":"owner"}))
            .unwrap();
        self.call("pc", json!({"op":"accept","user":"friend"}))
            .unwrap();
    }
}

#[test]
fn device_grants_only_reset_the_affected_direction_and_preserve_other_hosts() {
    let r = Relay::new();
    r.befriend();
    r.grant(2);
    r.consent();
    for (src, dst, owner) in [("tablet", "a", "friend"), ("pc", "phone", "owner")] {
        r.call(dst, json!({"op":"grant","user":owner,"level":2}))
            .unwrap();
        r.call(src, json!({"op":"connect","device":dst})).unwrap();
        let host = r.sync(dst);
        let request = &host["links"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == src)
            .unwrap()["request"];
        r.call(dst, json!({"op":"permit","device":src,"request":request}))
            .unwrap();
    }
    let connected = |src, dst: &str| {
        r.sync(src)["devices"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["id"] == dst && d["connected"] == true)
    };
    r.watch("phone", "one");
    r.grant(1);
    assert!(!connected("phone", "pc"));
    assert!(connected("tablet", "a"));
    assert!(connected("pc", "phone"));
    assert!(connected("pc", "a"));
    assert_eq!(r.sync("pc")["watchers"], json!([]));
    r.call("phone", json!({"op":"remove","user":"owner"}))
        .unwrap();
    assert!(!connected("tablet", "a"));
    assert!(!connected("pc", "phone"));
}

#[test]
fn stable_updates_wake_only_authorized_viewers_but_friends_see_presence_changes() {
    let r = Relay::new();
    r.befriend();
    r.grant(1);
    let (owner_tx, mut owner) = watch::channel(0u64);
    let (friend_tx, mut friend) = watch::channel(0u64);
    r.0.signals
        .lock()
        .unwrap()
        .extend([("owner".into(), owner_tx), ("friend".into(), friend_tx)]);
    let device = || {
        r.sync("phone")["devices"]
            .as_array()
            .unwrap()
            .iter()
            .find(|d| d["id"] == "pc")
            .unwrap()
            .clone()
    };
    r.publish(json!({"title":"private"}));
    assert!(owner.has_changed().unwrap());
    assert!(!friend.has_changed().unwrap());
    owner.borrow_and_update();
    r.publish(json!({"busy":true}));
    assert!(friend.has_changed().unwrap());
    assert_eq!(device()["busy"], false);
    r.call("phone", json!({"op":"connect","device":"pc"}))
        .unwrap();
    assert_eq!(device()["waiting"], true);
    assert_eq!(device()["connected"], false);
    friend.borrow_and_update();
    r.publish(json!({"working":true}));
    assert!(!friend.has_changed().unwrap());
    let request = r.sync("pc")["links"][0]["request"].clone();
    r.call(
        "pc",
        json!({"op":"permit","device":"phone","request":request}),
    )
    .unwrap();
    assert_eq!(device()["waiting"], false);
    assert_eq!(device()["connected"], true);
    assert_eq!(device()["busy"], true);
    friend.borrow_and_update();
    r.publish(json!({"busy":true,"title":"updated"}));
    assert!(friend.has_changed().unwrap());
    r.0.lock()
        .unwrap()
        .db
        .execute("UPDATE connections SET until=unixepoch()", [])
        .unwrap();
    friend.borrow_and_update();
    r.publish(json!({"busy":true,"title":"expired"}));
    assert!(!friend.has_changed().unwrap());
    assert_eq!(device()["connected"], false);
    assert_eq!(device()["waiting"], false);
    r.publish(json!({"busy":false}));
    assert!(friend.has_changed().unwrap());
}

#[test]
fn independent_snapshots_are_per_device_even_for_the_same_pin_and_account() {
    let r = Relay::new();
    let loading = json!({"independent":true,"loading":true,"threads":["one","two"]});
    for id in ["a", "b"] {
        let state = r.watch(id, "one");
        assert_eq!(state["pin"], "one");
        assert_eq!(state["view"], loading);
        assert_eq!(state["watchers"], json!([]));
    }
    // A stale publication cannot populate a new, unannounced subscription.
    r.publish(json!({"independent":true,"private":{"a":{"pin":"one","view":{"title":"old"}}}}));
    assert_eq!(r.watch("a", "one")["view"]["loading"], true);
    let host = r.sync("pc");
    assert_eq!(
        host["watchers"],
        json!([{"id":"a","pin":"one"},{"id":"b","pin":"one"}])
    );
    assert_eq!(host["needsPublish"], true);
    let mut view = json!({"independent":true,"title":"main only","threads":["one","two"],
    "nested":[{"private":{"bad":"hidden"}}],"private":{
        "a":{"pin":"one","view":{"title":"A only","private":{"bad":"hidden"}}},
        "b":{"pin":"two","view":{"title":"B only"}},
        "c":{"pin":"one","view":{"title":"not subscribed"}}
    }});
    r.publish(view.clone());
    assert_eq!(r.watch("a", "one")["view"], json!({"title":"A only"}));
    assert_eq!(r.watch("b", "one")["view"], loading);
    assert_eq!(r.sync("pc")["needsPublish"], true);
    let old = r.call("c", json!({"op":"sync","device":"pc"})).unwrap();
    assert_eq!(old["pin"], "");
    assert_eq!(
        old["view"],
        json!({"independent":true,"title":"main only","threads":["one","two"],"nested":[{}]})
    );
    assert!(!old.to_string().contains("hidden"));
    view["private"]["b"]["pin"] = json!("one");
    r.publish(view);
    let state = r.watch("b", "one");
    assert_eq!(state["view"], json!({"title":"B only"}));
    assert_eq!(r.sync("pc")["needsPublish"], false);
    let poll = json!({"op":"sync","device":"pc","pin":"one","revision":state["revision"]});
    assert!(r.call("b", poll).unwrap().get("view").is_none());
    assert_eq!(r.watch("b", "")["view"]["title"], "main only");
    assert_eq!(r.sync("pc")["watchers"], json!([{"id":"a","pin":"one"}]));
    assert_eq!(r.watch("b", "one")["view"], loading);
}

#[test]
fn project_picker_is_owner_only_for_public_private_and_loading_views() {
    let r = Relay::new();
    r.befriend();
    r.grant(2);
    r.consent();
    let mut view = json!({"independent":true, "thread":"one","private":{
        "_projects":{"items":[{"id":"deadbeef","name":"Hidden folder"}],"current":"deadbeef"}
    }});
    r.publish(view.clone());
    assert_eq!(r.watch("a", "")["view"]["projectId"], "deadbeef");
    assert_eq!(
        r.watch("a", "one")["view"]["projects"][0]["name"],
        "Hidden folder"
    );
    for pin in ["", "one"] {
        assert!(!r.watch("phone", pin).to_string().contains("deadbeef"));
    }
    let host = r.sync("pc");
    let watchers = host["watchers"].as_array().unwrap();
    assert!(
        watchers
            .iter()
            .any(|w| w["id"] == "a" && w["owner"] == true)
    );
    assert!(
        watchers
            .iter()
            .any(|w| w["id"] == "phone" && w.get("owner").is_none())
    );
    for source in ["a", "phone"] {
        view["private"][source] = json!({"pin":"one","view":{"thread":"one","rows":[]}});
    }
    r.publish(view);
    assert_eq!(r.watch("a", "one")["view"]["projects"][0]["id"], "deadbeef");
    assert!(!r.watch("phone", "one").to_string().contains("deadbeef"));
    r.publish(json!({"independent":true}));
    assert!(r.watch("a", "one")["view"].get("projects").is_none());
}

#[tokio::test]
async fn unchanged_web_revision_is_lossless_and_suppresses_repeated_transcripts() {
    let r = Relay::new();
    r.0.lock().unwrap().live.get_mut("pc").unwrap().rev = u64::MAX;
    let mut headers = HeaderMap::new();
    headers.insert(
        "authorization",
        format!("Bearer {}", hash("a")).parse().unwrap(),
    );
    let mut body = json!({"op":"sync","web":true,"device":"pc"});
    let first = api(State(r.0.clone()), headers.clone(), Json(body.clone()))
        .await
        .unwrap()
        .0;
    assert_eq!(first["revision"], u64::MAX.to_string());
    assert!(first["view"].is_object());
    body["revision"] = first["revision"].clone();
    let next = api(State(r.0.clone()), headers, Json(body))
        .await
        .unwrap()
        .0;
    assert!(next.get("view").is_none());
    assert_eq!(r.watch("a", "")["revision"], u64::MAX);
    r.publish(json!({"independent":true,"title":"next"}));
    let new = r
        .call(
            "a",
            json!({"op":"sync","device":"pc","revision":first["revision"]}),
        )
        .unwrap();
    assert_eq!(new["view"]["title"], "next");
}

#[test]
fn refresh_rearms_only_the_authorized_viewer_and_rejects_delayed_publications() {
    let r = Relay::new();
    r.publish(json!({"supportsRefresh":true,"independent":true,"thread":"one","title":"public"}));
    r.watch("a", "one");
    r.watch("b", "one");
    r.sync("pc");
    let original = json!({"supportsRefresh":true,"independent":true,"thread":"one","title":"public","private":{
        "a":{"pin":"one","view":{"thread":"one","title":"before"}},
        "b":{"pin":"one","view":{"thread":"one","title":"other"}}
    }});
    r.publish(original.clone());
    let previous = r.watch("a", "one");
    let (tx, mut rx) = watch::channel(20);
    r.0.signals.lock().unwrap().insert("owner".into(), tx);
    let request = json!({"op":"sync","device":"pc","pin":"one","refresh":true,"revision":previous["revision"]});
    let waiting = r.call("a", request.clone()).unwrap();
    assert_eq!(waiting["view"]["loading"], true);
    assert!(!waiting.to_string().contains("public"));
    assert!(rx.has_changed().unwrap());
    rx.borrow_and_update();
    r.call("a", request).unwrap();
    assert!(!rx.has_changed().unwrap());
    r.publish(original.clone()); // sent before the refresh was announced
    let host = r.sync("pc");
    assert_eq!(host["needsPublish"], true);
    let challenge = host["watchers"][0]["refreshId"].as_u64().unwrap();
    assert_ne!(challenge, 0);
    assert_eq!(host["watchers"][1], json!({"id":"b","pin":"one"}));
    assert_eq!(r.watch("b", "one")["view"]["title"], "other");
    assert_eq!(r.watch("a", "one")["view"]["loading"], true);
    for token in [None, Some(challenge.wrapping_add(1))] {
        let mut stale = original.clone();
        if let Some(token) = token {
            stale["private"]["a"]["refreshId"] = json!(token);
        }
        r.publish(stale);
        assert_eq!(r.watch("a", "one")["view"]["loading"], true);
    }
    let reminder = r.sync("pc");
    assert_eq!(reminder["needsPublish"], true);
    assert_eq!(reminder["watchers"], host["watchers"]);
    assert_eq!(r.sync("pc")["needsPublish"], false); // reminders are throttled
    let mut next = original.clone();
    next["private"]["a"]["refreshId"] = json!(challenge);
    next["private"]["a"]["view"]["title"] = json!("after");
    let mut wrong = next.clone();
    wrong["private"]["a"]["view"]["thread"] = json!("another");
    r.publish(wrong);
    assert_eq!(r.watch("a", "one")["view"]["loading"], true);
    let mut partial = next.clone();
    partial["private"]["a"]["view"] = json!({"independent":true});
    r.publish(partial);
    assert_eq!(r.watch("a", "one")["view"]["loading"], true);
    r.publish(next.clone());
    r.publish(original);
    assert_eq!(
        r.watch("a", "one")["view"],
        json!({"thread":"one","title":"after"})
    );
    assert_eq!(r.sync("pc")["needsPublish"], false);
    r.viewer("a", |v| v.refresh.as_mut().unwrap().at -= REFRESH_INTERVAL);
    r.refresh("a", "one");
    let host = r.sync("pc");
    assert_ne!(host["watchers"][0]["refreshId"], challenge);
    r.publish(next);
    assert_eq!(r.watch("a", "one")["view"]["loading"], true);
}

#[test]
fn missing_or_loading_snapshots_time_out_without_a_new_revision_and_can_recover() {
    for explicit in [false, true] {
        let r = Relay::new();
        r.watch("a", "one");
        r.sync("pc");
        let loading = json!({"independent":true,"thread":"one","title":"not for viewer","private":{
            "a":{"pin":"one","view":{"independent":true,"loading":true}}
        }});
        if explicit {
            r.publish(loading.clone());
        }
        let initial = r.watch("a", "one");
        assert_eq!(initial["view"]["loading"], true);
        let request = json!({"op":"sync","device":"pc","pin":"one","revision":initial["revision"]});
        assert!(r.call("a", request.clone()).unwrap().get("view").is_none());
        r.viewer("a", |v| {
            v.waiting_since = Some(Instant::now() - LOAD_TIMEOUT)
        });
        let expired = r.call("a", request).unwrap();
        assert_eq!(expired["revision"], initial["revision"]);
        assert_eq!(expired["view"]["timedOut"], true);
        assert_eq!(expired["view"]["unavailable"], true);
        assert!(!expired.to_string().contains("not for viewer"));
        if explicit {
            r.publish(loading);
            assert_eq!(r.watch("a", "one")["view"]["timedOut"], true);
        }
        assert_eq!(r.sync("pc")["needsPublish"], false);
        assert_eq!(r.refresh("a", "one")["view"]["loading"], true);
        assert_eq!(r.sync("pc")["needsPublish"], true);
        // A legacy host cannot echo the new field but can still satisfy a refresh.
        r.publish(json!({"independent":true,"private":{"a":{"pin":"one","view":{"thread":"one","title":"ok"}}}}));
        assert_eq!(r.watch("a", "one")["view"]["title"], "ok");
    }
}

#[tokio::test]
async fn refresh_uses_a_fresh_id_after_reconnect_and_bypasses_the_idle_cursor() {
    let r = Relay::new();
    r.publish(json!({"supportsRefresh":true,"independent":true}));
    r.watch("a", "one");
    let start = Instant::now() - Duration::from_secs(6);
    r.viewer("a", |v| v.waiting_since = Some(start));
    let (tx, _rx) = watch::channel(87);
    r.0.signals.lock().unwrap().insert("owner".into(), tx);
    let mut headers = HeaderMap::new();
    headers.insert(
        "authorization",
        format!("Bearer {}", hash("a")).parse().unwrap(),
    );
    let result = tokio::time::timeout(
        Duration::from_secs(2),
        api(
            State(r.0.clone()),
            headers,
            Json(json!({"op":"sync","device":"pc","pin":"one","refresh":true,"cursor":87})),
        ),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(result.0["view"]["loading"], true);
    assert_eq!(r.viewer("a", |v| v.waiting_since), Some(start));
    let old = r.sync("pc")["watchers"][0]["refreshId"].clone();
    r.0.lock().unwrap().live.get_mut("a").unwrap().seen = now() - 41;
    assert_eq!(r.refresh("a", "one")["view"]["loading"], true);
    let current = r.sync("pc")["watchers"][0]["refreshId"].clone();
    assert!(current.is_u64() && old.is_u64() && current != old);
    r.publish(
        json!({"supportsRefresh":true,"independent": true,"private":{
            "a":{"pin":"one","refreshId":old,"view":{"thread":"one","title":"stale"}}
        }}),
    );
    assert_eq!(r.watch("a", "one")["view"]["loading"], true);
    r.publish(json!({"supportsRefresh":true,"independent":true,"private":{
        "a":{"pin":"one","refreshId":current,"view":{"thread":"one","title":"ready"}}
    }}));
    assert_eq!(r.watch("a", "one")["view"]["title"], "ready");
}

#[test]
fn fresh_views_support_null_markers_and_a_draft_receiving_a_real_thread_id() {
    let r = Relay::new();
    r.watch("a", "one");
    r.watch("b", "draft-fresh");
    r.sync("pc");
    r.publish(json!({"supportsRefresh":true,"independent":true,"private":{
        "a":{"pin":"one","refreshId":null,"view":{"thread":"one","title":"ready"}},
        "b":{"pin":"draft-fresh","view":{"thread":"created","title":"new"}}
    }}));
    assert_eq!(r.watch("a", "one")["view"]["title"], "ready");
    assert_eq!(r.watch("b", "draft-fresh")["view"]["thread"], "created");
}

#[test]
fn refresh_never_bypasses_grants_or_restores_a_revoked_consent() {
    let r = Relay::new();
    r.befriend();
    r.grant(1);
    r.consent();
    assert!(r.refresh("phone", "one")["revision"].is_null());
    assert_eq!(r.sync("pc")["watchers"], json!([]));
    r.grant(2);
    r.consent();
    r.watch("phone", "one");
    r.refresh("phone", "one");
    assert!(r.sync("pc")["watchers"][0]["refreshId"].is_u64());
    r.grant(0);
    assert!(r.refresh("phone", "one")["revision"].is_null());
    assert_eq!(r.sync("pc")["watchers"], json!([]));
}

#[test]
fn pin_limits_capacity_recovery_legacy_hosts_and_bounded_publication() {
    let r = Relay::new();
    for pin in [
        json!(false),
        json!(null),
        json!("x".repeat(97)),
        json!("a.b"),
        json!("x/y"),
        json!("非"),
        json!("\na"),
    ] {
        assert_eq!(
            r.call("a", json!({"op":"sync","device":"pc","pin":pin})),
            Err(BAD)
        );
    }
    assert!(r.watch("pc", "one")["view"].is_null());
    for (id, pin) in [
        ("a", "draft-123"),
        ("b", "UP_Low-4"),
        ("c", "x"),
        ("d", &"a".repeat(96)),
    ] {
        assert_eq!(r.watch(id, pin)["view"]["loading"], true);
    }
    let capped = r.watch("e", "five");
    assert_eq!(
        capped["view"],
        json!({"independent":true,"unavailable":true,"threads":["one","two"]})
    );
    assert_eq!(r.sync("pc")["watchers"].as_array().unwrap().len(), 4);
    assert_eq!(
        r.call(
            "e",
            json!({"op":"send","device":"pc","pin":"five","action":{"kind":"stop"}})
        ),
        Err(CHANGED)
    );
    r.sync("a");
    let retry = r
        .call(
            "e",
            json!({"op":"sync","device":"pc","pin":"five","revision":capped["revision"]}),
        )
        .unwrap();
    assert_eq!(retry["view"]["loading"], true);
    r.publish(json!({"title":"legacy","private":{"secret":"never expose"}}));
    assert_eq!(r.sync("pc")["watchers"], json!([]));
    assert_eq!(r.watch("e", "five")["view"]["unavailable"], true);
    assert_eq!(r.watch("e", "")["view"], json!({"title":"legacy"}));
    r.call(
        "e",
        json!({"op":"send","device":"pc","action":{"kind":"message"}}),
    )
    .unwrap();
    let state = r.sync("pc");
    assert_eq!(state["actions"][0]["pin"], "");
    assert_eq!(state["actions"][0]["source"], "e");
    r.publish(json!({"data":"x".repeat(MAX_VIEW_BYTES-11)}));
    assert_eq!(
        r.call(
            "pc",
            json!({"op":"publish","view":{"data":"x".repeat(MAX_VIEW_BYTES-10)}})
        ),
        Err(BAD)
    );
    assert_eq!(
        r.watch("a", "")["view"]["data"].as_str().unwrap().len(),
        MAX_VIEW_BYTES - 11
    );
}

#[test]
fn actions_bind_before_enqueue_and_cannot_cross_a_repeated_selection() {
    let r = Relay::new();
    r.watch("a", "one");
    r.watch("b", "two");
    let send =
        json!({"op":"send","device":"pc","source":"b","pin":"one","action":{"kind":"settings"}});
    r.call("a", send.clone()).unwrap();
    assert_eq!(r.call("b", send.clone()), Err(CHANGED));
    r.call(
        "b",
        json!({"op":"send","device":"pc","action":{"kind":"stop"}}),
    )
    .unwrap();
    let state = r.sync("pc");
    let actions = &state["actions"];
    assert_eq!(actions[0]["source"], "a");
    assert_eq!(actions[0]["from"], "owner");
    assert_eq!(actions[0]["pin"], "one");
    assert_eq!(actions[1]["source"], "b");
    assert_eq!(actions[1]["pin"], "two");
    assert_eq!(r.sync("pc")["actions"], *actions);
    r.watch("a", "two");
    assert_eq!(r.call("a", send.clone()), Err(CHANGED));
    r.watch("a", "one");
    assert_eq!(r.sync("pc")["actions"], json!([actions[1]]));
    let ack = r
        .call("pc", json!({"op":"sync","ack":[actions[1]["receipt"]]}))
        .unwrap();
    assert_eq!(ack["actions"], json!([]));
    r.call("a", send).unwrap();
    r.sync("a");
    assert_eq!(r.sync("pc")["actions"], json!([]));
}

#[test]
fn friend_grants_consent_and_expiry_are_rechecked_on_every_path() {
    let r = Relay::new();
    r.befriend();
    assert!(r.watch("phone", "one")["view"].is_null());
    r.grant(1);
    r.consent();
    assert_eq!(r.watch("phone", "")["view"]["title"], "main only");
    assert!(r.watch("phone", "one")["view"].is_null());
    assert_eq!(r.sync("pc")["watchers"], json!([]));
    let send = json!({"op":"send","device":"pc","pin":"one","action":{"kind":"stop"}});
    assert_eq!(r.call("phone", send.clone()), Err(DENY));
    r.grant(2);
    assert!(r.watch("phone", "one")["view"].is_null());
    r.consent();
    assert_eq!(r.watch("phone", "one")["view"]["loading"], true);
    assert_eq!(
        r.sync("pc")["watchers"],
        json!([{"id":"phone","pin":"one"}])
    );
    r.publish(json!({"independent":true,"private":{"phone":{"pin":"one","view":{"title":"private phone"}}}}));
    assert_eq!(r.watch("phone", "one")["view"]["title"], "private phone");
    assert!(r.watch("tablet", "one")["view"].is_null());
    r.call("phone", send.clone()).unwrap();
    r.call("pc", json!({"op":"disconnect","device":"phone"}))
        .unwrap();
    assert!(r.watch("phone", "one")["view"].is_null());
    r.consent();
    assert_eq!(r.watch("phone", "one")["view"]["loading"], true);
    assert_eq!(r.sync("pc")["actions"], json!([]));
    r.call("phone", send.clone()).unwrap();
    r.0.lock()
        .unwrap()
        .db
        .execute("UPDATE connections SET until=unixepoch()", [])
        .unwrap();
    let host = r.sync("pc");
    assert_eq!(host["watchers"], json!([]));
    assert_eq!(host["actions"], json!([]));
    assert_eq!(r.call("phone", send), Err(DENY));
    r.consent();
    r.watch("phone", "one");
    r.grant(0);
    assert_eq!(r.sync("pc")["watchers"], json!([]));
    assert!(r.watch("phone", "one")["revision"].is_null());
}

#[test]
fn expired_and_offline_devices_lose_snapshots_actions_and_consent() {
    let r = Relay::new();
    r.befriend();
    r.grant(2);
    r.consent();
    r.watch("phone", "one");
    r.call(
        "phone",
        json!({"op":"send","device":"pc","pin":"one","action":{"kind":"stop"}}),
    )
    .unwrap();
    r.0.lock().unwrap().live.get_mut("phone").unwrap().seen = now() - 41;
    let host = r.sync("pc");
    assert_eq!(host["watchers"], json!([]));
    assert_eq!(host["actions"], json!([]));
    assert!(r.watch("phone", "one")["view"].is_null());
    r.watch("a", "one");
    r.watch("b", "two");
    r.0.lock()
        .unwrap()
        .db
        .execute("UPDATE devices SET expires=unixepoch() WHERE id='a'", [])
        .unwrap();
    assert_eq!(r.sync("pc")["watchers"], json!([{"id":"b","pin":"two"}]));
    r.0.lock().unwrap().live.get_mut("pc").unwrap().seen = now() - 41;
    assert!(r.watch("b", "two")["revision"].is_null());
    let host = r.sync("pc");
    assert_eq!(host["needsPublish"], true);
    assert_eq!(host["watchers"], json!([]));
    assert!(r.watch("b", "")["view"].is_null());
}

#[tokio::test]
async fn only_changes_wake_polls_and_a_cancelled_poll_cannot_restore_its_pin() {
    let r = Relay::new();
    let (tx, mut rx) = watch::channel(42);
    r.0.signals.lock().unwrap().insert("owner".into(), tx);
    r.watch("a", "one");
    assert!(rx.has_changed().unwrap());
    let cursor = *rx.borrow_and_update();
    r.watch("a", "one");
    assert!(!rx.has_changed().unwrap());
    let mut headers = HeaderMap::new();
    headers.insert(
        "authorization",
        format!("Bearer {}", hash("a")).parse().unwrap(),
    );
    let sync = |pin, cursor| {
        api(
            State(r.0.clone()),
            headers.clone(),
            Json(json!({"op":"sync","device":"pc","pin":pin,"cursor":cursor})),
        )
    };
    let stale = tokio::spawn(sync("one", json!(cursor)));
    tokio::time::timeout(Duration::from_secs(2), async {
        while r.0.signals.lock().unwrap()["owner"].receiver_count() < 2 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let fresh = sync("two", V::Null).await.unwrap();
    assert_eq!(fresh.0["pin"], "two");
    let stale = tokio::time::timeout(Duration::from_secs(2), stale)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stale.unwrap_err().0, StatusCode::CONFLICT);
    assert_eq!(r.sync("pc")["watchers"], json!([{"id":"a","pin":"two"}]));
    rx.borrow_and_update();
    r.sync("a");
    assert!(rx.has_changed().unwrap());
    assert_eq!(r.sync("pc")["watchers"], json!([]));
}

#[test]
fn early_steer_receipt_is_private_idempotent_and_bound_to_one_selection() {
    let r = Relay::new();
    r.watch("a", "one");
    r.watch("b", "one");
    let send = json!({"op":"send","device":"pc","pin":"one","action":{"kind":"message","steer":true,
        "text":"second","turn":"live","thread":"one","messageId":"from-a"}});
    r.call("a", send.clone()).unwrap();
    r.call("a", send.clone()).unwrap();
    let actions = &r.sync("pc")["actions"];
    assert_eq!(actions.as_array().unwrap().len(), 1);
    let packet = &actions[0];
    assert!(packet["receipt"].is_string());
    let confirm = |device: &str, receipt: &V, ok: bool| {
        r.call(
            device,
            json!({"op":"sync","ack":[receipt],"deliveries":[{"receipt":receipt,"accepted":ok}]}),
        )
        .unwrap();
    };
    confirm("pc", &json!("wrong"), true);
    confirm("c", &packet["receipt"], true);
    assert!(r.watch("a", "one").get("delivery").is_none());
    confirm("pc", &packet["receipt"], true);
    confirm("pc", &packet["receipt"], false);
    r.call("a", send.clone()).unwrap();
    assert!(r.sync("pc")["actions"].as_array().unwrap().is_empty());
    let mut conflict = send.clone();
    conflict["action"]["text"] = json!("edited");
    assert!(r.call("a", conflict).is_err());
    assert_eq!(
        r.watch("a", "one")["delivery"],
        json!({"messageAck":{"id":"from-a","accepted":true}})
    );
    assert!(r.watch("b", "one").get("delivery").is_none());
    let mut next = send.clone();
    next["action"]["messageId"] = json!("again");
    r.call("a", next.clone()).unwrap();
    r.call("a", send).unwrap();
    assert_eq!(r.sync("pc")["actions"][0]["action"], next["action"]);
    assert_eq!(r.sync("pc")["actions"].as_array().unwrap().len(), 1);
    assert!(r.watch("a", "two").get("delivery").is_none());
    confirm("pc", &packet["receipt"], true);
    assert!(r.watch("a", "one").get("delivery").is_none());
}
