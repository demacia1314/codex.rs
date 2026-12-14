use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier, password_hash::SaltString};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode},
    response::Html,
    routing::{get, post},
};
use rand::{RngCore, rngs::OsRng};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value as V, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::sync::{Semaphore, watch};

type Fail = (StatusCode, &'static str);
type Result<T> = std::result::Result<T, Fail>;
const BAD: Fail = (StatusCode::BAD_REQUEST, "Invalid input");
const AUTH: Fail = (StatusCode::UNAUTHORIZED, "Please sign in again");
const DENY: Fail = (StatusCode::FORBIDDEN, "Permission denied");
const BUSY: Fail = (StatusCode::TOO_MANY_REQUESTS, "Slow down and try again");
const DB: Fail = (StatusCode::INTERNAL_SERVER_ERROR, "Storage error");
fn sql(_: rusqlite::Error) -> Fail {
    DB
}
fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}
fn key() -> String {
    let mut x = [0u8; 32];
    OsRng.fill_bytes(&mut x);
    x.iter().map(|b| format!("{b:02x}")).collect()
}
fn hash(t: &str) -> String {
    format!("{:x}", Sha256::digest(t))
}
fn encode(s: &str) -> Result<String> {
    Argon2::default()
        .hash_password(s.as_bytes(), &SaltString::generate(&mut OsRng))
        .map(|h| h.to_string())
        .map_err(|_| DB)
}
fn field<'a>(b: &'a V, name: &str, max: usize) -> Result<&'a str> {
    let s = b[name].as_str().ok_or(BAD)?;
    if s.is_empty() || s.len() > max || s.chars().any(|c| c.is_control()) {
        Err(BAD)
    } else {
        Ok(s)
    }
}
fn username(b: &V) -> Result<String> {
    let u = field(b, "user", 32)?.to_ascii_lowercase();
    if u.len() < 3
        || !u
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
    {
        return Err(BAD);
    }
    Ok(u)
}
fn init(db: &Connection) -> Result<()> {
    db.execute_batch("PRAGMA foreign_keys=ON; PRAGMA journal_mode=WAL; PRAGMA busy_timeout=3000;
 CREATE TABLE IF NOT EXISTS users(name TEXT PRIMARY KEY, pass TEXT NOT NULL, admin INTEGER DEFAULT 0, disabled INTEGER DEFAULT 0);
 CREATE TABLE IF NOT EXISTS invites(code TEXT PRIMARY KEY, expires INTEGER, used TEXT);
 CREATE TABLE IF NOT EXISTS devices(id TEXT PRIMARY KEY, owner TEXT REFERENCES users(name), label TEXT, token TEXT UNIQUE, expires INTEGER);
 CREATE INDEX IF NOT EXISTS by_owner ON devices(owner);
 CREATE TABLE IF NOT EXISTS friends(a TEXT REFERENCES users(name), b TEXT REFERENCES users(name), sender TEXT, accepted INTEGER DEFAULT 0, PRIMARY KEY(a,b));
 CREATE TABLE IF NOT EXISTS grants(device TEXT REFERENCES devices(id) ON DELETE CASCADE, friend TEXT REFERENCES users(name), level INTEGER, PRIMARY KEY(device,friend));
 CREATE TEMP TABLE connections(src TEXT,dst TEXT,allowed INTEGER,until INTEGER,request TEXT NOT NULL, PRIMARY KEY(src,dst));
 CREATE TABLE IF NOT EXISTS audit(id INTEGER PRIMARY KEY, ts INTEGER, actor TEXT, event TEXT, target TEXT);").map_err(sql)
}
#[derive(Default)]
struct Live {
    seen: i64,
    rev: u64,
    view: V,
    pending: VecDeque<Pending>,
}
struct Pending {
    sent: i64,
    source: String,
    action: V,
    receipt: String,
    consent: String,
}
struct Hub {
    db: Connection,
    live: HashMap<String, Live>,
    rate: HashMap<String, (Instant, u32)>,
    seq: u64,
}
#[derive(Clone)]
struct App {
    hub: Arc<Mutex<Hub>>,
    signals: Arc<Mutex<HashMap<String, watch::Sender<u64>>>>,
    slots: Arc<Semaphore>,
    dummy: Arc<String>,
}
impl App {
    fn new(db: Connection) -> Self {
        Self {
            hub: Arc::new(Mutex::new(Hub {
                db,
                live: HashMap::new(),
                rate: HashMap::new(),
                seq: rand::random(),
            })),
            signals: Default::default(),
            slots: Arc::new(Semaphore::new(3)),
            dummy: Arc::new(encode(&key()).unwrap()),
        }
    }
    fn lock(&self) -> Result<std::sync::MutexGuard<'_, Hub>> {
        self.hub.lock().map_err(|_| DB)
    }
    fn wake(&self, db: &Connection, user: &str, other: Option<&str>) -> Result<()> {
        let recipients = list(
            db,
            "SELECT CASE WHEN a=?1 THEN b ELSE a END FROM friends WHERE accepted=1 AND (a=?1 OR b=?1)",
            [user],
            |r| Ok(json!(r.get::<_, String>(0)?)),
        )?;
        let senders = self.signals.lock().map_err(|_| DB)?;
        for name in std::iter::once(user)
            .chain(other)
            .chain(recipients.iter().filter_map(V::as_str))
        {
            if let Some(tx) = senders.get(name) {
                tx.send_modify(|n| *n = n.wrapping_add(1));
            }
        }
        Ok(())
    }
}
struct Identity {
    id: String,
    user: String,
    admin: bool,
}
fn audit(db: &Connection, user: &str, op: &str, target: &str) -> Result<()> {
    db.execute(
        "INSERT INTO audit(ts,actor,event,target) VALUES(unixepoch(),?,?,?)",
        params![user, op, target],
    )
    .map_err(sql)?;
    db.execute("DELETE FROM audit WHERE id <= last_insert_rowid()-2000", [])
        .map_err(sql)?;
    Ok(())
}
fn pair<'a>(a: &'a str, b: &'a str) -> (&'a str, &'a str) {
    if a < b { (a, b) } else { (b, a) }
}
fn identity(db: &Connection, token: &str) -> Result<Identity> {
    if token.len() != 64 {
        return Err(AUTH);
    }
    db.query_row("SELECT d.id,d.owner,u.admin FROM devices d JOIN users u ON d.owner=u.name WHERE token=? AND expires>unixepoch() AND u.disabled=0",[hash(token)],|r|Ok(Identity{id:r.get(0)?, user:r.get(1)?,admin:r.get(2)?})).map_err(|_|AUTH)
}
fn level(db: &Connection, user: &str, id: &str) -> i64 {
    db.query_row("SELECT CASE WHEN owner=?1 THEN 2 ELSE coalesce((SELECT level FROM grants WHERE friend=?1 AND device=?2),0) END FROM devices JOIN users ON owner=name WHERE id=?2 AND expires>unixepoch() AND disabled=0",params![user,id],|r|r.get(0)).unwrap_or(0)
}
impl Hub {
    fn limit(&mut self, k: String, n: u32) -> Result<()> {
        if self.rate.len() > 8192 {
            self.rate.retain(|_, (t, _)| t.elapsed().as_secs() < 60);
            if self.rate.len() > 8192 {
                return Err(BUSY);
            }
        }
        let entry = self.rate.entry(k).or_insert((Instant::now(), 0));
        if entry.0.elapsed().as_secs() >= 60 {
            *entry = (Instant::now(), 0)
        }
        entry.1 += 1;
        if entry.1 > n { Err(BUSY) } else { Ok(()) }
    }
}
fn login(app: &App, b: &V, ip: &str) -> Result<V> {
    let _slot = app.slots.try_acquire().map_err(|_| BUSY)?;
    let user = username(b)?;
    let pass = field(b, "password", 256)?;
    let label = field(b, "label", 72)?;
    let register = b["op"] == "register";
    let known = {
        let mut hub = app.lock()?;
        hub.limit(format!("ip:{ip}"), 20)?;
        hub.limit(format!("auth:{user}"), 9)?;
        hub.db
            .query_row(
                "SELECT pass FROM users WHERE name=? AND disabled=0",
                [&user],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .map_err(sql)?
    };
    let secret = if register {
        if pass.chars().count() < 10 {
            return Err((StatusCode::BAD_REQUEST, "Use at least 10 characters"));
        }
        encode(pass)?
    } else {
        let digest = known.as_deref().unwrap_or(&app.dummy);
        let valid = Argon2::default()
            .verify_password(pass.as_bytes(), &PasswordHash::new(digest).map_err(|_| DB)?)
            .is_ok();
        if !valid || known.is_none() {
            return Err((StatusCode::FORBIDDEN, "Check username and password"));
        }
        digest.to_owned()
    };
    let mut hub = app.lock()?;
    let db = hub.db.transaction().map_err(sql)?;
    if register {
        let code = hash(field(b, "invite", 80)?);
        if db
            .execute(
                "UPDATE invites SET used=? WHERE code=? AND used IS NULL AND expires>unixepoch()",
                params![user, code],
            )
            .map_err(sql)?
            != 1
        {
            return Err((StatusCode::FORBIDDEN, "Invalid or expired invitation"));
        }
        db.execute(
            "INSERT INTO users(name,pass)VALUES(?,?)",
            params![user, secret],
        )
        .map_err(|_| (StatusCode::CONFLICT, "Username unavailable"))?;
    }
    let admin: bool = db
        .query_row(
            "SELECT admin FROM users WHERE name=? AND pass=? AND disabled=0",
            params![user, secret],
            |r| r.get(0),
        )
        .map_err(|_| DENY)?;
    if admin != (b["admin"] == true) {
        return Err(DENY);
    }
    db.execute("DELETE FROM devices WHERE expires<=unixepoch()", [])
        .map_err(sql)?;
    let count: i64 = db
        .query_row("SELECT count(*) FROM devices WHERE owner=?", [&user], |r| {
            r.get(0)
        })
        .map_err(sql)?;
    if count >= 48 {
        return Err((StatusCode::CONFLICT, "Revoke old devices first"));
    }
    let token = key();
    let id = key()[..24].to_string();
    db.execute(
        "INSERT INTO devices VALUES(?,?,?,?,unixepoch()+?)",
        params![
            id,
            user,
            label,
            hash(&token),
            if admin { 3600 } else { 2592000 }
        ],
    )
    .map_err(sql)?;
    audit(
        &db,
        &user,
        if register { "register" } else { "login" },
        label,
    )?;
    db.commit().map_err(sql)?;
    app.wake(&hub.db, &user, None)?;
    Ok(json!({"token":token,"user":user,"id":id,"label":label}))
}
fn list(
    db: &Connection,
    stmt: &str,
    args: impl rusqlite::Params,
    f: impl FnMut(&rusqlite::Row<'_>) -> rusqlite::Result<V>,
) -> Result<Vec<V>> {
    db.prepare(stmt)
        .map_err(sql)?
        .query_map(args, f)
        .map_err(sql)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sql)
}
fn manage(h: &mut Hub, me: &Identity, b: &V, op: &str) -> Result<V> {
    let db = &mut h.db;
    if !me.admin {
        return Err(DENY);
    }
    match op {
        "admin" => {
            let users = list(
                db,
                "SELECT name,disabled,(SELECT count(*) FROM devices WHERE owner=name AND expires>unixepoch()) FROM users WHERE admin=0 ORDER BY name LIMIT 1000",
                [],
                |r| {
                    Ok(json!([
                        r.get::<_, String>(0)?,
                        r.get::<_, bool>(1)?,
                        r.get::<_, i64>(2)?
                    ]))
                },
            )?;
            let invites = list(
                db,
                "SELECT code,expires,used FROM invites ORDER BY rowid DESC LIMIT 100",
                [],
                |r| {
                    Ok(json!([
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, Option<String>>(2)?
                    ]))
                },
            )?;
            let logs = list(
                db,
                "SELECT ts,actor,event,target FROM audit ORDER BY id DESC LIMIT 100",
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
            return Ok(json!({"users":users,"invites":invites,"logs":logs}));
        }
        "invite" => {
            let code = key()[..24].to_string();
            db.execute(
                "INSERT INTO invites VALUES(?,unixepoch()+86400,NULL)",
                [hash(&code)],
            )
            .map_err(sql)?;
            audit(db, &me.user, op, "24h")?;
            return Ok(json!({"code":code}));
        }
        "cancel" => {
            db.execute(
                "DELETE FROM invites WHERE code=? AND used IS NULL",
                [field(b, "code", 64)?],
            )
            .map_err(sql)?;
            audit(db, &me.user, op, "invite")?;
        }
        "disable" | "enable" | "kick" => {
            let u = username(b)?;
            if u == me.user {
                return Err(DENY);
            }
            let tx = db.transaction().map_err(sql)?;
            if op != "kick" {
                tx.execute(
                    "UPDATE users SET disabled=? WHERE name=? AND admin=0",
                    params![op == "disable", u],
                )
                .map_err(sql)?;
            }
            if op != "enable" {
                tx.execute("DELETE FROM devices WHERE owner=?", [&u])
                    .map_err(sql)?;
                tx.execute("DELETE FROM grants WHERE friend=?", [&u])
                    .map_err(sql)?;
            }
            audit(&tx, &me.user, op, &u)?;
            tx.commit().map_err(sql)?;
        }
        _ => return Err(DENY),
    }
    Ok(json!({}))
}

fn mutate(h: &mut Hub, me: &Identity, b: &V, op: &str) -> Result<V> {
    let user = &me.user;
    if op == "logout" || op == "revoke" {
        let target = if op == "logout" {
            &me.id
        } else {
            field(b, "device", 32)?
        };
        if h.db
            .execute(
                "DELETE FROM devices WHERE owner=? AND id=?",
                params![user, target],
            )
            .map_err(sql)?
            == 0
        {
            return Err(DENY);
        }
        h.live.remove(target);
        h.db.execute("DELETE FROM connections WHERE src=?1 OR dst=?1", [target])
            .map_err(sql)?;
        audit(&h.db, user, op, target)?;
    } else if me.admin {
        return manage(h, me, b, op);
    } else if matches!(op, "connect" | "permit" | "disconnect" | "leave") {
        let device = field(b, "device", 32)?;
        let (src, dst) = if matches!(op, "connect" | "leave") {
            (me.id.as_str(), device)
        } else {
            (device, me.id.as_str())
        };
        let owner: String =
            h.db.query_row(
                "SELECT owner FROM devices WHERE id=? AND expires>unixepoch()",
                [src],
                |r| r.get(0),
            )
            .map_err(|_| DENY)?;
        match op {
            "connect" => {
                h.limit(format!("connect:{src}"), 8)?;
                if level(&h.db, &owner, dst) == 0
                    || !h.live.get(dst).is_some_and(|p| p.seen > now() - 40)
                {
                    return Err(DENY);
                }
                h.db.execute(
                    "INSERT OR IGNORE INTO connections VALUES(?,?,0,unixepoch()+90,?)",
                    params![src, dst, key()],
                )
                .map_err(sql)?;
            }
            "permit" => {
                // Never apply an old confirmation to a newer attempt by the same device.
                let request = field(b, "request", 64)?;
                if level(&h.db, &owner, dst) == 0
                    || h.db
                        .execute(
                            "UPDATE connections SET allowed=1,until=unixepoch()+1800
                     WHERE src=? AND dst=? AND request=? AND until>unixepoch() AND allowed=0",
                            params![src, dst, request],
                        )
                        .map_err(sql)?
                        != 1
                {
                    return Err(DENY);
                }
            }
            _ => {
                h.db.execute(
                    "DELETE FROM connections WHERE src=? AND dst=?",
                    params![src, dst],
                )
                .map_err(sql)?;
            }
        }
        audit(&h.db, user, op, device)?;
    } else if matches!(
        op,
        "admin" | "invite" | "cancel" | "disable" | "enable" | "kick"
    ) {
        return Err(DENY);
    } else if op == "publish" {
        if !b["view"].is_object() || b["view"].to_string().len() > 196608 {
            return Err(BAD);
        }
        h.seq = h.seq.wrapping_add(1);
        let live = h.live.entry(me.id.clone()).or_default();
        live.rev = h.seq;
        live.seen = now();
        live.view = b["view"].clone();
    } else if op == "send" {
        let device = field(b, "device", 32)?;
        let consent = connection(&h.db, user, &me.id, device).ok_or(DENY)?;
        if device == me.id || level(&h.db, user, device) != 2 {
            return Err(DENY);
        }
        let action = &b["action"];
        let kind = field(action, "kind", 24)?;
        if !matches!(
            kind,
            "message" | "stop" | "allow" | "deny" | "new" | "open" | "note"
        ) || action.to_string().len() > 20000
        {
            return Err(BAD);
        }
        let peer = h
            .live
            .get_mut(device)
            .filter(|p| p.seen > now() - 40)
            .ok_or((StatusCode::CONFLICT, "Device offline"))?;
        if peer.pending.len() >= 16 {
            return Err(BUSY);
        }
        peer.pending.push_back(Pending {
            sent: now(),
            source: me.id.clone(),
            action: action.clone(),
            receipt: key(),
            consent,
        });
        audit(&h.db, user, kind, device)?;
    } else {
        let other = username(b)?;
        if other == *user {
            return Err(BAD);
        }
        let (a, z) = pair(user, &other);
        let tx = h.db.transaction().map_err(sql)?;
        match op{
 "request"=>{
 if tx.execute("INSERT OR IGNORE INTO friends(a,b,sender) SELECT ?,?,? FROM users WHERE name=? AND disabled=0 AND admin=0",params![a,z,user,other]).map_err(sql)?!=1{return Err((StatusCode::CONFLICT,"Friend request unavailable"))}
 }
 "accept"=>{
 if tx.execute("UPDATE friends SET accepted=1 WHERE a=? AND b=? AND sender=? AND accepted=0",params![a,z,other]).map_err(sql)?!=1{return Err(DENY)}
 }
 "remove"=>{
 tx.execute("DELETE FROM friends WHERE a=? AND b=?",params![a,z]).map_err(sql)?;
 tx.execute("DELETE FROM grants WHERE (friend=?1 AND device IN(SELECT id FROM devices WHERE owner=?2)) OR (friend=?2 AND device IN(SELECT id FROM devices WHERE owner=?1))",params![a,z]).map_err(sql)?;
 }
 "grant"=>{
 let l=b["level"].as_i64().filter(|v|(0..=2).contains(v)).ok_or(BAD)?;
 tx.query_row("SELECT 1 FROM friends WHERE a=? AND b=? AND accepted=1",params![a,z],|_|Ok(())).map_err(|_|DENY)?;
 tx.execute("DELETE FROM grants WHERE device=? AND friend=?",params![me.id,other]).map_err(sql)?;
 if l!=0{tx.execute("INSERT INTO grants VALUES(?,?,?)",params![me.id,other,l]).map_err(sql)?;}
 }
 _=>return Err(BAD)
 }
        if matches!(op, "remove" | "grant") {
            tx.execute("DELETE FROM connections WHERE (src IN(SELECT id FROM devices WHERE owner=?1) AND dst IN(SELECT id FROM devices WHERE owner=?2)) OR (src IN(SELECT id FROM devices WHERE owner=?2) AND dst IN(SELECT id FROM devices WHERE owner=?1))", params![a,z]).map_err(sql)?;
        }
        audit(&tx, user, op, &other)?;
        tx.commit().map_err(sql)?;
    }
    Ok(json!({}))
}
fn connection(db: &Connection, user: &str, src: &str, dst: &str) -> Option<String> {
    db.query_row(
        "SELECT CASE WHEN owner=?2 THEN '' ELSE
           (SELECT request FROM connections WHERE src=?3 AND dst=?1 AND allowed=1 AND until>unixepoch())
         END FROM devices WHERE id=?1",
        params![dst,user,src], |r|r.get(0)
    ).ok()
}
fn sync(h: &mut Hub, me: &Identity, b: &V) -> Result<V> {
    if me.admin {
        return Err(DENY);
    }
    let user = &me.user;
    let t = now();
    let mut actions = Vec::new();
    let live = h.live.entry(me.id.clone()).or_default();
    live.seen = t;
    // Long polls can be cancelled while publishing. Retain each command until
    // the receiver acknowledges it. Check the grant again on every delivery.
    live.pending.retain(|p| {
        if p.sent < t - 20 || b["ack"].as_array().is_some_and(|ids| ids.contains(&json!(p.receipt))) {
            return false;
        }
        let Ok(owner) = h.db.query_row(
            "SELECT owner FROM devices JOIN users ON owner=name WHERE id=? AND expires>unixepoch() AND disabled=0",
            [&p.source], |r| r.get::<_,String>(0)
        ) else { return false };
        if level(&h.db, &owner, &me.id) != 2
            || connection(&h.db, &owner, &p.source, &me.id).as_ref() != Some(&p.consent)
        {
            return false;
        }
        actions.push(json!({"from":owner,"action":p.action,"receipt":p.receipt}));
        true
    });
    // Snapshots are held in memory. A connected client must republish even an
    // unchanged conversation after a relay restart or an idle eviction.
    let needs_publish = live.view.is_null();
    let devices = list(
        &h.db,
        "SELECT id,label,owner,coalesce(level,0) FROM devices LEFT JOIN grants ON device=id AND friend=?1 JOIN users ON owner=name WHERE expires>unixepoch() AND disabled=0 AND (owner=?1 OR level>0) ORDER BY owner,label,id LIMIT 256",
        [user],
        |r| {
            let id = r.get::<_, String>(0)?;
            let u = r.get::<_, String>(2)?;
            let active = h.live.get(&id).filter(|p| p.seen > t - 40);
            let ok = connection(&h.db, user, &me.id, &id).is_some();
            let waiting=h.db.query_row("SELECT 1 FROM connections WHERE src=? AND dst=? AND until>unixepoch() AND allowed=0",params![me.id,id],|_|Ok(())).is_ok();
            Ok(
                json!({"id":id,"label":r.get::<_,String>(1)?,"user":u,"level":if &u==user{2}else{r.get::<_,i64>(3)?},"online":active.is_some(),"connected":ok,"waiting":waiting,"busy":ok&&active.is_some_and(|p|p.view["busy"]==true)}),
            )
        },
    )?;
    let friends = list(
        &h.db,
        "SELECT CASE WHEN a=?1 THEN b ELSE a END AS peer,accepted,sender,coalesce((SELECT level FROM grants WHERE device=?2 AND friend=CASE WHEN a=?1 THEN b ELSE a END),0) FROM friends WHERE a=?1 OR b=?1 ORDER BY peer",
        params![user, me.id],
        |r| {
            Ok(
                json!({"user":r.get::<_,String>(0)?,"accepted":r.get::<_,bool>(1)?,"incoming":r.get::<_,String>(2)?!=*user,"level":r.get::<_,i64>(3)?}),
            )
        },
    )?;
    let target = b["device"].as_str().unwrap_or_default();
    let view = if devices
        .iter()
        .any(|p| p["id"] == target && p["online"] == true && p["connected"] == true)
    {
        h.live.get(target)
    } else {
        None
    };
    let links = list(
        &h.db,
        "SELECT src,owner,label,allowed,level,request FROM connections JOIN devices ON id=src JOIN grants ON device=dst AND friend=owner WHERE dst=? AND until>unixepoch() AND expires>unixepoch() ORDER BY until",
        [&me.id],
        |r| {
            Ok(
                json!({"id":r.get::<_,String>(0)?,"user":r.get::<_,String>(1)?,"label":r.get::<_,String>(2)?,"allowed":r.get::<_,bool>(3)?,"level":r.get::<_,i64>(4)?,"request":r.get::<_,String>(5)?}),
            )
        },
    )?;
    let mut result = json!({"needsPublish":needs_publish,"links":links,"devices":devices,"friends":friends,"actions":actions,"device":target,"revision":view.map(|p|p.rev)});
    if let Some(p) = view
        && b["revision"] != p.rev
    {
        result["view"] = p.view.clone()
    }
    Ok(result)
}
fn call(app: &App, body: &V, token: &str, ip: &str) -> Result<V> {
    let op = field(body, "op", 24)?;
    if matches!(op, "register" | "login") {
        return login(app, body, ip);
    }
    let mut h = app.lock()?;
    let me = identity(&h.db, token)?;
    // An offline device must obtain fresh consent before accessing another account.
    if !me.admin && !h.live.get(&me.id).is_some_and(|p| p.seen > now() - 40) {
        h.db.execute("DELETE FROM connections WHERE src=?1 OR dst=?1", [&me.id])
            .map_err(sql)?;
        h.live.entry(me.id.clone()).or_default().seen = now();
    }
    if op == "connect" {
        h.db.execute("DELETE FROM connections WHERE until<=unixepoch()", [])
            .map_err(sql)?;
    }
    h.limit(format!("session:{}", me.id), 600)?;
    if op == "sync" {
        return sync(&mut h, &me, body);
    }
    if op == "publish" {
        h.limit(format!("publish:{}", me.id), 240)?
    }
    if op == "request" {
        h.limit(format!("friend:{}", me.user), 10)?
    }
    let r = mutate(&mut h, &me, body, op)?;
    if op != "admin" {
        app.wake(&h.db, &me.user, body["user"].as_str())?;
    }
    Ok(r)
}
async fn api(State(app): State<App>, headers: HeaderMap, Json(body): Json<V>) -> Result<Json<V>> {
    let header = |key: &str| {
        headers
            .get(key)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
    };
    let token = header("authorization")
        .strip_prefix("Bearer ")
        .unwrap_or("")
        .to_owned();
    let ip = header("x-real-ip").to_owned();
    let mut cursor = 0;
    if body["op"] == "sync" {
        let mut rx = {
            let h = app.lock()?;
            let me = identity(&h.db, &token)?;
            if me.admin {
                return Err(DENY);
            }
            app.signals
                .lock()
                .map_err(|_| DB)?
                .entry(me.user)
                .or_insert_with(|| watch::channel(rand::random()).0)
                .subscribe()
        };
        if body["cursor"].as_u64() == Some(*rx.borrow_and_update()) {
            let _ = tokio::time::timeout(Duration::from_secs(14), rx.changed()).await;
        }
        cursor = *rx.borrow();
    }
    let mut result = tokio::task::spawn_blocking(move || call(&app, &body, &token, &ip))
        .await
        .map_err(|_| DB)??;
    result["cursor"] = json!(cursor);
    Ok(Json(result))
}
#[tokio::main(worker_threads = 2)]
async fn main() {
    let db = Connection::open("link.sqlite3").unwrap();
    init(&db).unwrap();
    if std::env::args().nth(1).as_deref() == Some("init-admin") {
        let password = std::io::read_to_string(std::io::stdin()).unwrap();
        let password = password.trim();
        assert!(password.len() >= 20);
        db.execute(
            "INSERT INTO users(name,pass,admin) VALUES('admin',?,1)",
            [encode(password).unwrap()],
        )
        .expect("admin already initialized");
        return;
    }
    let app = App::new(db);
    let gc = app.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(25)).await;
            if let Ok(mut h) = gc.lock() {
                h.live.retain(|_, p| p.seen > now() - 45);
                let _ =
                    h.db.execute("DELETE FROM connections WHERE until<=unixepoch()", []);
                if let Ok(mut signals) = gc.signals.lock() {
                    signals.retain(|_, s| s.receiver_count() > 0);
                }
                h.rate.retain(|_, (t, _)| t.elapsed().as_secs() < 60);
            }
        }
    });
    let router = Router::new()
        .route("/api", post(api))
        .route(
            "/admin",
            get(|| async { Html(include_str!("../admin.html")) }),
        )
        .route("/health", get(|| async { "ok" }))
        .layer(DefaultBodyLimit::max(220 * 1024))
        .with_state(app);
    let socket = tokio::net::TcpListener::bind("127.0.0.1:29186")
        .await
        .unwrap();
    axum::serve(socket, router).await.unwrap();
}
#[cfg(test)]
mod tests {
    use super::*;
    fn boot() -> App {
        let db = Connection::open_in_memory().unwrap();
        init(&db).unwrap();
        App::new(db)
    }
    #[test]
    fn scoped_revocable_grants() {
        let app = boot();
        let mut h = app.lock().unwrap();
        let mk = |id: &str, user: &str| Identity {
            id: id.to_owned(),
            user: user.to_owned(),
            admin: false,
        };
        let alice = mk("pc", "alice");
        let bob = mk("phone", "bob");
        let tablet = mk("tab", "alice");
        for m in [&alice, &bob, &tablet] {
            h.db.execute(
                "INSERT OR IGNORE INTO users(name,pass) VALUES(?,'')",
                [&m.user],
            )
            .unwrap();
            h.db.execute(
                "INSERT INTO devices VALUES(?,?,'',?,unixepoch()+60)",
                params![m.id, m.user, m.id],
            )
            .unwrap();
        }
        assert_eq!(
            sync(&mut h, &alice, &json!({})).unwrap()["needsPublish"],
            true
        );
        mutate(
            &mut h,
            &alice,
            &json!({"view":{"title":"private"}}),
            "publish",
        )
        .unwrap();
        assert_eq!(
            sync(&mut h, &alice, &json!({})).unwrap()["needsPublish"],
            false
        );
        let b = json!({"user":"bob","level":2});
        let a = json!({"user":"alice","device":"pc","action":{"kind":"stop"}});
        assert!(mutate(&mut h, &alice, &b, "grant").is_err());
        mutate(&mut h, &alice, &b, "request").unwrap();
        assert!(mutate(&mut h, &alice, &b, "accept").is_err());
        mutate(&mut h, &bob, &a, "accept").unwrap();
        assert!(sync(&mut h, &bob, &a).unwrap()["view"].is_null());
        assert_eq!(
            sync(&mut h, &tablet, &a).unwrap()["view"]["title"],
            "private"
        );
        mutate(&mut h, &alice, &json!({"user":"bob","level":1}), "grant").unwrap();
        let permit = |h: &mut Hub| {
            let request = sync(h, &alice, &b).unwrap()["links"][0]["request"].clone();
            json!({"device":"phone","request":request})
        };
        assert!(sync(&mut h, &bob, &a).unwrap()["view"].is_null());
        mutate(&mut h, &bob, &a, "connect").unwrap();
        assert!(mutate(&mut h, &bob, &a, "permit").is_err());
        assert!(sync(&mut h, &bob, &a).unwrap()["view"].is_null());
        assert_eq!(sync(&mut h, &alice, &b).unwrap()["links"][0]["user"], "bob");
        let phone = permit(&mut h);
        mutate(&mut h, &alice, &phone, "permit").unwrap();
        assert_eq!(sync(&mut h, &bob, &a).unwrap()["view"]["title"], "private");
        assert!(mutate(&mut h, &bob, &a, "send").is_err());
        mutate(&mut h, &alice, &b, "grant").unwrap();
        assert_eq!(level(&h.db, "bob", "tab"), 0);
        assert!(mutate(&mut h, &bob, &a, "send").is_err());
        mutate(&mut h, &bob, &a, "connect").unwrap();
        assert!(mutate(&mut h, &alice, &phone, "permit").is_err());
        let phone = permit(&mut h);
        mutate(&mut h, &alice, &phone, "permit").unwrap();
        mutate(&mut h, &bob, &a, "send").unwrap();
        let first = sync(&mut h, &alice, &b).unwrap()["actions"].clone();
        assert_eq!(first.as_array().unwrap().len(), 1);
        assert_eq!(first, sync(&mut h, &alice, &b).unwrap()["actions"]);
        assert_eq!(
            sync(&mut h, &alice, &json!({"ack":[first[0]["receipt"]]})).unwrap()["actions"],
            json!([])
        );
        mutate(&mut h, &bob, &a, "send").unwrap();
        mutate(&mut h, &alice, &phone, "disconnect").unwrap();
        mutate(&mut h, &bob, &a, "connect").unwrap();
        let phone = permit(&mut h);
        mutate(&mut h, &alice, &phone, "permit").unwrap();
        assert_eq!(sync(&mut h, &alice, &b).unwrap()["actions"], json!([]));
        mutate(&mut h, &bob, &a, "send").unwrap();
        mutate(&mut h, &alice, &b, "remove").unwrap();
        assert_eq!(sync(&mut h, &alice, &b).unwrap()["actions"], json!([]));
        assert!(sync(&mut h, &bob, &a).unwrap()["view"].is_null());
        assert!(mutate(&mut h, &bob, &a, "revoke").is_err());
        assert!(manage(&mut h, &alice, &b, "invite").is_err());
    }
    #[test]
    fn single_use_and_expiry() {
        let app = boot();
        let admin = Identity {
            user: "admin".into(),
            admin: true,
            id: "root".into(),
        };
        let invite =
            manage(&mut app.lock().unwrap(), &admin, &json!({}), "invite").unwrap()["code"].clone();
        let mut b = json!({"op":"register","user":"demo","password":"validpassword","label":"android","invite":invite});
        let token = call(&app, &b, "", "test").unwrap()["token"]
            .as_str()
            .unwrap()
            .to_string();
        b["user"] = json!("other");
        assert!(call(&app, &b, "", "test").is_err());
        let auth = identity(&app.lock().unwrap().db, &token).unwrap();
        assert!(!auth.admin);
        call(&app, &json!({"op":"logout"}), &token, "").unwrap();
        assert!(identity(&app.lock().unwrap().db, &token).is_err());
    }
}
