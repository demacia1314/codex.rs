//! Persistent device enrollment and the HTTPS transport for the iOS PWA.
//! A device name is a display string. The per-installation selector can only
//! deduplicate a password-verified login. It is never an access credential.
use super::*;
use axum::http::{HeaderValue, header};

const COOKIE: &str = "__Host-codex-rs-pocket";

pub(super) fn migrate(db: &Connection) -> Result<()> {
    let tx = db.unchecked_transaction().map_err(sql)?;
    // Record the original sign-in time before removing the legacy TTL. Keep
    // explicitly expired, disabled and operator credentials out of migration.
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS device_profiles(
           device TEXT PRIMARY KEY REFERENCES devices(id) ON DELETE CASCADE,
           linked INTEGER NOT NULL, binding TEXT UNIQUE);
         INSERT OR IGNORE INTO device_profiles(device,linked)
           SELECT id,CASE WHEN expires<9223372036854775807 THEN max(0,expires-2592000) ELSE 0 END
           FROM devices d JOIN users u ON u.name=d.owner
           WHERE u.admin=0 AND u.disabled=0 AND expires>unixepoch();
         UPDATE devices SET expires=9223372036854775807
           WHERE expires>unixepoch() AND expires<9223372036854775807
             AND owner IN (SELECT name FROM users WHERE admin=0 AND disabled=0);",
    )
    .map_err(sql)?;
    tx.commit().map_err(sql)
}

pub(super) fn binding(owner: &str, install: &str) -> String {
    hash(&format!("pocket:{owner}:{install}"))
}

pub(super) fn replace(
    db: &Connection,
    owner: &str,
    selector: Option<&str>,
    previous_token: Option<&str>,
) -> Result<Option<String>> {
    if selector.is_none() && previous_token.is_none() {
        return Ok(None);
    }
    let old: Option<String> = db
        .query_row(
            "SELECT id FROM devices LEFT JOIN device_profiles p ON p.device=id
         WHERE owner=? AND (p.binding=? OR token=?)",
            params![owner, selector, previous_token],
            |r| r.get(0),
        )
        .optional()
        .map_err(sql)?;
    if let Some(id) = old.as_ref() {
        db.execute(
            "DELETE FROM devices WHERE id=? AND owner=?",
            params![id, owner],
        )
        .map_err(sql)?;
        db.execute("DELETE FROM connections WHERE src=?1 OR dst=?1", [id])
            .map_err(sql)?;
    }
    Ok(old)
}

pub(super) fn forget(h: &mut Hub, id: &str) {
    h.live.remove(id);
    for peer in h.live.values_mut() {
        peer.watchers.remove(id);
        peer.pending.retain(|p| p.source != id);
        if peer.watching.as_deref() == Some(id) {
            peer.watching = None;
        }
    }
}

// A confirmation applies only to the listed IDs at the displayed label.
// If even one has reconnected or been renamed, roll back the entire selection.
pub(super) fn revoke_offline(h: &mut Hub, me: &Identity, b: &V) -> Result<()> {
    let label = field(b, "label", 72)?;
    let devices = b["devices"]
        .as_array()
        .filter(|ids| (1..48).contains(&ids.len()))
        .ok_or(BAD)?;
    let tx = h.db.transaction().map_err(sql)?;
    let mut removed = Vec::with_capacity(devices.len());
    let conflict = (StatusCode::CONFLICT, "Check devices again");
    for value in devices {
        let id = value
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 32)
            .ok_or(BAD)?;
        if id == me.id || h.live.get(id).is_some_and(|p| p.seen > now() - 40) {
            return Err(conflict);
        }
        if tx
            .execute(
                "DELETE FROM devices WHERE owner=? AND id=? AND label=? AND expires>unixepoch()",
                params![me.user, id, label],
            )
            .map_err(sql)?
            != 1
        {
            return Err(conflict);
        }
        tx.execute("DELETE FROM connections WHERE src=?1 OR dst=?1", [id])
            .map_err(sql)?;
        audit(&tx, &me.user, "revoke", id)?;
        removed.push(id);
    }
    tx.commit().map_err(sql)?;
    for id in removed {
        forget(h, id);
    }
    Ok(())
}

