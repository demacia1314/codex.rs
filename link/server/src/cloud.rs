//! Versioned configurations, scoped to the authenticated native device owner.
//! Only revision numbers are sent via the normal long poll.
use super::*;
use ring::aead::{Aad, Nonce};

pub(super) fn init(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS model_settings(
           owner TEXT NOT NULL REFERENCES users(name) ON DELETE CASCADE,
           section TEXT NOT NULL CHECK(section IN ('providers','accounts')),
           revision INTEGER NOT NULL CHECK(revision>0),
           nonce BLOB NOT NULL UNIQUE CHECK(length(nonce)=12),
           sealed BLOB NOT NULL CHECK(length(sealed) BETWEEN 16 AND 491536),
           PRIMARY KEY(owner,section)
         ) WITHOUT ROWID;",
    )
    .map_err(sql)
}

pub(super) fn revisions(db: &Connection, owner: &str) -> Result<V> {
    let mut revs = json!({"providers":0,"accounts":0});
    let mut query = db
        .prepare_cached("SELECT section,revision FROM model_settings WHERE owner=?")
        .map_err(sql)?;
    let mut rows = query.query([owner]).map_err(sql)?;
    while let Some(row) = rows.next().map_err(sql)? {
        let section: String = row.get(0).map_err(sql)?;
        revs[section] = V::from(row.get::<_, u64>(1).map_err(sql)?);
    }
    Ok(revs)
}

fn aad(owner: &str, section: &str, revision: u64) -> String {
    format!("codex-link/model-settings/v1/{owner}/{section}/{revision}")
}

fn read(h: &Hub, owner: &str, section: &str) -> Result<(u64, V)> {
    let row =
        h.db.query_row(
            "SELECT revision,nonce,sealed FROM model_settings WHERE owner=? AND section=?",
            params![owner, section],
            |r| {
                Ok((
                    r.get::<_, u64>(0)?,
                    r.get::<_, Vec<u8>>(1)?,
                    r.get::<_, Vec<u8>>(2)?,
                ))
            },
        )
        .optional()
        .map_err(sql)?;
    let Some((revision, nonce, mut bytes)) = row else {
        return Ok((0, V::Null));
    };
    let plain = h
        .invitations
        .model_key(owner)?
        .open_in_place(
            Nonce::try_assume_unique_for_key(&nonce).map_err(|_| DB)?,
            Aad::from(aad(owner, section, revision).as_bytes()),
            &mut bytes,
        )
        .map_err(|_| DB)?;
    let document = serde_json::from_slice(plain).map_err(|_| DB)?;
    if !model_settings::valid(section, &document) {
        return Err(DB);
    }
    Ok((revision, document))
}

