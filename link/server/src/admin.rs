//! Operator metadata only. Session tokens, messages, grants' receipts and
//! password digests must never be returned in a dashboard snapshot.
use super::*;

// The browser must never receive a peer's consent receipt. Bind a confirmation
// to the exact request and its state, even when a pair reconnects immediately.
fn connection_revision(request: &str, allowed: bool, until: i64) -> String {
    hash(&format!("admin-confirm-v1/{request}/{allowed}/{until}"))
}

fn registration(db: &Connection) -> Result<bool> {
    db.query_row("SELECT registration FROM policy WHERE id=1", [], |r| {
        r.get(0)
    })
    .map_err(sql)
}
pub(super) fn check_registration(db: &Connection) -> Result<()> {
    if registration(db)? {
        Ok(())
    } else {
        Err((StatusCode::FORBIDDEN, "Registration paused"))
    }
}

pub(super) fn manage(
    h: &mut Hub,
    me: &Identity,
    b: &V,
    op: &str,
    secret: Option<String>,
) -> Result<V> {
    let db = &mut h.db;
    if !me.admin {
        return Err(DENY);
    }
    match op {
        "admin" => {
            let users = list(
                db,
                "SELECT u.name,u.disabled,(SELECT count(*) FROM devices WHERE owner=u.name AND expires>unixepoch()),e.email
                 FROM users u LEFT JOIN user_emails e ON e.owner=u.name
                 WHERE u.admin=0 ORDER BY u.name",
                [],
                |r| {
                    Ok(json!([
                        r.get::<_, String>(0)?,
                        r.get::<_, bool>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, Option<String>>(3)?
                    ]))
                },
            )?;
            // Active codes must always be present for expiry and total counts.
            // Page only the inactive records; never send vault contents here.
            const HISTORY_SIZE: u64 = 100;
            let t = now();
            let archived: u64 = db
                .query_row(
                    "SELECT count(*) FROM invites WHERE used IS NOT NULL OR expires<=?1",
                    [t],
                    |row| row.get(0),
                )
                .map_err(sql)?;
            let page = b
                .get("invitePage")
                .map_or(Ok(0), |v| v.as_u64().ok_or(BAD))?
                .min(archived.saturating_sub(1) / HISTORY_SIZE);
            let invites = list(
                db,
                "SELECT code,expires,used,EXISTS(SELECT 1 FROM invite_vault WHERE id=invites.code)
                 FROM invites
                 WHERE (used IS NULL AND (expires IS NULL OR expires>?1))
                 OR rowid IN (SELECT rowid FROM invites WHERE used IS NOT NULL OR expires<=?1
                              ORDER BY rowid DESC LIMIT ?2 OFFSET ?3)
                 ORDER BY (used IS NULL AND (expires IS NULL OR expires>?1)) DESC, rowid DESC",
                params![t, HISTORY_SIZE, page * HISTORY_SIZE],
                |r| {
                    Ok(json!([
                        r.get::<_, String>(0)?,
                        r.get::<_, Option<i64>>(1)?,
                        r.get::<_, Option<String>>(2)?,
                        r.get::<_, bool>(3)?
                    ]))
                },
            )?;
            let logs = list(
                db,
                "SELECT ts,actor,event,target FROM audit ORDER BY id DESC LIMIT 2000",
                [],
                |r| {
                    Ok(json!([
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?
                    ]))
                },
            )?;
            let devices=list(db,
                "SELECT id,owner,label,expires,(SELECT count(*) FROM grants WHERE device=d.id)
                 FROM devices d JOIN users u ON u.name=d.owner WHERE u.admin=0 AND d.expires>unixepoch()
                 ORDER BY owner,label,id",[],|r|{
                  let id:String=r.get(0)?;
                  let live=h.live.get(&id).filter(|p|p.seen>t-40);
                  Ok(json!({"id":id,"user":r.get::<_,String>(1)?,"label":r.get::<_,String>(2)?,
                     "expires":Some(r.get::<_,i64>(3)?).filter(|&expiry|expiry!=i64::MAX),"grants":r.get::<_,i64>(4)?,"online":live.is_some(),
                     "working":live.is_some_and(|p|p.view["busy"]==true||p.view["working"]==true)}))
                })?;
            let connections = list(
                db,
                "SELECT src,dst,a.owner,b.owner,allowed,until,request FROM connections
                 JOIN devices a ON a.id=src JOIN devices b ON b.id=dst
                 WHERE until>unixepoch() AND a.expires>unixepoch() AND b.expires>unixepoch()
                 ORDER BY until,src,dst",
                [],
                |r| {
                    let allowed = r.get::<_, bool>(4)?;
                    let until = r.get::<_, i64>(5)?;
                    let revision = connection_revision(&r.get::<_, String>(6)?, allowed, until);
                    Ok(json!({
                        "src":r.get::<_,String>(0)?,"dst":r.get::<_,String>(1)?,
                        "from":r.get::<_,String>(2)?,"to":r.get::<_,String>(3)?,
                        "allowed":allowed,"until":until,"revision":revision
                    }))
                },
            )?;
            let stats = json!({"users":users.len(),"disabled":users.iter().filter(|u|u[1]==true).count(),
              "devices":devices.len(),"online":devices.iter().filter(|d|d["online"]==true).count(),
              "working":devices.iter().filter(|d|d["working"]==true).count(),
              "connections":connections.iter().filter(|c|c["allowed"]==true).count(),
              "invites":invites.iter().filter(|i|i[2].is_null() && i[1].as_i64().is_none_or(|v|v>t)).count(),
              "registration":registration(db)?});
            let mail = email::config_summary(db)?;
            return Ok(
                json!({"users":users,"invites":invites,"logs":logs,"now":t,"devices":devices,"connections":connections,"stats":stats,"mail":mail,
                       "inviteHistory":{"page":page,"size":HISTORY_SIZE,"total":archived}}),
            );
        }
        "saveMail" => {
            return email::save_config(h, &me.user, b);
        }
        "setUserEmail" => {
            return email::admin_set_user_email(h, &me.user, b);
        }
        "invite" | "retime" | "cancel" | "copy_invite" | "save_invite" => {
            return h.invitations.manage(db, &me.user, b, op);
        }

        "registration" => {
            let enabled = b["enabled"].as_bool().ok_or(BAD)?;
            let tx = db.transaction().map_err(sql)?;
            tx.execute("UPDATE policy SET registration=? WHERE id=1", [enabled])
                .map_err(sql)?;
            audit(
                &tx,
                &me.user,
                op,
                if enabled { "enabled" } else { "paused" },
            )?;
            tx.commit().map_err(sql)?;
        }
        "adminDisconnect" => {
            let src = field(b, "src", 32)?;
            let dst = field(b, "dst", 32)?;
            let tx = db.transaction().map_err(sql)?;
            // Existing consoles omit revision. Once supplied, it cannot be
            // empty or mismatched, nor can it outlive the original request.
            if b.get("revision").is_some() {
                let expected = field(b, "revision", 64)?;
                let current = tx
                    .query_row(
                        "SELECT request,allowed,until FROM connections
                         WHERE src=? AND dst=? AND until>unixepoch()",
                        params![src, dst],
                        |r| {
                            Ok(connection_revision(
                                &r.get::<_, String>(0)?,
                                r.get(1)?,
                                r.get(2)?,
                            ))
                        },
                    )
                    .optional()
                    .map_err(sql)?;
                if current.as_deref() != Some(expected) {
                    return Err((StatusCode::CONFLICT, "Connection changed"));
                }
            }
            if tx
                .execute(
                    "DELETE FROM connections WHERE src=? AND dst=? AND until>unixepoch()",
                    params![src, dst],
                )
                .map_err(sql)?
                != 1
            {
                return Err(DENY);
            }
            audit(&tx, &me.user, op, &format!("{src} / {dst}"))?;
            tx.commit().map_err(sql)?;
        }
        "adminRevoke" => {
            let id = field(b, "device", 32)?;
            let tx = db.transaction().map_err(sql)?;
            if tx.execute("DELETE FROM devices WHERE id=? AND owner IN (SELECT name FROM users WHERE admin=0)",[id]).map_err(sql)?!=1{return Err(DENY);}
            tx.execute("DELETE FROM connections WHERE src=?1 OR dst=?1", [id])
                .map_err(sql)?;
            audit(&tx, &me.user, op, id)?;
            tx.commit().map_err(sql)?;
            pocket_auth::forget(h, id);
        }
        "disable" | "enable" | "kick" | "resetPassword" => {
            let u = username(b)?;
            let tx = db.transaction().map_err(sql)?;
            tx.query_row("SELECT 1 FROM users WHERE name=? AND admin=0", [&u], |_| {
                Ok(())
            })
            .map_err(|_| DENY)?;
            if op == "resetPassword" {
                tx.execute(
                    "UPDATE users SET pass=? WHERE name=? AND admin=0",
                    params![secret.ok_or(DENY)?, u],
                )
                .map_err(sql)?;
                email::clear_codes(&tx, &u)?;
            } else if op != "kick" {
                tx.execute(
                    "UPDATE users SET disabled=? WHERE name=? AND admin=0",
                    params![op == "disable", u],
                )
                .map_err(sql)?;
                if op == "disable" {
                    email::clear_codes(&tx, &u)?;
                }
            }
            let mut revoked = Vec::new();
            if op != "enable" {
                revoked = list(&tx, "SELECT id FROM devices WHERE owner=?", [&u], |r| {
                    Ok(json!(r.get::<_, String>(0)?))
                })?;
                tx.execute("DELETE FROM connections WHERE src IN (SELECT id FROM devices WHERE owner=?1) OR dst IN (SELECT id FROM devices WHERE owner=?1)",[&u]).map_err(sql)?;
                tx.execute("DELETE FROM devices WHERE owner=?", [&u])
                    .map_err(sql)?;
                tx.execute("DELETE FROM grants WHERE friend=?", [&u])
                    .map_err(sql)?;
            }
            audit(&tx, &me.user, op, &u)?;
            tx.commit().map_err(sql)?;
            for id in revoked.iter().filter_map(V::as_str) {
                pocket_auth::forget(h, id);
            }
        }
        _ => return Err(DENY),
    }
    Ok(json!({}))
}
