//! Browser-only admin transport. The session secret never enters JS or JSON.
//! Let the browser derive the cookie path from /[prefix/]admin/api, including
//! when a proxy strips a deployment prefix before forwarding the request.
use super::*;
use axum::http::{HeaderValue, header};

const COOKIE: &str = "__Secure-codex-rs-console";

fn session(headers: &HeaderMap) -> Result<&str> {
    let mut tokens = headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|h| h.to_str().ok())
        .flat_map(|h| h.split(';'))
        .filter_map(|s| s.trim().split_once('='))
        .filter_map(|(k, v)| (k == COOKIE).then_some(v));
    let Some(token) = tokens.next() else {
        return Ok("");
    };
    if tokens.next().is_some() || token.len() != 64 || !token.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(AUTH);
    }
    Ok(token)
}

fn cookie(token: &str) -> Result<HeaderValue> {
    // Refresh browser retention on dashboard loads. The server never expires
    // console sessions based on time, and explicit revocation is immediate.
    let age = if token.is_empty() { 0 } else { 34_560_000 };
    HeaderValue::from_str(&format!(
        "{COOKIE}={token}; HttpOnly; Secure; SameSite=Strict; Max-Age={age}"
    ))
    .map_err(|_| DB)
}

fn dispatch(app: &App, b: &V, headers: &HeaderMap) -> Result<(HeaderMap, Json<V>)> {
    let op = field(b, "op", 24)?;
    let token = session(headers).unwrap_or_default();
    let mut reply = HeaderMap::new();
    if op == "login" {
        let ip = headers
            .get("x-real-ip")
            .and_then(|s| s.to_str().ok())
            .unwrap_or_default();
        let session = issue_session(app, b, ip, Some(token))?;
        reply.insert(
            header::SET_COOKIE,
            cookie(session["token"].as_str().ok_or(DB)?)?,
        );
        return Ok((reply, Json(json!({"authenticated":true}))));
    }
    if op == "register" || op == "sync" {
        return Err(DENY);
    }
    if token.is_empty() {
        return Err(AUTH);
    }
    {
        let mut hub = app.lock()?;
        let me = identity(&hub.db, token)?;
        if !me.admin {
            return Err(DENY);
        }
        if op == "logout_all" {
            let tx = hub.db.transaction().map_err(sql)?;
            tx.execute("DELETE FROM devices WHERE owner=?", [&me.user])
                .map_err(sql)?;
            audit(&tx, &me.user, "logout_all", &me.user)?;
            tx.commit().map_err(sql)?;
            reply.insert(header::SET_COOKIE, cookie("")?);
            return Ok((reply, Json(json!({}))));
        }
    }
    let result = call(app, b, token, "")?;
    if op == "logout" || op == "admin" {
        reply.insert(
            header::SET_COOKIE,
            cookie(if op == "admin" { token } else { "" })?,
        );
    }
    Ok((reply, Json(result)))
}

pub(super) async fn api(
    State(app): State<App>,
    headers: HeaderMap,
    Json(body): Json<V>,
) -> Result<(HeaderMap, Json<V>)> {
    // No permissive CORS. A cross-origin form cannot set this custom header.
    if headers.get("x-codex-admin").is_none_or(|v| v != "1")
        || headers
            .get("sec-fetch-site")
            .is_some_and(|v| v != "same-origin")
        || headers.contains_key(header::AUTHORIZATION)
    {
        return Err(DENY);
    }
    tokio::task::spawn_blocking(move || dispatch(&app, &body, &headers))
        .await
        .map_err(|_| DB)?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boot() -> App {
        let db = Connection::open_in_memory().unwrap();
        init(&db).unwrap();
        db.execute(
            "INSERT INTO users(name,pass,admin) VALUES('admin',?,1)",
            [encode("fixture passphrase only").unwrap()],
        )
        .unwrap();
        App::new(db, invite::Codes::test())
    }

    fn auth(app: &App) -> HeaderMap {
        let (headers,Json(body))=dispatch(app,&json!({"op":"login","user":"admin","admin":true,"label":"Console","password":"fixture passphrase only"}),&HeaderMap::new()).unwrap();
        assert_eq!(body, json!({"authenticated":true}));
        let cookie = headers[header::SET_COOKIE].to_str().unwrap();
        for attr in ["HttpOnly", "Secure", "SameSite=Strict", "Max-Age=34560000"] {
            assert!(cookie.contains(attr));
        }
        let mut h = HeaderMap::new();
        h.insert(
            header::COOKIE,
            cookie.split(';').next().unwrap().parse().unwrap(),
        );
        h
    }

    #[test]
    fn browser_session_is_persistent_and_explicitly_revocable() {
        let app = boot();
        let one = auth(&app);
        let two = auth(&app);
        let dash = json!({"op":"admin"});
        let until: i64 = app
            .lock()
            .unwrap()
            .db
            .query_row("SELECT min(expires) FROM devices", [], |r| r.get(0))
            .unwrap();
        assert_eq!(until, i64::MAX);
        assert!(dispatch(&app, &dash, &one).is_ok());
        let (response, _) = dispatch(&app, &json!({"op":"logout"}), &one).unwrap();
        assert!(
            response[header::SET_COOKIE]
                .to_str()
                .unwrap()
                .contains("Max-Age=0")
        );
        assert_eq!(dispatch(&app, &dash, &one).unwrap_err(), AUTH);
        assert!(dispatch(&app, &dash, &two).is_ok());
        let three = auth(&app);
        let _ = dispatch(&app, &json!({"op":"logout_all"}), &two).unwrap();
        for h in [two, three] {
            assert_eq!(dispatch(&app, &dash, &h).unwrap_err(), AUTH);
        }
    }

    #[tokio::test]
    async fn rejects_cross_site_and_ambiguous_cookie_requests() {
        let app = boot();
        let mut h = auth(&app);
        let body = Json(json!({"op":"admin"}));
        assert_eq!(
            api(State(app.clone()), h.clone(), body.clone())
                .await
                .unwrap_err(),
            DENY
        );
        h.insert("x-codex-admin", "1".parse().unwrap());
        h.insert("sec-fetch-site", "cross-site".parse().unwrap());
        assert_eq!(
            api(State(app.clone()), h.clone(), body.clone())
                .await
                .unwrap_err(),
            DENY
        );
        h.insert("sec-fetch-site", "same-origin".parse().unwrap());
        assert!(
            api(State(app.clone()), h.clone(), body.clone())
                .await
                .is_ok()
        );
        h.append(header::COOKIE, h[header::COOKIE].clone());
        assert_eq!(api(State(app), h, body).await.unwrap_err(), AUTH);
    }
}