pub(super) fn request(app: &App, h: &mut Hub, me: &Identity, b: &V, op: &str) -> Result<V> {
    // A queued request from a previous login cannot target the replacement
    // account. Sharing, controllers, the web UI and admins never grant access.
    if me.admin || b["web"] == true || b["client"] != me.id || b.get("owner").is_some()
        || b.get("user").is_some() || b.get("device").is_some()
        || h.db.query_row("SELECT EXISTS(SELECT 1 FROM device_profiles WHERE device=? AND binding IS NOT NULL)",
            [&me.id],|row| row.get::<_,bool>(0)).map_err(sql)? {
        return Err(DENY);
    }
    let owner = &me.user;
    let section = field(b, "section", 16)?;
    if !matches!(section, "providers" | "accounts") {
        return Err(BAD);
    }
    let write = op == "configWrite";
    h.limit(
        format!("model-settings:{owner}:{write}"),
        if write { 60 } else { 180 },
    )?;
    let (current, previous) = read(h, owner, section)?;
    if !write {
        return Ok(
            json!({"client":me.id,"section":section,"revision":current,"document":previous}),
        );
    }
    let base = b["base"].as_u64().ok_or(BAD)?;
    let doc = &b["document"];
    let mut sealed = serde_json::to_vec(doc).map_err(|_| BAD)?;
    if sealed.len() > model_settings::LIMIT || !model_settings::valid(section, doc) {
        return Err(BAD);
    }
    // A lost receipt is harmless. An edit based on an old revision cannot
    // overwrite a newer document, even if the writers were both online.
    if doc == &previous {
        return Ok(json!({"client":me.id,"section":section,"revision":current}));
    }
    if current != base {
        return Err((StatusCode::CONFLICT, "Configuration changed"));
    }
    let next = current.checked_add(1).ok_or(DB)?;
    let mut nonce = [0u8; 12];
    OsRng.try_fill_bytes(&mut nonce).map_err(|_| DB)?;
    h.invitations
        .model_key(owner)?
        .seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce),
            Aad::from(aad(owner, section, next).as_bytes()),
            &mut sealed,
        )
        .map_err(|_| DB)?;
    let changed=h.db.execute(
        "INSERT INTO model_settings(owner,section,revision,nonce,sealed) VALUES(?1,?2,?3,?4,?5)
         ON CONFLICT(owner,section) DO UPDATE SET revision=excluded.revision,nonce=excluded.nonce,sealed=excluded.sealed
         WHERE model_settings.revision=?6",
        params![owner,section,next,nonce.as_slice(),sealed,current]
    ).map_err(sql)?;
    if changed != 1 {
        return Err((StatusCode::CONFLICT, "Configuration changed"));
    }
    if let Some(tx) = app.signals.lock().map_err(|_| DB)?.get(owner) {
        tx.send_modify(|seq| *seq = seq.wrapping_add(1));
    }
    Ok(json!({"client":me.id,"section":section,"revision":next}))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn setup() -> App {
        let db = Connection::open_in_memory().unwrap();
        init_database(&db);
        App::new(db, invite::Codes::test())
    }
    fn init_database(db: &Connection) {
        crate::init(db).unwrap();
        db.execute_batch(
            "INSERT INTO users(name,pass,admin) VALUES('alex','',0),('bob','',0),('admin','',1);",
        )
        .unwrap();
        for (id, owner) in [
            ("desk", "alex"),
            ("phone", "alex"),
            ("bob", "bob"),
            ("admin", "admin"),
            ("web", "alex"),
        ] {
            db.execute(
                "INSERT INTO devices VALUES(?,?,?, ?,unixepoch()+600)",
                params![id, owner, id, hash(&token(id))],
            )
            .unwrap();
        }
        db.execute_batch(
            "INSERT INTO device_profiles VALUES('web',unixepoch(),'binding');
            INSERT INTO grants VALUES('desk','bob',2);",
        )
        .unwrap();
    }
    fn token(id: &str) -> String {
        hash(id)
    }
    fn rpc(app: &App, id: &str, b: &V) -> Result<V> {
        call(app, b, &token(id), "fixture")
    }
    fn provider() -> V {
        json!({"version":1,"providers":[{"id":"00000000-0000-4000-8000-000000000001",
            "name":"test","enabled":true,"base":"https://example.org/v1","keys":["fake-cloud-key-only"],
            "weight":1,"chat_api":false,"models":[{"alias":"a","upstream":"a","enabled":true,"preferred":true}]
        }],"strategy":"Priority","pool":true,"model":"a"})
    }
    #[test]
    fn isolated_owner_only_encrypted_and_versioned() {
        let app = setup();
        let request = |id: &str| json!({"op":"configRead","section":"providers","client":id});
        let mut put = json!({"op":"configWrite","section":"providers","client":"desk","base":0,"document":provider()});
        assert_eq!(
            rpc(&app, "phone", &request("phone")).unwrap()["revision"],
            0
        );
        assert_eq!(rpc(&app, "desk", &put).unwrap()["revision"], 1);
        assert_eq!(rpc(&app, "desk", &put).unwrap()["revision"], 1);
        assert_eq!(
            rpc(&app, "phone", &request("phone")).unwrap()["document"],
            provider()
        );
        assert!(rpc(&app, "bob", &request("bob")).unwrap()["document"].is_null());
        assert_eq!(rpc(&app, "bob", &request("desk")), Err(DENY));
        for bad in ["web", "admin"] {
            assert_eq!(rpc(&app, bad, &request(bad)), Err(DENY));
        }
        let mut forged = request("bob");
        forged["owner"] = json!("alex");
        assert_eq!(rpc(&app, "bob", &forged), Err(DENY));
        let sync = rpc(
            &app,
            "phone",
            &json!({"op":"sync","configProtocol":1,"providerProtocol":1}),
        )
        .unwrap();
        assert_eq!(sync["configRevisions"], json!({"accounts":0,"providers":1}));
        assert!(
            !sync.to_string().contains("fake-cloud-key-only")
                && !sync.to_string().contains("providerPeer")
        );
        let old = rpc(
            &app,
            "desk",
            &json!({"op":"providers","kind":"request","device":"phone"}),
        );
        assert_eq!(old.unwrap_err().0, StatusCode::GONE);
        put["document"]["providers"][0]["name"] = json!("new name");
        assert_eq!(rpc(&app, "desk", &put).unwrap_err().0, StatusCode::CONFLICT);
        put["base"] = json!(1);
        assert_eq!(rpc(&app, "desk", &put).unwrap()["revision"], 2);
        {
            let h = app.lock().unwrap();
            let bytes: Vec<u8> =
                h.db.query_row("SELECT sealed FROM model_settings", [], |r| r.get(0))
                    .unwrap();
            assert!(!String::from_utf8_lossy(&bytes).contains("fake-cloud-key-only"));
            h.db.execute("UPDATE model_settings SET owner='bob'", [])
                .unwrap();
            assert_eq!(read(&h, "bob", "providers"), Err(DB));
            h.db.execute("DELETE FROM devices WHERE id='desk'", [])
                .unwrap();
        }
        assert_eq!(rpc(&app, "desk", &request("desk")), Err(AUTH));
    }

    #[test]
    fn account_list_never_accepts_session_fields_or_unknown_documents() {
        let app = setup();
        let row = json!({"id":"12345678-1234-4234-8123-123456789123","kind":"external","label":"My profile"});
        let mut request = json!({"op":"configWrite","section":"accounts","client":"desk","base":0,
            "document":{"version":1,"accounts":[row]}});
        assert_eq!(rpc(&app, "desk", &request).unwrap()["revision"], 1);
        request["base"] = json!(1);
        for bad in ["access_token", "refresh_token", "tokens", "path", "cookie"] {
            let mut wrong = request.clone();
            wrong["document"]["accounts"][0][bad] = json!("test-only");
            assert_eq!(rpc(&app, "desk", &wrong), Err(BAD));
        }
        request["document"]["accounts"] = json!([row, row]);
        assert_eq!(rpc(&app, "desk", &request), Err(BAD));
        request["document"]["accounts"] = json!([]);
        assert_eq!(rpc(&app, "desk", &request).unwrap()["revision"], 2);
        assert_eq!(
            rpc(
                &app,
                "phone",
                &json!({"op":"configRead","client":"phone","section":"accounts"})
            )
            .unwrap()["document"]["accounts"],
            json!([])
        );
    }
}