fn hex64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn cookie_token(headers: &HeaderMap) -> Result<Option<&str>> {
    let mut tokens = headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|h| h.to_str().ok())
        .flat_map(|h| h.split(';'))
        .filter_map(|s| s.trim().split_once('='))
        .filter_map(|(k, v)| (k == COOKIE).then_some(v));
    let token = tokens.next();
    if tokens.next().is_some() || token.is_some_and(|t| !hex64(t)) {
        return Err(AUTH);
    }
    Ok(token)
}

fn reply(token: Option<&str>, data: V) -> Result<(HeaderMap, Json<V>)> {
    let mut headers = HeaderMap::new();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    if let Some(token) = token {
        // Renew browser retention only on sign-in or a cold start. A delayed
        // poll must never set a cookie after sign-out or account replacement.
        let age = if token.is_empty() { 0 } else { 34_560_000 };
        let value = HeaderValue::from_str(&format!(
            "{COOKIE}={token}; Path=/; HttpOnly; Secure; SameSite=Strict; Max-Age={age}"
        ))
        .map_err(|_| DB)?;
        headers.insert(header::SET_COOKIE, value);
    }
    Ok((headers, Json(data)))
}

fn resume(app: &App, headers: &HeaderMap, body: &V, install: &str) -> Result<(HeaderMap, Json<V>)> {
    let cookie = cookie_token(headers)?;
    // Upgrade a live, pre-cookie tab in place. Never replace an existing
    // browser session with an older tab's bearer or exchange an admin token.
    let token = cookie
        .or_else(|| {
            headers
                .get(header::AUTHORIZATION)?
                .to_str()
                .ok()?
                .strip_prefix("Bearer ")
        })
        .ok_or(AUTH)?;
    let mut h = app.lock()?;
    let me = identity(&h.db, token)?;
    if me.admin {
        return Err(AUTH);
    }
    h.limit(format!("resume:{}", me.id), 120)?;
    let tx = h.db.transaction().map_err(sql)?;
    let (label, bound): (String, Option<String>) = tx.query_row(
        "SELECT label,binding FROM devices d LEFT JOIN device_profiles p ON d.id=p.device WHERE d.id=?",
        [&me.id], |r|Ok((r.get(0)?, r.get(1)?)),
    ).map_err(sql)?;
    let mut next = token.to_owned();
    if cookie.is_none() && (body["previous"] != me.id || bound.is_some()) {
        return Err(AUTH);
    }
    // Unbound cookies belong to the one-time legacy handoff. Retire their
    // JS-readable credential in the same transaction as device binding.
    if bound.is_none() {
        next = key();
        tx.execute(
            "UPDATE devices SET token=? WHERE id=?",
            params![hash(&next), me.id],
        )
        .map_err(sql)?;
    }
    let selector = binding(&me.user, install);
    if bound.as_deref() != Some(&selector) {
        // Do not let a stale legacy tab displace another valid installation.
        if tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM device_profiles WHERE binding=?)",
                [&selector],
                |r| r.get::<_, bool>(0),
            )
            .map_err(sql)?
        {
            return Err(AUTH);
        }
        tx.execute(
            "INSERT INTO device_profiles VALUES(?,unixepoch(),?)
                    ON CONFLICT(device) DO UPDATE SET binding=excluded.binding",
            params![me.id, selector],
        )
        .map_err(sql)?;
    }
    tx.commit().map_err(sql)?;
    reply(
        Some(&next),
        json!({"cookie":true,"user":me.user,"id":me.id,"label":label}),
    )
}

