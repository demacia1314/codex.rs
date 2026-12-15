use super::*;

fn setup() -> App {
    let db = Connection::open_in_memory().unwrap();
    init(&db).unwrap();
    db.execute(
        "INSERT INTO users(name,pass) VALUES('alex',?1),('morgan',?1)",
        [encode("sample-pass").unwrap()],
    )
    .unwrap();
    App::new(db, invite::Codes::test())
}

fn auth(install: &str) -> V {
    json!({"op":"login","user":"alex","password":"sample-pass","label":"iPhone","install":install,"web":true})
}

fn headers(cookie: &str, device: &str) -> HeaderMap {
    let mut h = HeaderMap::new();
    h.insert("x-codex-pocket", HeaderValue::from_static("1"));
    h.insert("sec-fetch-site", HeaderValue::from_static("same-origin"));
    if !cookie.is_empty() {
        h.insert(header::COOKIE, cookie.parse().unwrap());
    }
    if !device.is_empty() {
        h.insert("x-codex-device", device.parse().unwrap());
    }
    h
}

async fn send(app: &App, h: HeaderMap, body: V) -> Result<(HeaderMap, V)> {
    let (headers, Json(data)) = route(State(app.clone()), h, Json(body)).await?;
    Ok((headers, data))
}

fn issued(h: &HeaderMap) -> &str {
    let value = h[header::SET_COOKIE].to_str().unwrap();
    for flag in [
        "Secure",
        "HttpOnly",
        "Path=/",
        "SameSite=Strict",
        "Max-Age=34560000",
    ] {
        assert!(value.split("; ").any(|p| p == flag));
    }
    assert!(value.starts_with("__Host-codex-rs-pocket="));
    assert!(!value.to_ascii_lowercase().contains("domain="));
    value.split(';').next().unwrap()
}

#[test]
fn migration_is_idempotent_and_only_extends_live_ordinary_devices() {
    let db = Connection::open_in_memory().unwrap();
    init(&db).unwrap();
    db.execute_batch(
        "INSERT INTO users VALUES('alex','',0,0),('operator','',1,0),('off','',0,1);
       INSERT INTO devices VALUES('enabled','alex','iPhone','a',unixepoch()+2500000),
         ('expired','alex','Expired','b',unixepoch()-1),
         ('operator','operator','Console','c',unixepoch()+3600),
         ('disabled','off','Disabled','d',unixepoch()+600);",
    )
    .unwrap();
    let before = now();
    migrate(&db).unwrap();
    migrate(&db).unwrap();
    let values: (i64,i64,i64)=db.query_row(
        "SELECT count(*),min(expires),min(linked) FROM devices JOIN device_profiles ON id=device",
        [],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))
    ).unwrap();
    assert_eq!((values.0, values.1), (1, i64::MAX));
    assert!((values.2 - (before - 92000)).abs() <= 1);
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM devices WHERE expires>unixepoch()+4000",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        1
    );
    assert!(matches!(
        identity(&Connection::open_in_memory().unwrap(), &key()),
        Err(DB)
    ));
}

