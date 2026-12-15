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