// A previous cache-first shell may run for one last visit even after
// installation of the new worker. The old page deliberately used credentials:
// omit. The same-origin worker opts that request into a cookie handoff without
// parsing passwords, uploads, responses or session secrets. A fresh shell
// rotates the old bearer on first restore. Never set a cookie on a long poll.
async fn bridge(app: App, headers: HeaderMap, mut body: V) -> Result<(HeaderMap, Json<V>)> {
    let op = field(&body, "op", 24)?;
    let sign_in = matches!(op, "login" | "register");
    let cookie = cookie_token(&headers)?;
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .filter(|s| hex64(s))
        .map(str::to_owned);
    // If an old tab offers a second sign-in, rotate only the matching
    // device of the password-verified account, never a same-named phone.
    if sign_in && let Some(previous) = cookie.map(str::to_owned) {
        let ip = headers
            .get("x-real-ip")
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        let session = tokio::task::spawn_blocking(move || {
            issue_session(&app, &body, &ip, SessionKind::LegacyPocket(&previous))
        })
        .await
        .map_err(|_| DB)??;
        let token = session["token"].as_str().ok_or(DB)?.to_owned();
        return reply(Some(&token), session);
    }
    let first_sync = op == "sync"
        && token.is_some()
        && match cookie {
            None => true,
            Some(stale) if Some(stale) != token.as_deref() => {
                matches!(identity(&app.lock()?.db, stale), Err(AUTH))
            }
            _ => false,
        };
    let sign_out = op == "logout" && cookie.is_some() && cookie == token.as_deref();
    if first_sync {
        body["cursor"] = V::Null;
    }
    let response = api(State(app), headers, Json(body)).await?;
    let set = if sign_in {
        response.0["token"].as_str()
    } else if first_sync {
        token.as_deref()
    } else if sign_out {
        Some("")
    } else {
        None
    };
    let (h, _) = reply(set, V::Null)?;
    Ok((h, response))
}

pub(super) async fn route(
    State(app): State<App>,
    mut headers: HeaderMap,
    Json(body): Json<V>,
) -> Result<(HeaderMap, Json<V>)> {
    // Native clients still require a bearer. The custom header forces a
    // cross-origin preflight, and this route grants no cross-origin access.
    let Some(marker) = headers.get("x-codex-pocket") else {
        return api(State(app), headers, Json(body))
            .await
            .map(|r| (HeaderMap::new(), r));
    };
    if (marker != "1" && marker != "upgrade")
        || body["web"] != true
        || body["admin"] == true
        || headers
            .get("sec-fetch-site")
            .is_some_and(|s| s != "same-origin")
    {
        return Err(DENY);
    }
    if marker == "upgrade" {
        return bridge(app, headers, body).await;
    }
    let op = field(&body, "op", 24)?;
    if matches!(op, "pocket_resume" | "login" | "register") {
        let install = field(&body, "install", 64)?.to_owned();
        if !hex64(&install) {
            return Err(BAD);
        }
        if op == "pocket_resume" {
            return resume(&app, &headers, &body, &install);
        }
        let ip = headers
            .get("x-real-ip")
            .and_then(|s| s.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        let auth = tokio::task::spawn_blocking(move || {
            issue_session(&app, &body, &ip, SessionKind::Pocket(&install))
        })
        .await
        .map_err(|_| DB)??;
        return reply(
            Some(auth["token"].as_str().ok_or(DB)?),
            json!({
                "cookie":true, "user":auth["user"],"id":auth["id"],"label":auth["label"]
            }),
        );
    }
    if headers.contains_key(header::AUTHORIZATION) {
        return Err(DENY);
    }
    let token = cookie_token(&headers)?.ok_or(AUTH)?;
    {
        let h = app.lock()?;
        let me = identity(&h.db, token)?;
        // A restored tab may share the cookie jar with a different account.
        // Never let its actions run as the new user, including sign-out.
        if me.admin
            || headers.get("x-codex-device").and_then(|h| h.to_str().ok()) != Some(me.id.as_str())
        {
            return Err(AUTH);
        }
    }
    let auth = HeaderValue::from_str(&format!("Bearer {token}")).map_err(|_| AUTH)?;
    headers.insert(header::AUTHORIZATION, auth);
    let logout = op == "logout";
    let response = api(State(app), headers, Json(body)).await?;
    reply(logout.then_some(""), response.0)
}

#[cfg(test)]
mod tests;
