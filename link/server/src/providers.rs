//! Short-lived, same-account mailbox. Provider records never enter snapshots,
//! chat actions, logs or SQLite. Only the two native clients handle the keys.
use super::*;

pub(super) struct Envelope {
    sent: i64,
    source: String,
    receipt: String,
    message: V,
}

fn same_owner(db: &Connection, user: &str, id: &str) -> Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM devices d JOIN users u ON d.owner=u.name
         WHERE d.id=?1 AND d.owner=?2 AND u.disabled=0 AND u.admin=0 AND d.expires>unixepoch())",
        params![id, user],
        |r| r.get(0),
    )
    .map_err(sql)
}

fn online(h: &Hub, user: &str, id: &str) -> Result<bool> {
    Ok(h.live
        .get(id)
        .is_some_and(|l| l.provider_peer && l.seen > now() - 40)
        && same_owner(&h.db, user, id)?)
}

fn hex<'a>(v: &'a V, name: &str, size: usize) -> Result<&'a str> {
    let s = field(v, name, size)?;
    if s.len() != size || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(BAD);
    }
    Ok(s)
}

pub(super) fn relay(h: &mut Hub, me: &Identity, b: &V) -> Result<V> {
    if me.admin {
        return Err(DENY);
    }
    h.limit(format!("providers:{}", me.id), 30)?;
    let dest = field(b, "device", 128)?;
    if dest == me.id || !online(h, &me.user, dest)? {
        return Err(DENY);
    }
    let kind = field(b, "kind", 12)?;
    let id = hex(b, "transfer", 32)?;
    if kind != "suggest" && (b["web"] == true || !online(h, &me.user, &me.id)?) {
        return Err(DENY);
    }
    // Reconstruct a small, fixed envelope. In particular, never relay an
    // arbitrary action or client-supplied user name, source or receipt.
    let mut msg = json!({"kind":kind,"transfer":id});
    match kind {
        "suggest" => {
            // A PWA may propose a peer pair. Both native devices must agree.
            let source = field(b, "peer", 128)?;
            if source == dest || source == me.id || !online(h, &me.user, source)? {
                return Err(DENY);
            }
            msg["peer"] = json!(source);
            msg["replace"] = json!(b["replace"].as_bool().ok_or(BAD)?);
        }
        "request" | "offer" => {
            msg["public"] = json!(hex(b, "public", 64)?);
            msg["replace"] = json!(b["replace"].as_bool().ok_or(BAD)?);
        }
        "sealed" => {
            let payload = field(b, "box", 131_072)?;
            if payload.len() < 24
                || payload.len() % 4 != 0
                || !payload
                    .bytes()
                    .all(|x| x.is_ascii_alphanumeric() || b"+/=".contains(&x))
            {
                return Err(BAD);
            }
            msg["box"] = json!(payload);
        }
        "cancel" | "done" => {}
        _ => return Err(BAD),
    }
    // The next step proves receipt of the previous step even when the
    // normal ack poll was cancelled. Drop ciphertext immediately on finish.
    if matches!(kind, "offer" | "sealed" | "done" | "cancel") {
        h.live
            .get_mut(&me.id)
            .ok_or(DENY)?
            .provider_inbox
            .retain(|item| item.source != dest || item.message["transfer"] != id);
    }
    let inbox = &mut h.live.get_mut(dest).ok_or(DENY)?.provider_inbox;
    if matches!(kind, "done" | "cancel") {
        inbox.retain(|item| item.source != me.id || item.message["transfer"] != id);
    }
    inbox.retain(|item| item.sent > now() - 90);
    if inbox.len() >= 8
        || (kind == "sealed" && inbox.iter().any(|item| item.message["kind"] == "sealed"))
    {
        return Err(BUSY);
    }
    inbox.push_back(Envelope {
        sent: now(),
        source: me.id.clone(),
        receipt: key(),
        message: msg,
    });
    Ok(json!({}))
}

pub(super) fn collect(db: &Connection, me: &Identity, live: &mut Live, b: &V, out: &mut Vec<V>) {
    live.provider_peer = b["providerProtocol"] == 1 && b["web"] != true;
    if !live.provider_peer {
        live.provider_inbox.clear();
        return;
    }
    live.provider_inbox.retain(|item| {
        if item.sent <= now() - 90
            || b["ack"]
                .as_array()
                .is_some_and(|ids| ids.iter().any(|id| *id == item.receipt))
            || !same_owner(db, &me.user, &item.source).unwrap_or(false)
        {
            return false;
        }
        out.push(json!({"provider":item.message,"source":item.source,"receipt":item.receipt}));
        true
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transfers_stay_between_active_native_devices_of_one_owner() {
        let db = Connection::open_in_memory().unwrap();
        init(&db).unwrap();
        let app = App::new(db, invite::Codes::test());
        let mut h = app.lock().unwrap();
        let session = |id: &str, user: &str| Identity {
            id: id.into(),
            user: user.into(),
            admin: false,
        };
        let pc = session("pc", "amy");
        let phone = session("mobile", "amy");
        let ios = session("ios", "amy");
        let other = session("other", "bob");
        let native = json!({"providerProtocol":1});
        for m in [&pc, &phone, &ios, &other] {
            h.db.execute(
                "INSERT OR IGNORE INTO users(name,pass) VALUES(?,'')",
                [&m.user],
            )
            .unwrap();
            h.db.execute(
                "INSERT INTO devices VALUES(?,?,'',?,unixepoch()+600)",
                params![m.id, m.user, m.id],
            )
            .unwrap();
            let mut flags = native.clone();
            flags["web"] = json!(m.id == "ios");
            sync(&mut h, m, &flags).unwrap();
        }
        let req = json!({"kind":"request","device":"pc","public":"e".repeat(64),"replace":true,
            "transfer":"b".repeat(32),"from":"forged","action":{"kind":"stop"}});
        h.db.execute("INSERT INTO grants VALUES('pc','bob',2)", [])
            .unwrap();
        assert!(relay(&mut h, &other, &req).is_err());
        assert!(relay(&mut h, &ios, &req).is_err());
        assert!(relay(&mut h, &pc, &req).is_err());
        assert!(relay(&mut h, &phone, &req).is_ok());
        let delivery = sync(&mut h, &pc, &native).unwrap();
        let packet = &delivery["actions"][0];
        assert_eq!(packet["source"], "mobile");
        assert!(packet["provider"]["action"].is_null() && packet["action"].is_null());
        assert!(
            sync(&mut h, &other, &native).unwrap()["actions"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        assert_eq!(sync(&mut h, &pc, &native).unwrap()["actions"][0], *packet);
        assert_eq!(
            sync(
                &mut h,
                &pc,
                &json!({"providerProtocol":1,"ack":[packet["receipt"]]})
            )
            .unwrap()["actions"],
            json!([])
        );
        let mut proposal = json!({"kind":"suggest","transfer":"c".repeat(32),"device":"pc","peer":"mobile","replace":false,"web":true});
        assert!(relay(&mut h, &ios, &proposal).is_ok());
        proposal["peer"] = json!("other");
        assert!(relay(&mut h, &ios, &proposal).is_err());
        let mut sealed = json!({"kind":"sealed","device":"mobile","transfer":"b".repeat(32),"box":"A".repeat(131076)});
        assert!(relay(&mut h, &pc, &sealed).is_err());
        sealed["box"] = json!("A".repeat(64));
        relay(&mut h, &pc, &sealed).unwrap();
        h.db.execute("DELETE FROM devices WHERE id='pc'", [])
            .unwrap();
        assert_eq!(sync(&mut h, &phone, &native).unwrap()["actions"], json!([]));
    }
}