#[tokio::test]
async fn cookie_survives_cold_starts_and_revokes_cleanly() {
    let app = setup();
    let install = key();
    let (h, me) = send(&app, headers("", ""), auth(&install)).await.unwrap();
    assert_eq!(me["cookie"], true);
    assert!(me.get("token").is_none());
    let c = issued(&h);
    let id = me["id"].as_str().unwrap();
    let resume = json!({"op":"pocket_resume","web":true,"install":install});
    for _ in 0..40 {
        let (reply, again) = send(&app, headers(c, ""), resume.clone()).await.unwrap();
        assert_eq!(issued(&reply), c);
        assert_eq!(again, me);
    }
    let sync = json!({"op":"sync","web":true});
    let (reply, data) = send(&app, headers(c, id), sync.clone()).await.unwrap();
    assert!(!reply.contains_key(header::SET_COOKIE));
    assert_eq!(data["devices"].as_array().unwrap().len(), 1);
    assert_eq!(data["devices"][0]["mobile"], true);
    assert!(data["devices"][0]["linkedAt"].is_i64());
    assert_eq!(
        send(&app, headers("", ""), resume.clone())
            .await
            .unwrap_err(),
        AUTH
    );
    assert_eq!(
        send(&app, headers(c, "stale"), sync.clone())
            .await
            .unwrap_err(),
        AUTH
    );
    assert_eq!(
        send(&app, headers(&format!("{c}; {c}"), id), sync.clone())
            .await
            .unwrap_err(),
        AUTH
    );
    let mut bad = headers(c, id);
    bad.remove("x-codex-pocket");
    assert_eq!(send(&app, bad, sync.clone()).await.unwrap_err(), AUTH);
    for foreign in ["cross-site", "same-site"] {
        let mut bad = headers(c, id);
        bad.insert("sec-fetch-site", foreign.parse().unwrap());
        assert_eq!(send(&app, bad, sync.clone()).await.unwrap_err(), DENY);
    }
    let (out, _) = send(&app, headers(c, id), json!({"op":"logout","web":true}))
        .await
        .unwrap();
    assert!(
        out[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .ends_with("Max-Age=0")
    );
    assert_eq!(send(&app, headers(c, ""), resume).await.unwrap_err(), AUTH);
    assert_eq!(
        app.lock()
            .unwrap()
            .db
            .query_row("SELECT count(*) FROM device_profiles", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[tokio::test]
async fn legacy_upgrade_rotates_bearer_and_reuses_the_original_record() {
    let app = setup();
    let install = key();
    let prior = login(&app, &auth(&install), "test").unwrap();
    let token = prior["token"].as_str().unwrap();
    let query = json!({"op":"pocket_resume","web":true,"install":install,"previous":prior["id"]});
    let mut legacy = headers("", "");
    legacy.insert(
        header::AUTHORIZATION,
        format!("Bearer {token}").parse().unwrap(),
    );
    let (h, me) = send(&app, legacy.clone(), query.clone()).await.unwrap();
    assert_eq!(me["id"], prior["id"]);
    assert!(!issued(&h).contains(token));
    assert!(me.get("token").is_none());
    assert_eq!(send(&app, legacy, query).await.unwrap_err(), AUTH);
    assert_eq!(
        app.lock()
            .unwrap()
            .db
            .query_row("SELECT min(expires) FROM devices", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        i64::MAX
    );
}

#[tokio::test]
async fn verified_relogin_replaces_only_this_install_even_at_capacity() {
    let app = setup();
    let install = key();
    let (h, one) = send(&app, headers("", ""), auth(&install)).await.unwrap();
    let (other, _) = send(&app, headers("", ""), auth(&key())).await.unwrap();
    let a = issued(&h);
    let b = issued(&other);
    let mut bad = auth(&install);
    bad["password"] = json!("wrong-password");
    assert_eq!(
        send(&app, headers("", ""), bad).await.unwrap_err().0,
        StatusCode::FORBIDDEN
    );
    let token = |c: &str| c.split_once('=').unwrap().1.to_owned();
    {
        let hub = app.lock().unwrap();
        assert!(identity(&hub.db, &token(a)).is_ok());
        for n in 2..48 {
            hub.db
                .execute(
                    "INSERT INTO devices VALUES(?,'alex','iPhone',?,?)",
                    params![format!("d{n}"), hash(&key()), i64::MAX],
                )
                .unwrap();
        }
    }
    assert_eq!(
        send(&app, headers("", ""), auth(&key()))
            .await
            .unwrap_err()
            .0,
        StatusCode::CONFLICT
    );
    let (new, two) = send(&app, headers("", ""), auth(&install)).await.unwrap();
    assert_ne!(one["id"], two["id"]);
    assert_eq!(
        send(
            &app,
            headers(issued(&new), one["id"].as_str().unwrap()),
            json!({"op":"logout","web":true})
        )
        .await
        .unwrap_err(),
        AUTH
    );
    let hub = app.lock().unwrap();
    assert!(matches!(identity(&hub.db, &token(a)), Err(AUTH)));
    assert!(identity(&hub.db, &token(b)).is_ok());
    assert!(identity(&hub.db, &token(issued(&new))).is_ok());
    assert_eq!(
        hub.db
            .query_row("SELECT count(*) FROM devices", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        48
    );
}

#[test]
fn bulk_revocation_is_atomic_and_scoped_to_selected_offline_ids() {
    let app = setup();
    let mut hub = app.lock().unwrap();
    let me = Identity {
        id: "me".into(),
        user: "alex".into(),
        admin: false,
    };
    for (id, user, label) in [
        ("me", "alex", "iPhone"),
        ("a", "alex", "iPhone"),
        ("b", "alex", "iPhone"),
        ("c", "alex", "iPhone"),
        ("d", "alex", "PC"),
        ("e", "morgan", "iPhone"),
    ] {
        hub.db
            .execute(
                "INSERT INTO devices VALUES(?,?,?,?,?)",
                params![id, user, label, hash(&key()), i64::MAX],
            )
            .unwrap();
    }
    hub.live.entry("c".into()).or_default().seen = now();
    for blocked in ["me", "c", "d", "e", "a", "missing"] {
        assert!(
            revoke_offline(
                &mut hub,
                &me,
                &json!({"label":"iPhone","devices":["a",blocked]})
            )
            .is_err()
        );
        assert_eq!(
            hub.db
                .query_row("SELECT count(*) FROM devices", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            6
        );
    }
    revoke_offline(
        &mut hub,
        &me,
        &json!({"label":"iPhone","devices":["a","b"]}),
    )
    .unwrap();
    assert_eq!(
        hub.db
            .query_row("SELECT count(*) FROM devices", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        4
    );
}

#[tokio::test]
async fn old_worker_can_handoff_once_without_creating_a_new_device() {
    let app = setup();
    let legacy_headers = |c: &str, token: &str| {
        let mut h = headers(c, "");
        h.insert("x-codex-pocket", HeaderValue::from_static("upgrade"));
        if !token.is_empty() {
            h.insert(
                header::AUTHORIZATION,
                format!("Bearer {token}").parse().unwrap(),
            );
        }
        h
    };
    let mut login_body = auth(&key());
    login_body.as_object_mut().unwrap().remove("install");
    let (h, first) = send(&app, legacy_headers("", ""), login_body.clone())
        .await
        .unwrap();
    let c = issued(&h);
    let mut wrong = login_body.clone();
    wrong["password"] = json!("invalid");
    assert!(send(&app, legacy_headers(c, ""), wrong).await.is_err());
    let mut other = login_body.clone();
    other["user"] = json!("morgan");
    let (_, morgan) = send(&app, legacy_headers(c, ""), other).await.unwrap();
    let (fresh, second) = send(&app, legacy_headers(c, ""), login_body.clone())
        .await
        .unwrap();
    assert_ne!(first["id"], second["id"]);
    let check =
        |device: &V| identity(&app.lock().unwrap().db, device["token"].as_str().unwrap()).is_ok();
    assert!(!check(&first));
    assert!(check(&morgan) && check(&second));
    let old_token = second["token"].as_str().unwrap();
    let (once, _) = send(
        &app,
        legacy_headers("", old_token),
        json!({"op":"sync","web":true}),
    )
    .await
    .unwrap();
    assert_eq!(issued(&once), issued(&fresh));
    let (never, _) = send(
        &app,
        legacy_headers(issued(&once), old_token),
        json!({"op":"sync","web":true}),
    )
    .await
    .unwrap();
    assert!(never.get(header::SET_COOKIE).is_none());
    let (h, restored) = send(
        &app,
        headers(issued(&once), ""),
        json!({"op":"pocket_resume","web":true,"install":key()}),
    )
    .await
    .unwrap();
    assert_eq!(restored["id"], second["id"]);
    assert!(restored.get("token").is_none());
    assert_ne!(issued(&h), issued(&once));
    assert!(!check(&second));
    let total = app
        .lock()
        .unwrap()
        .db
        .query_row("SELECT count(*) FROM devices WHERE owner='alex'", [], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap();
    assert_eq!(total, 1);
    let mut cross = legacy_headers("", "");
    cross.insert("sec-fetch-site", HeaderValue::from_static("cross-site"));
    assert_eq!(send(&app, cross, login_body).await.unwrap_err(), DENY);
}

struct BootKey(ring::signature::EcdsaKeyPair);

impl BootKey {
    fn new() -> Self {
        use ring::{
            rand::SystemRandom,
            signature::{ECDSA_P256_SHA256_FIXED_SIGNING as ALG, EcdsaKeyPair},
        };
        let rng = SystemRandom::new();
        let encoded = EcdsaKeyPair::generate_pkcs8(&ALG, &rng).unwrap();
        Self(EcdsaKeyPair::from_pkcs8(&ALG, encoded.as_ref(), &rng).unwrap())
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|x| format!("{x:02x}")).collect()
    }

    fn login(&self, install: &str) -> V {
        use ring::signature::KeyPair;
        let mut b = auth(install);
        b["startKey"] = json!(Self::hex(self.0.public_key().as_ref()));
        b
    }

    fn prove(&self, request: &V, nonce: &str) -> V {
        let id = request["startDevice"].as_str().unwrap();
        let install = request["install"].as_str().unwrap();
        let purpose = if request["op"] == "pocket_forget" {
            "forget"
        } else {
            "start"
        };
        let msg = format!("codex.rs/pocket/{purpose}/v1\n{id}\n{install}\n{nonce}");
        let signature = self
            .0
            .sign(&ring::rand::SystemRandom::new(), msg.as_bytes())
            .unwrap();
        let mut request = request.clone();
        request["startProof"] = json!(Self::hex(signature.as_ref()));
        request
    }
}

#[tokio::test]
async fn interrupted_first_write_needs_a_fresh_signature_and_rotates_only_this_cookie() {
    let app = setup();
    let install = key();
    let pass = BootKey::new();
    let (first, me) = send(&app, headers("", ""), pass.login(&install))
        .await
        .unwrap();
    let request = json!({"op":"pocket_resume","web":true,"install":install,"startDevice":me["id"]});
    let mut wrong = request.clone();
    wrong["install"] = json!(key());
    assert_eq!(send(&app, headers("", ""), wrong).await.unwrap_err(), AUTH);
    let mut prev = first;
    let mut last_nonce = String::new();
    for _ in 0..3 {
        let (h, b) = send(&app, headers("", ""), request.clone()).await.unwrap();
        assert!(!h.contains_key(header::SET_COOKIE));
        assert_eq!(b.as_object().unwrap().len(), 1);
        let nonce = b["startChallenge"].as_str().unwrap();
        assert!(hex64(nonce));
        assert_ne!(nonce, last_nonce);
        last_nonce = nonce.to_owned();
        let fake = BootKey::new().prove(&request, nonce);
        assert_eq!(send(&app, headers("", ""), fake).await.unwrap_err(), AUTH);
        let proof = pass.prove(&request, nonce);
        let (h, resumed) = send(&app, headers("", ""), proof.clone()).await.unwrap();
        assert_eq!(resumed["id"], me["id"]);
        assert_eq!(resumed["startPending"], true);
        assert!(resumed.get("token").is_none());
        assert_ne!(issued(&h), issued(&prev));
        assert_eq!(send(&app, headers("", ""), proof).await.unwrap_err(), AUTH);
        assert_eq!(
            send(&app, headers(issued(&prev), ""), request.clone())
                .await
                .unwrap_err(),
            AUTH
        );
        prev = h;
    }
    let (h, ok) = send(&app, headers(issued(&prev), ""), request.clone())
        .await
        .unwrap();
    assert_eq!(ok, me);
    assert_eq!(issued(&h), issued(&prev));
    assert_eq!(
        send(&app, headers("", ""), request).await.unwrap_err(),
        AUTH
    );
    let state = app.lock().unwrap();
    assert_eq!(
        state
            .db
            .query_row("SELECT count(*) FROM pocket_start", [], |r| r
                .get::<_, u32>(0))
            .unwrap(),
        0
    );
    assert_eq!(
        state
            .db
            .query_row("SELECT count(*) FROM devices", [], |r| r.get::<_, u32>(0))
            .unwrap(),
        1
    );
}

#[tokio::test]
async fn bootstrap_cannot_resurrect_disabled_expired_replaced_or_logged_out_devices() {
    let app = setup();
    let install = key();
    let pass = BootKey::new();
    let (_, one) = send(&app, headers("", ""), pass.login(&install))
        .await
        .unwrap();
    let mut request =
        json!({"op":"pocket_resume","web":true,"install":install,"startDevice":one["id"]});
    let (_, q) = send(&app, headers("", ""), request.clone()).await.unwrap();
    let signed = pass.prove(&request, q["startChallenge"].as_str().unwrap());
    for statement in [
        "UPDATE users SET disabled=1",
        "UPDATE users SET disabled=0,admin=1",
        "UPDATE users SET admin=0; UPDATE devices SET expires=0",
        "UPDATE devices SET expires=9223372036854775807; UPDATE pocket_start SET issued=unixepoch()-86405",
    ] {
        app.lock().unwrap().db.execute_batch(statement).unwrap();
        assert_eq!(
            send(&app, headers("", ""), signed.clone())
                .await
                .unwrap_err(),
            AUTH
        );
    }
    let (h, two) = send(&app, headers("", ""), pass.login(&install))
        .await
        .unwrap();
    assert_ne!(one["id"], two["id"]);
    assert_eq!(send(&app, headers("", ""), signed).await.unwrap_err(), AUTH);
    request["startDevice"] = two["id"].clone();
    let (_, q) = send(&app, headers("", ""), request.clone()).await.unwrap();
    let signed = pass.prove(&request, q["startChallenge"].as_str().unwrap());
    let mut foreign = headers("", "");
    foreign.insert("sec-fetch-site", HeaderValue::from_static("cross-site"));
    assert_eq!(send(&app, foreign, signed.clone()).await.unwrap_err(), DENY);
    send(
        &app,
        headers(issued(&h), two["id"].as_str().unwrap()),
        json!({"op":"logout","web":true}),
    )
    .await
    .unwrap();
    assert_eq!(send(&app, headers("", ""), signed).await.unwrap_err(), AUTH);
    assert_eq!(
        send(&app, headers("", ""), request).await.unwrap_err(),
        AUTH
    );
}

#[tokio::test]
async fn queued_logout_with_a_lost_cookie_cannot_be_used_for_login() {
    let app = setup();
    let install = key();
    let pass = BootKey::new();
    let (h, me) = send(&app, headers("", ""), pass.login(&install))
        .await
        .unwrap();
    let request = json!({"op":"pocket_forget","web":true,"install":install,"startDevice":me["id"]});
    let (_, c) = send(&app, headers("", ""), request.clone()).await.unwrap();
    let cancel = pass.prove(&request, c["startChallenge"].as_str().unwrap());
    let mut wrong = cancel.clone();
    wrong["op"] = json!("pocket_resume");
    assert_eq!(send(&app, headers("", ""), wrong).await.unwrap_err(), AUTH);
    assert_eq!(
        send(&app, headers(issued(&h), ""), cancel.clone())
            .await
            .unwrap_err(),
        AUTH
    );
    let (resp, result) = send(&app, headers("", ""), cancel.clone()).await.unwrap();
    assert_eq!(result, json!({"signedOut":true}));
    assert!(resp.get(header::SET_COOKIE).is_none());
    assert_eq!(send(&app, headers("", ""), cancel).await.unwrap_err(), AUTH);
    assert_eq!(
        app.lock()
            .unwrap()
            .db
            .query_row("SELECT count(*) FROM devices", [], |r| r.get::<_, u32>(0))
            .unwrap(),
        0
    );
}

#[tokio::test]
async fn same_browser_reload_cannot_extend_the_original_cookie_write_window() {
    let app = setup();
    let install = key();
    let pass = BootKey::new();
    let (h, me) = send(&app, headers("", ""), pass.login(&install))
        .await
        .unwrap();
    let request = json!({"op":"pocket_resume","web":true,"install":install,"startDevice":me["id"],"writing":true});
    let (_, active) = send(&app, headers(issued(&h), ""), request.clone())
        .await
        .unwrap();
    assert_eq!(active["startPending"], true);
    app.lock()
        .unwrap()
        .db
        .execute("UPDATE pocket_start SET issued=unixepoch()-95", [])
        .unwrap();
    let (_, retired) = send(&app, headers(issued(&h), ""), request.clone())
        .await
        .unwrap();
    assert_eq!(retired, me);
    assert_eq!(
        send(&app, headers("", ""), request).await.unwrap_err(),
        AUTH
    );
}

#[tokio::test]
async fn legacy_handoff_allows_initial_write_recovery_but_rejects_later_key_enrollment() {
    let app = setup();
    let install = key();
    let pass = BootKey::new();
    let prior = login(&app, &auth(&install), "first").unwrap();
    let token = prior["token"].as_str().unwrap();
    let mut legacy = headers("", "");
    legacy.insert(
        header::AUTHORIZATION,
        format!("Bearer {token}").parse().unwrap(),
    );
    let request = json!({"op":"pocket_resume","web":true,"install":install,"previous":prior["id"],
        "startKey":pass.login(&install)["startKey"]});
    let (h, me) = send(&app, legacy, request.clone()).await.unwrap();
    assert_eq!(me["id"], prior["id"]);
    assert_eq!(me["startPending"], true);
    assert!(!issued(&h).contains(token));
    let reload =
        json!({"op":"pocket_resume","web":true,"install":install,"startDevice":prior["id"]});
    let (_, c) = send(&app, headers("", ""), reload.clone()).await.unwrap();
    let proof = pass.prove(&reload, c["startChallenge"].as_str().unwrap());
    let (fresh, data) = send(&app, headers("", ""), proof).await.unwrap();
    assert_eq!(data["id"], prior["id"]);
    let (_, next) = send(&app, headers(issued(&fresh), ""), request)
        .await
        .unwrap();
    assert!(next.get("startPending").is_none());
    assert_eq!(send(&app, headers("", ""), reload).await.unwrap_err(), AUTH);
}

#[tokio::test]
async fn invalid_registration_key_does_not_remove_an_existing_device() {
    let app = setup();
    let install = key();
    let (h, me) = send(&app, headers("", ""), auth(&install)).await.unwrap();
    for malformed in [
        json!("0"),
        json!("Ⅷ".repeat(65)),
        json!("00".repeat(65)),
        json!(false),
    ] {
        let mut login = auth(&install);
        login["startKey"] = malformed;
        assert_eq!(send(&app, headers("", ""), login).await.unwrap_err(), BAD);
    }
    let (_, restored) = send(
        &app,
        headers(issued(&h), ""),
        json!({"op":"pocket_resume","web":true,"install":install}),
    )
    .await
    .unwrap();
    assert_eq!(me, restored);
}
