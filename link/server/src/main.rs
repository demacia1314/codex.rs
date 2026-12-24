mod admin;
mod attachments;
mod cloud;
mod console;
mod email;
#[path = "../../email.rs"]
mod email_check;
mod invite;
#[path = "../../model_settings.rs"]
mod model_settings;
mod monitor;
#[path = "../../password.rs"]
mod password;
mod pocket;
mod pocket_auth;
mod subscriptions;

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
    collections::{BTreeMap, HashMap, VecDeque},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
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
 CREATE TABLE IF NOT EXISTS policy(id INTEGER PRIMARY KEY CHECK(id=1),registration INTEGER NOT NULL);
 INSERT OR IGNORE INTO policy VALUES(1,1);
 CREATE TABLE IF NOT EXISTS users(name TEXT PRIMARY KEY, pass TEXT NOT NULL, admin INTEGER DEFAULT 0, disabled INTEGER DEFAULT 0);
 CREATE TABLE IF NOT EXISTS invites(code TEXT PRIMARY KEY, expires INTEGER, used TEXT);
 CREATE TABLE IF NOT EXISTS devices(id TEXT PRIMARY KEY, owner TEXT REFERENCES users(name), label TEXT, token TEXT UNIQUE, expires INTEGER);
 CREATE INDEX IF NOT EXISTS by_owner ON devices(owner);
 CREATE TABLE IF NOT EXISTS friends(a TEXT REFERENCES users(name), b TEXT REFERENCES users(name), sender TEXT, accepted INTEGER DEFAULT 0, PRIMARY KEY(a,b));
 CREATE TABLE IF NOT EXISTS grants(device TEXT REFERENCES devices(id) ON DELETE CASCADE, friend TEXT REFERENCES users(name), level INTEGER, PRIMARY KEY(device,friend));
 CREATE TEMP TABLE connections(src TEXT,dst TEXT,allowed INTEGER,until INTEGER,request TEXT NOT NULL, PRIMARY KEY(src,dst));
 CREATE TABLE IF NOT EXISTS audit(id INTEGER PRIMARY KEY, ts INTEGER, actor TEXT, event TEXT, target TEXT);").map_err(sql)?;
    pocket_auth::migrate(db)?;
    cloud::init(db)?;
    email::init(db)?;
    invite::init(db)
}
#[derive(Default)]
struct Live {
    seen: i64,
    rev: u64,
    view: V,
    pending: VecDeque<Pending>,
    // Only the owner's controllers may see this desktop's saved folders.
    projects: V,
    // Independent snapshots are never part of the public device view.
    watchers: BTreeMap<String, subscriptions::Viewer>,
    watching: Option<String>,
    poll: u64,
}
struct Pending {
    sent: i64,
    source: String,
    pin: String,
    action: V,
    receipt: String,
    consent: String,
}
struct Hub {
    db: Connection,
    live: HashMap<String, Live>,
    rate: HashMap<String, (Instant, u32)>,
    cooldown: HashMap<String, Instant>,
    seq: u64,
    invitations: invite::Codes,
    files: attachments::Budget,
}
// Counters are independent of the database lock. The timer starts after
// long-poll waiting. No request bodies, account names or addresses are stored.
#[derive(Default)]
struct Traffic {
    requests: AtomicU64,
    errors: AtomicU64,
    inflight: AtomicU64,
    micros: AtomicU64,
}
struct Inflight<'a>(&'a Traffic);
impl Drop for Inflight<'_> {
    fn drop(&mut self) {
        self.0.inflight.fetch_sub(1, Relaxed);
    }
}

impl Traffic {
    fn begin(&self) -> Inflight<'_> {
        self.inflight.fetch_add(1, Relaxed);
        Inflight(self)
    }
    fn snapshot(&self, pending: usize) -> V {
        let requests = self.requests.load(Relaxed);
        let ms =
            (requests > 0).then(|| self.micros.load(Relaxed) as f64 / (1000. * requests as f64));
        json!({"requests":requests, "errors":self.errors.load(Relaxed),
            "inflight":self.inflight.load(Relaxed), "pending":pending, "latencyMs":ms})
    }
}

#[derive(Clone)]
struct App {
    traffic: Arc<Traffic>,
    hub: Arc<Mutex<Hub>>,
    signals: Arc<Mutex<HashMap<String, watch::Sender<u64>>>>,
    slots: Arc<Semaphore>,
    dummy: Arc<String>,
    mailer: email::Mailer,
}
impl App {
    fn new(db: Connection, invitations: invite::Codes) -> Self {
        Self {
            traffic: Default::default(),
            hub: Arc::new(Mutex::new(Hub {
                db,
                live: HashMap::new(),
                rate: HashMap::new(),
                cooldown: HashMap::new(),
                seq: rand::random(),
                invitations,
                files: Default::default(),
            })),
            signals: Default::default(),
            slots: Arc::new(Semaphore::new(3)),
            dummy: Arc::new(encode(&key()).unwrap()),
            mailer: email::Mailer::live(),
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
    // Ordinary streaming updates are visible only to the owner's devices and
    // currently admitted viewers. Presence changes still wake all friends.
    fn wake_viewers(&self, db: &Connection, me: &Identity) -> Result<()> {
        let mut query = db
            .prepare_cached(
                "SELECT DISTINCT d.owner FROM connections c
             JOIN devices d ON d.id=c.src
             JOIN grants g ON g.device=c.dst AND g.friend=d.owner
             WHERE c.dst=?1 AND c.allowed=1 AND c.until>unixepoch()
               AND d.expires>unixepoch() AND g.level>0",
            )
            .map_err(sql)?;
        let names = query
            .query_map([&me.id], |r| r.get::<_, String>(0))
            .map_err(sql)?;
        let senders = self.signals.lock().map_err(|_| DB)?;
        for name in std::iter::once(Ok(me.user.clone())).chain(names) {
            if let Some(tx) = senders.get(&name.map_err(sql)?) {
                tx.send_modify(|n| *n = n.wrapping_add(1));
            }
        }
        Ok(())
    }
    // Selection changes affect only the old and new host. Broadcasting them
    // to every friend would interrupt unrelated long polls on each click.
    fn wake_hosts(&self, db: &Connection, old: Option<&str>, new: Option<&str>) -> Result<()> {
        let owners = list(
            db,
            "SELECT DISTINCT owner FROM devices WHERE id=?1 OR id=?2",
            params![old, new],
            |row| Ok(V::String(row.get(0)?)),
        )?;
        let senders = self.signals.lock().map_err(|_| DB)?;
        for name in owners.iter().filter_map(V::as_str) {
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
    db.query_row("SELECT d.id,d.owner,u.admin FROM devices d JOIN users u ON d.owner=u.name WHERE token=? AND expires>unixepoch() AND u.disabled=0",[hash(token)],|r|Ok(Identity{id:r.get(0)?, user:r.get(1)?,admin:r.get(2)?})).optional().map_err(sql)?.ok_or(AUTH)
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
    issue_session(app, b, ip, SessionKind::Client)
}

#[derive(Clone, Copy)]
enum SessionKind<'a> {
    Client,
    Console(&'a str),
    Pocket(&'a str),
    LegacyPocket(&'a str),
}

fn issue_session(app: &App, b: &V, ip: &str, kind: SessionKind<'_>) -> Result<V> {
    let _slot = app.slots.try_acquire().map_err(|_| BUSY)?;
    let user = username(b)?;
    let pass = field(b, "password", password::MAX_BYTES)?;
    let label = field(b, "label", 72)?;
    let register = b["op"] == "register";
    let mut invite = None;
    let mut email_addr = None;
    let known = {
        let mut hub = app.lock()?;
        hub.limit(format!("ip:{ip}"), 20)?;
        hub.limit(format!("auth:{user}"), 9)?;
        if register {
            admin::check_registration(&hub.db)?;
            if !password::valid(pass) {
                return Err((StatusCode::BAD_REQUEST, "Use at least 6 characters"));
            }
            email_addr = Some(email::parse_required(b)?);
            let code = field(b, "invite", 80)?.trim();
            if code.len() == 4 {
                hub.limit(format!("invite:{ip}"), 5)?;
                hub.limit("invite:global-limit".into(), 30)?;
                hub.invitations.throttle(ip)?;
            }
            invite = Some(hub.invitations.digest(code));
        }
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
    if let Some(code) = invite {
        admin::check_registration(&db)?;
        if db
            .execute(
                "UPDATE invites SET used=? WHERE code=? AND used IS NULL AND (expires IS NULL OR expires>unixepoch())",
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
        if let Some(addr) = email_addr.as_deref() {
            email::bind_initial(&db, &user, addr)?;
        }
    }
    let admin: bool = db
        .query_row(
            "SELECT admin FROM users WHERE name=? AND pass=? AND disabled=0",
            params![user, secret],
            |r| r.get(0),
        )
        .map_err(|_| DENY)?;
    if admin != (b["admin"] == true)
        || (matches!(kind, SessionKind::Console(_)) && !admin)
        || (matches!(kind, SessionKind::Pocket(_) | SessionKind::LegacyPocket(_)) && admin)
    {
        return Err(DENY);
    }
    db.execute("DELETE FROM devices WHERE expires<=unixepoch()", [])
        .map_err(sql)?;
    // Match an installation only after re-verifying this account's password.
    // Do this before the slot check so a full roster can still rotate a key.
    let binding = match kind {
        SessionKind::Pocket(install) => Some(pocket_auth::binding(&user, install)),
        _ => None,
    };
    let previous_token = match kind {
        SessionKind::LegacyPocket(token) => Some(hash(token)),
        _ => None,
    };
    let replaced = pocket_auth::replace(&db, &user, binding.as_deref(), previous_token.as_deref())?;
    if let SessionKind::Console(previous) = kind {
        db.execute(
            "DELETE FROM devices WHERE owner=? AND token=?",
            params![user, hash(previous)],
        )
        .map_err(sql)?;
    }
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
        "INSERT INTO devices VALUES(?,?,?,?,?)",
        params![
            id,
            user,
            label,
            hash(&token),
            // Only operator API tokens have a time-based device deadline.
            if admin && matches!(kind, SessionKind::Client) {
                now() + 3600
            } else {
                i64::MAX
            }
        ],
    )
    .map_err(sql)?;
    if !admin {
        db.execute(
            "INSERT INTO device_profiles(device,linked,binding) VALUES(?,unixepoch(),?)",
            params![id, binding],
        )
        .map_err(sql)?;
        if matches!(kind, SessionKind::Pocket(_)) {
            pocket_auth::enroll(&db, &id, b)?;
        }
    }
    audit(
        &db,
        &user,
        if register { "register" } else { "login" },
        label,
    )?;
    db.commit().map_err(sql)?;
    if let Some(old) = replaced {
        pocket_auth::forget(&mut hub, &old);
        attachments::collect(&mut hub);
    }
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
    admin::manage(h, me, b, op, None)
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
        pocket_auth::forget(h, target);
        h.db.execute("DELETE FROM connections WHERE src=?1 OR dst=?1", [target])
            .map_err(sql)?;
        audit(&h.db, user, op, target)?;
    } else if me.admin {
        return manage(h, me, b, op);
    } else if op == "revoke_offline" {
        pocket_auth::revoke_offline(h, me, b)?;
    } else if op == "setEmail" {
        return email::confirm_bind(h, me, b);
    } else if op == "rename_device" {
        let label = field(b, "label", 72)?.trim();
        if label.is_empty()
            || label
                .chars()
                .any(|c| matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        {
            return Err(BAD);
        }
        let id = field(b, "device", 32)?;
        if h.db
            .execute(
                "UPDATE devices SET label=? WHERE id=? AND owner=? AND expires>unixepoch()",
                params![label, id, user],
            )
            .map_err(sql)?
            != 1
        {
            return Err(DENY);
        }
        audit(&h.db, user, op, id)?;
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
                let expected = if b.get("request").is_some() {
                    Some(field(b, "request", 64)?)
                } else {
                    None
                };
                h.db.execute(
                    "DELETE FROM connections WHERE src=?1 AND dst=?2 AND (?3 IS NULL OR request=?3)",
                    params![src, dst, expected],
                )
                .map_err(sql)?;
            }
        }
        audit(&h.db, user, op, device)?;
    } else if matches!(
        op,
        "admin"
            | "invite"
            | "copy_invite"
            | "save_invite"
            | "retime"
            | "cancel"
            | "disable"
            | "enable"
            | "kick"
            | "adminRevoke"
            | "adminDisconnect"
            | "registration"
            | "resetPassword"
            | "saveMail"
            | "testMail"
            | "setUserEmail"
    ) {
        return Err(DENY);
    } else if op == "publish" {
        subscriptions::publish(h, me, &b["view"])?;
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
            "message"
                | "stop"
                | "allow"
                | "deny"
                | "new"
                | "open"
                | "note"
                | "settings"
                | "fork"
                | "delete"
                | "update"
        ) || action.to_string().len() > 20000
        {
            return Err(BAD);
        }
        let pin = subscriptions::action_pin(h, me, device, b, &consent)?;
        if kind == "update" {
            let cmd = field(action, "command", 16)?;
            if !consent.is_empty()
                || !matches!(cmd, "check" | "install" | "cancel")
                || action.get("attachment").is_some()
                || action.get("preferences").is_some()
                || action.as_object().is_none_or(|m| {
                    m.keys().any(|k| {
                        !matches!(
                            k.as_str(),
                            "kind" | "command" | "scope" | "thread" | "turn" | "approval" | "text"
                        )
                    })
                })
            {
                return Err(if !consent.is_empty() { DENY } else { BAD });
            }
        }
        if kind == "delete" {
            let id = field(action, "targetId", 96)?;
            if !consent.is_empty()
                || pin.is_empty()
                || b["pin"] != pin
                || !id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
                || action.get("attachment").is_some()
                || action.get("preferences").is_some()
                || !h
                    .live
                    .get(device)
                    .and_then(|host| host.watchers.get(&me.id))
                    .is_some_and(|v| v.can_delete(action, id))
            {
                return Err(DENY);
            }
        }
        if kind == "fork" {
            let id = field(action, "forkId", 64)?;
            if pin.is_empty()
                || pin.starts_with("draft-")
                || b["pin"] != pin
                || action["thread"] != pin
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                || action.get("afterTurnId").is_some() && action.get("beforeTurnId").is_some()
                || ["afterTurnId", "beforeTurnId"].iter().any(|&field| {
                    action
                        .get(field)
                        .is_some_and(|t| t.as_str().is_none_or(|s| s.is_empty() || s.len() > 128))
                })
                || action.as_object().is_none_or(|m| {
                    m.keys().any(|k| {
                        !matches!(
                            k.as_str(),
                            "kind"
                                | "scope"
                                | "thread"
                                | "turn"
                                | "afterTurnId"
                                | "beforeTurnId"
                                | "forkId"
                        )
                    })
                })
            {
                return Err(BAD);
            }
        }
        let peer = h
            .live
            .get_mut(device)
            .filter(|p| p.seen > now() - 40)
            .ok_or((StatusCode::CONFLICT, "Device offline"))?;
        if peer.view["mobile"] == true
            && (kind != "note"
                || action.get("attachment").is_some()
                || action["text"]
                    .as_str()
                    .is_none_or(|s| s.trim().is_empty() || s.chars().count() > 1200))
        {
            return Err(BAD);
        }
        if kind == "fork"
            && peer
                .pending
                .iter()
                .any(|p| p.source == me.id && p.action["kind"] == "fork")
        {
            return Err(BUSY);
        }
        let steer = subscriptions::steer_key(action);
        if let Some(key) = &steer
            && let Some(viewer) = peer.watchers.get(&me.id)
            && viewer.replay(key)?
        {
            return Ok(json!({}));
        }
        if peer.pending.len() >= 16 {
            return Err(BUSY);
        }
        attachments::queue(peer, &me.id, b, &pin)?;
        if let Some(key) = steer
            && let Some(viewer) = peer.watchers.get_mut(&me.id)
        {
            viewer.remember(key);
        }
        peer.pending.push_back(Pending {
            sent: now(),
            source: me.id.clone(),
            pin,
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
        if op == "grant" {
            // A grant belongs to this destination device. A change invalidates
            // its incoming consents, never other hosts or the reverse direction.
            tx.execute(
                "DELETE FROM connections WHERE dst=?1 AND src IN
                 (SELECT id FROM devices WHERE owner=?2)",
                params![me.id, other],
            )
            .map_err(sql)?;
        } else if op == "remove" {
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
#[cfg(test)]
fn sync(h: &mut Hub, me: &Identity, b: &V) -> Result<V> {
    synchronize(h, me, b, None)
}
fn synchronize(h: &mut Hub, me: &Identity, b: &V, app: Option<&App>) -> Result<V> {
    if me.admin {
        return Err(DENY);
    }
    let user = &me.user;
    let t = now();
    let pin = subscriptions::pin(b)?;
    let refresh = !pin.is_empty() && b["refresh"] == true;
    let target = b["device"].as_str().unwrap_or_default();
    subscriptions::prune(h, &me.id);
    let mut actions = Vec::new();
    let live = h.live.entry(me.id.clone()).or_default();
    live.seen = t;
    if subscriptions::record_deliveries(live, b)
        && let Some(app) = app
    {
        app.wake_viewers(&h.db, me)?;
    }
    // Long polls can be cancelled while publishing. Retain each command until
    // the receiver acknowledges it. Check the grant again on every delivery.
    live.pending.retain(|p| {
        if p.sent < t - 20 || b["ack"].as_array().is_some_and(|ids| ids.contains(&json!(p.receipt))) {
            return false;
        }
        let Some(owner) = subscriptions::controller(&h.db, &p.source, &me.id, &p.consent)
        else { return false };
        if !subscriptions::still_bound(&live.watchers, p)
            || !attachments::deliver(&mut live.watchers, p) {
            return false;
        }
        subscriptions::expect_steer(&mut live.watchers,p);
        actions.push(json!({"from":owner,"source":p.source,"pin":p.pin,"action":p.action,"receipt":p.receipt}));
        true
    });
    // Snapshots are held in memory. A connected client must republish even an
    // unchanged conversation after a relay restart or an idle eviction.
    let needs_publish = live.view.is_null() || live.watchers.values().any(|s| s.awaiting_publish());
    let watchers = subscriptions::watchers(live);
    let previous = live.watching.clone();
    let devices = list(
        &h.db,
        "SELECT d.id,d.label,d.owner,coalesce(g.level,0),c.allowed,
                 CASE WHEN d.owner=?1 THEN p.linked END,p.binding IS NOT NULL
         FROM devices d JOIN users u ON d.owner=u.name
         LEFT JOIN device_profiles p ON p.device=d.id
         LEFT JOIN grants g ON g.device=d.id AND g.friend=?1
         LEFT JOIN connections c ON c.src=?2 AND c.dst=d.id AND c.until>unixepoch()
         WHERE d.expires>unixepoch() AND u.disabled=0 AND (d.owner=?1 OR g.level>0)
         ORDER BY d.owner,d.label,d.id LIMIT 256",
        params![user, me.id],
        |r| {
            let id = r.get::<_, String>(0)?;
            let u = r.get::<_, String>(2)?;
            let active = h.live.get(&id).filter(|p| p.seen > t - 40);
            let consent: Option<bool> = r.get(4)?;
            let ok = &u == user || consent == Some(true);
            let mobile = active.is_some_and(|p| p.view["mobile"] == true)
                || (&u == user && r.get::<_, bool>(6)?);
            let waiting = consent == Some(false);
            Ok(
                json!({"id":id,"label":r.get::<_,String>(1)?,"user":u,"level":if &u==user{2}else{r.get::<_,i64>(3)?},"online":active.is_some(),"connected":ok,"waiting":waiting,"linkedAt":r.get::<_,Option<i64>>(5)?,"mobile":ok&&mobile,"busy":ok&&active.is_some_and(|p|p.view["busy"]==true||p.view["working"]==true)}),
            )
        },
    )?;
    let visible = devices
        .iter()
        .find(|p| p["id"] == target && p["online"] == true && p["connected"] == true);
    let changed = subscriptions::bind(
        h,
        me,
        target,
        pin,
        visible.is_some_and(|p| p["level"] == 2),
        refresh,
        b["lifetime"]
            .as_str()
            .filter(|s| s.len() == 32 && s.bytes().all(|c| c.is_ascii_hexdigit()))
            .unwrap_or(""),
    );
    if changed && let Some(app) = app {
        app.wake_hosts(
            &h.db,
            previous.as_deref(),
            h.live[&me.id].watching.as_deref(),
        )?;
    }
    // Presence is per accepted friend, independent of device sharing. Never
    // include private device names, counts, tasks or messages in this map.
    let mut presence = HashMap::<String, bool>::new();
    let mut online =
        h.db.prepare_cached(
            "SELECT d.owner,d.id FROM friends f
        JOIN devices d ON d.owner=CASE WHEN f.a=?1 THEN f.b ELSE f.a END
        JOIN users u ON u.name=d.owner
        WHERE (f.a=?1 OR f.b=?1) AND f.accepted=1 AND u.disabled=0 AND d.expires>unixepoch()",
        )
        .map_err(sql)?;
    let mut rows = online.query([user]).map_err(sql)?;
    while let Some(row) = rows.next().map_err(sql)? {
        let id: String = row.get(1).map_err(sql)?;
        if let Some(live) = h.live.get(&id).filter(|s| s.seen > t - 40) {
            let owner: String = row.get(0).map_err(sql)?;
            *presence.entry(owner).or_default() |=
                live.view["busy"] == true || live.view["working"] == true;
        }
    }
    let friends = list(
        &h.db,
        "SELECT CASE WHEN a=?1 THEN b ELSE a END AS peer,accepted,sender,coalesce((SELECT level FROM grants WHERE device=?2 AND friend=CASE WHEN a=?1 THEN b ELSE a END),0) FROM friends WHERE a=?1 OR b=?1 ORDER BY peer",
        params![user, me.id],
        |r| {
            let peer: String = r.get(0)?;
            let state = presence.get(&peer);
            Ok(
                json!({"user":peer,"accepted":r.get::<_,bool>(1)?,"incoming":r.get::<_,String>(2)?!=*user,"level":r.get::<_,i64>(3)?,"online":state.is_some(),"working":state==Some(&true)}),
            )
        },
    )?;
    let view = visible
        .filter(|p| pin.is_empty() || (target != me.id && p["level"] == 2))
        .and_then(|_| h.live.get(target));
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
    let mut result = json!({"needsPublish":needs_publish,"watchers":watchers,"links":links,"devices":devices,"friends":friends,"actions":actions,"device":target,"pin":pin,"revision":view.map(|p|p.rev),"email":email::get(&h.db,user)?});
    if b["configProtocol"] == 1 && b["web"] != true {
        result["configRevisions"] = cloud::revisions(&h.db, &me.user)?;
    }
    if let Some(delivery) = view.and_then(|p| subscriptions::delivery(p, &me.id, pin)) {
        result["delivery"] = delivery;
    }
    if let Some(p) = view
        && let Some(mut snapshot) = subscriptions::snapshot(
            p,
            &me.id,
            pin,
            changed || refresh || pocket::cursor(&b["revision"]) != Some(p.rev),
        )
    {
        if visible.is_some_and(|d| d["user"] == me.user && d["level"] == 2)
            && p.projects["items"].is_array()
            && snapshot.is_object()
        {
            snapshot["projects"] = p.projects["items"].clone();
            if pin.is_empty() {
                snapshot["projectId"] = p.projects["current"].clone();
            }
        }
        result["view"] = snapshot;
    }
    Ok(result)
}
fn call(app: &App, body: &V, token: &str, ip: &str) -> Result<V> {
    dispatch(app, body, token, ip, None)
}
fn dispatch(app: &App, body: &V, token: &str, ip: &str, poll: Option<u64>) -> Result<V> {
    let op = field(body, "op", 24)?;
    if matches!(op, "register" | "login") {
        return login(app, body, ip);
    }
    if op == "resetConfirm" {
        return email::confirm_reset(app, body, ip);
    }
    if op == "metrics" {
        let (pending, viewers, (reserved, capacity)) = {
            let mut h = app.lock()?;
            let me = identity(&h.db, token)?;
            if !me.admin {
                return Err(DENY);
            }
            h.limit(format!("metrics:{}", me.id), 60)?;
            (
                h.live.values().map(|p| p.pending.len()).sum(),
                h.live.values().map(|p| p.watchers.len()).sum::<usize>(),
                h.files.usage(),
            )
        };
        // Read a cached snapshot outside the relay lock. Never enumerate
        // processes in response to a HTTP request or wake device long polls.
        let mut result = monitor::snapshot();
        result["relay"] = app.traffic.snapshot(pending);
        result["relay"]["viewers"] = json!(viewers);
        result["relay"]["attachments"] = json!({"used":reserved,"total":capacity});
        result["version"] = json!(env!("CARGO_PKG_VERSION"));
        return Ok(result);
    }
    // Keep password hashing outside the relay lock. Re-check the session
    // after the hash, in case the administrator logged out during the work.
    let reset = if op == "resetPassword" {
        {
            let mut h = app.lock()?;
            let me = identity(&h.db, token)?;
            if !me.admin {
                return Err(DENY);
            }
            h.limit(format!("reset:{}", me.user), 10)?;
        }
        let pass = field(body, "password", password::MAX_BYTES)?;
        if !password::valid(pass) {
            return Err(BAD);
        }
        let _slot = app.slots.try_acquire().map_err(|_| BUSY)?;
        Some(encode(pass)?)
    } else {
        None
    };
    let mut h = app.lock()?;
    let me = identity(&h.db, token)?;
    if let Some(poll) = poll
        && h.live.get(&me.id).map(|p| p.poll) != Some(poll)
    {
        return Err((StatusCode::CONFLICT, "Superseded sync"));
    }
    // An offline device must obtain fresh consent before accessing another account.
    if !me.admin && !h.live.get(&me.id).is_some_and(|p| p.seen > now() - 40) {
        h.db.execute("DELETE FROM connections WHERE src=?1 OR dst=?1", [&me.id])
            .map_err(sql)?;
        subscriptions::reconnect(&mut h, &me.id);
        app.wake(&h.db, &me.user, None)?;
    }
    if op == "connect" {
        h.db.execute("DELETE FROM connections WHERE until<=unixepoch()", [])
            .map_err(sql)?;
    }
    if matches!(op, "upload" | "download" | "discard") {
        // The binary transfer has a separate request budget. Only sending a
        // message wakes the host, never each individual attachment chunk.
        h.limit(format!("transfer:{}", me.id), 1800)?;
        return attachments::request(&mut h, &me, body, op);
    }
    h.limit(format!("session:{}", me.id), 600)?;
    if op == "sync" {
        return synchronize(&mut h, &me, body, Some(app));
    }
    if op == "providers" {
        return Err((StatusCode::GONE, "Device import retired. Update your app."));
    }
    if matches!(op, "configRead" | "configWrite") {
        return cloud::request(app, &mut h, &me, body, op);
    }
    if op == "publish" {
        h.limit(format!("publish:{}", me.id), 240)?
    }
    if op == "save_invite" && me.admin {
        h.limit(format!("invite-save:{}", me.user), 10)?;
    }
    if op == "request" {
        h.limit(format!("friend:{}", me.user), 10)?
    }
    let mut notify = Vec::new();
    if me.admin {
        for k in ["src", "dst", "device"] {
            if let Some(id) = body[k].as_str()
                && let Some(name) =
                    h.db.query_row("SELECT owner FROM devices WHERE id=?", [id], |r| {
                        r.get::<_, String>(0)
                    })
                    .optional()
                    .map_err(sql)?
            {
                notify.push(name);
            }
        }
    }
    let working = |v: &V| v["busy"] == true || v["working"] == true;
    let stable_publish = op == "publish"
        && h.live.get(&me.id).is_some_and(|s| {
            !s.view.is_null() && s.seen > now() - 40 && working(&s.view) == working(&body["view"])
        });
    let r = if reset.is_some() {
        admin::manage(&mut h, &me, body, op, reset)?
    } else {
        mutate(&mut h, &me, body, op)?
    };
    if matches!(
        op,
        "logout"
            | "revoke"
            | "revoke_offline"
            | "disconnect"
            | "leave"
            | "remove"
            | "grant"
            | "disable"
            | "kick"
            | "adminRevoke"
            | "adminDisconnect"
            | "resetPassword"
    ) {
        attachments::collect(&mut h);
    }
    for owner in notify {
        app.wake(&h.db, &owner, None)?;
    }
    if stable_publish {
        app.wake_viewers(&h.db, &me)?;
    } else if op != "admin" {
        app.wake(&h.db, &me.user, body["user"].as_str())?;
    }
    Ok(r)
}
async fn api(State(app): State<App>, headers: HeaderMap, Json(body): Json<V>) -> Result<Json<V>> {
    let traffic = (body["op"] != "metrics").then(|| app.traffic.clone());
    let _inflight = traffic.as_ref().map(|t| t.begin());
    let mut start = Instant::now();
    let result = request(app, headers, body, &mut start).await;
    if let Some(t) = &traffic {
        t.micros
            .fetch_add(start.elapsed().as_micros() as u64, Relaxed);
        if result.is_err() {
            t.errors.fetch_add(1, Relaxed);
        }
        t.requests.fetch_add(1, Relaxed);
    }
    result
}

async fn request(app: App, headers: HeaderMap, body: V, start: &mut Instant) -> Result<Json<V>> {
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
    let web = body["web"] == true;
    match body["op"].as_str() {
        Some("resetRequest") => {
            *start = Instant::now();
            return Ok(Json(email::request_reset(&app, &body, &ip).await?));
        }
        Some("emailCode") => {
            *start = Instant::now();
            return Ok(Json(email::request_bind_code(&app, &token, &body).await?));
        }
        Some("testMail") => {
            *start = Instant::now();
            return Ok(Json(email::send_test_mail(&app, &token, &body).await?));
        }
        _ => {}
    }
    let mut cursor = 0;
    let mut poll = None;
    if body["op"] == "sync" {
        let mut max_wait = Duration::from_secs(14);
        let mut rx = {
            let mut h = app.lock()?;
            let me = identity(&h.db, &token)?;
            if me.admin {
                return Err(DENY);
            }
            // A cached, pre-cookie page can start polling before the newly
            // downloaded worker takes control. Let it make another request
            // promptly during handoff only. Modern clients keep long polls.
            if web && !headers.contains_key("x-codex-pocket") && h.db.query_row(
                "SELECT EXISTS(SELECT 1 FROM device_profiles WHERE device=? AND binding IS NULL AND linked>unixepoch()-20)",
                [&me.id], |row|row.get::<_,bool>(0),
            ).map_err(sql)? {
                max_wait = Duration::from_millis(750);
            }
            // HTTP cancellation can leave an earlier long poll alive. It
            // must never restore an old pin after the next poll has started.
            let ticket = rand::random();
            h.live.entry(me.id.clone()).or_default().poll = ticket;
            poll = Some(ticket);
            app.signals
                .lock()
                .map_err(|_| DB)?
                .entry(me.user)
                .or_insert_with(|| watch::channel(rand::random()).0)
                .subscribe()
        };
        let refresh = body["refresh"] == true && !subscriptions::pin(&body)?.is_empty();
        if !refresh
            && body.get("deliveries").is_none()
            && pocket::cursor(&body["cursor"]) == Some(*rx.borrow_and_update())
        {
            let _ = tokio::time::timeout(max_wait, rx.changed()).await;
        }
        cursor = *rx.borrow();
    }
    *start = Instant::now();
    let mut result = tokio::task::spawn_blocking(move || dispatch(&app, &body, &token, &ip, poll))
        .await
        .map_err(|_| DB)??;
    // The client returns both tokens verbatim. Sending an integer to
    // JavaScript can round a revision and force a full transcript on every poll.
    if web && let Some(revision) = result["revision"].as_u64() {
        result["revision"] = json!(revision.to_string());
    }
    result["cursor"] = if web {
        json!(cursor.to_string())
    } else {
        json!(cursor)
    };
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
    let app = App::new(db, invite::Codes::open().expect("Cannot load invite.key"));
    monitor::start();
    let gc = app.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(25)).await;
            if let Ok(mut h) = gc.lock() {
                h.live.retain(|_, p| p.seen > now() - 45);
                attachments::collect(&mut h);
                let _ =
                    h.db.execute("DELETE FROM connections WHERE until<=unixepoch()", []);
                email::cleanup(&h.db);
                if let Ok(mut signals) = gc.signals.lock() {
                    signals.retain(|_, s| s.receiver_count() > 0);
                }
                h.rate.retain(|_, (t, _)| t.elapsed().as_secs() < 60);
                h.cooldown.retain(|_, t| t.elapsed().as_secs() < 60);
            }
        }
    });
    let router = Router::new()
        .route("/api", post(pocket_auth::route))
        .route(
            "/app",
            get(|| async { axum::response::Redirect::temporary("app/") }),
        )
        .route("/app/", get(pocket::index))
        .route("/app/{name}", get(pocket::asset))
        .route("/admin/api", post(console::api))
        .route(
            "/admin",
            get(|| async { Html(include_str!("../admin.html")) }),
        )
        .route("/health", get(|| async { "ok" }))
        .layer(DefaultBodyLimit::max(
            subscriptions::MAX_VIEW_BYTES + 8 * 1024,
        ))
        .layer(axum::middleware::map_response(
            |mut response: axum::response::Response| async move {
                response.headers_mut().insert(
                    axum::http::header::CACHE_CONTROL,
                    axum::http::HeaderValue::from_static("no-store"),
                );
                response
            },
        ))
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
        App::new(db, invite::Codes::test())
    }
    #[tokio::test]
    async fn dashboard_reads_do_not_count_as_relay_traffic() {
        let app = boot();
        for op in ["sync", "metrics", "admin"] {
            assert!(
                api(State(app.clone()), HeaderMap::new(), Json(json!({"op":op})))
                    .await
                    .is_err()
            );
        }
        let snapshot = app.traffic.snapshot(3);
        assert_eq!(snapshot["requests"], 2);
        assert_eq!(snapshot["errors"], 2);
        assert_eq!(snapshot["inflight"], 0);
        assert_eq!(snapshot["pending"], 3);
        assert!(snapshot["latencyMs"].is_number());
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
        let change_label = json!({"device":"tab","label":"  Office PC  "});
        assert!(mutate(&mut h, &bob, &change_label, "rename_device").is_err());
        for bad in [" ", "Line\nbreak", "test\u{202e}abc", &"a".repeat(73)] {
            assert!(
                mutate(
                    &mut h,
                    &alice,
                    &json!({"device":"tab","label":bad}),
                    "rename_device"
                )
                .is_err()
            );
        }
        mutate(&mut h, &alice, &change_label, "rename_device").unwrap();
        assert!(
            sync(&mut h, &tablet, &json!({})).unwrap()["devices"]
                .as_array()
                .unwrap()
                .iter()
                .any(|d| d["id"] == "tab" && d["label"] == "Office PC")
        );
        let b = json!({"user":"bob","level":2});
        let a = json!({"user":"alice","device":"pc","action":{"kind":"stop"}});
        assert!(mutate(&mut h, &alice, &b, "grant").is_err());
        mutate(&mut h, &alice, &b, "request").unwrap();
        assert!(mutate(&mut h, &alice, &b, "accept").is_err());
        assert_eq!(
            sync(&mut h, &bob, &a).unwrap()["friends"][0]["online"],
            false
        );
        mutate(&mut h, &bob, &a, "accept").unwrap();
        mutate(
            &mut h,
            &tablet,
            &json!({"view":{"working":true,"title":"private"}}),
            "publish",
        )
        .unwrap();
        let state = sync(&mut h, &bob, &a).unwrap();
        assert_eq!(state["friends"].as_array().unwrap().len(), 1);
        assert_eq!(state["friends"][0]["working"], true);
        assert_eq!(state["friends"][0]["online"], true);
        assert!(!state.to_string().contains("private"));
        assert_eq!(state["devices"].as_array().unwrap().len(), 1);
        h.live.get_mut("tab").unwrap().seen = now() - 60;
        assert_eq!(
            sync(&mut h, &bob, &a).unwrap()["friends"][0]["working"],
            false
        );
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
    fn six_character_registration_and_login_preserve_the_invite_on_failure() {
        let app = boot();
        let admin = Identity {
            user: "admin".into(),
            admin: true,
            id: "root".into(),
        };
        let invite =
            manage(&mut app.lock().unwrap(), &admin, &json!({}), "invite").unwrap()["code"].clone();
        let mut body = json!({"op":"register","user":"sixchar","email":"sixchar@example.com","password":"一二三四五","label":"phone","invite":invite});
        assert_eq!(
            call(&app, &body, "", "test").unwrap_err().0,
            StatusCode::BAD_REQUEST
        );
        body["password"] = json!("123456");
        let registered = call(&app, &body, "", "test").unwrap();
        assert!(registered["token"].is_string());
        body["op"] = json!("login");
        body["invite"] = V::Null;
        body["label"] = json!("desktop");
        let logged_in = call(&app, &body, "", "test").unwrap();
        assert_eq!(registered["user"], logged_in["user"]);
        body["password"] = json!("123455");
        assert_eq!(
            call(&app, &body, "", "test").unwrap_err().0,
            StatusCode::FORBIDDEN
        );
    }

    fn admin_request(app: &App, op: &str, data: V) -> Result<V> {
        let me = Identity {
            user: "admin".into(),
            id: "root".into(),
            admin: true,
        };
        let mut h = app.lock()?;
        manage(&mut h, &me, &data, op)
    }

    #[test]
    fn operator_can_page_old_invites_without_losing_active_codes_or_exposing_secrets() {
        let app = boot();
        let request = |op, data| admin_request(&app, op, data).unwrap();
        let first = request("invite", json!({"neverExpires":true}));
        let active = request("invite", json!({"neverExpires":true}));
        request("cancel", json!({"code":first["id"]}));
        {
            let h = app.lock().unwrap();
            for i in 0..200 {
                h.db.execute(
                    "INSERT INTO invites VALUES(?,?,?)",
                    params![
                        format!("fixture{i}"),
                        if i % 2 == 0 { Some(1) } else { None },
                        (i % 2 != 0).then_some("user")
                    ],
                )
                .unwrap();
            }
        }
        let mut viewed = std::collections::HashSet::new();
        for page in 0..=2 {
            let data = request("admin", json!({"invitePage":page}));
            assert_eq!(
                data["inviteHistory"],
                json!({"page":page,"size":100,"total":201})
            );
            assert_eq!(data["stats"]["invites"], 1);
            assert_eq!(data["invites"][0][0], active["id"]);
            let rows = data["invites"].as_array().unwrap();
            assert!(rows.len() <= 101);
            for row in &rows[1..] {
                assert!(viewed.insert(row[0].clone()));
                assert_eq!(row.as_array().unwrap().len(), 4);
            }
        }
        assert_eq!(viewed.len(), 201);
        let oldest = request("admin", json!({"invitePage":u64::MAX}));
        assert_eq!(oldest["invites"][1], json!([first["id"], 0, null, true]));
        assert_eq!(
            request("copy_invite", json!({"id":oldest["invites"][1][0]}))["code"],
            first["code"]
        );
        assert_eq!(
            admin_request(&app, "admin", json!({"invitePage":-1})),
            Err(BAD)
        );
    }

    #[test]
    fn operator_settings_sessions_and_credentials_are_scoped() {
        let app = boot();
        let root = key();
        {
            let h = app.lock().unwrap();
            h.db.execute(
                "INSERT INTO users(name,pass,admin) VALUES('admin','dummy',1)",
                [],
            )
            .unwrap();
            h.db.execute(
                "INSERT INTO devices VALUES('root','admin','root',?,unixepoch()+3600)",
                [hash(&root)],
            )
            .unwrap();
        }
        let admin = |b| call(&app, &b, &root, "admin");
        let invite = admin(json!({"op":"invite"})).unwrap();
        let mut form = json!({"op":"register","user":"tester","email":"tester@example.com","label":"Tablet","password":"sixsix","invite":invite["code"]});
        admin(json!({"op":"registration","enabled":false})).unwrap();
        assert_eq!(
            call(&app, &form, "", "test").unwrap_err().1,
            "Registration paused"
        );
        assert_eq!(
            admin(json!({"op":"admin"})).unwrap()["stats"]["registration"],
            false
        );
        admin(json!({"op":"registration","enabled":true})).unwrap();
        let me = call(&app, &form, "", "test").unwrap();
        let token = me["token"].as_str().unwrap();
        let user = |b| call(&app, &b, token, "test");
        for op in [
            "registration",
            "metrics",
            "adminRevoke",
            "adminDisconnect",
            "resetPassword",
            "admin",
        ] {
            assert_eq!(
                user(json!({"op":op,"user":"tester","enabled":false,"password":"changed"})),
                Err(DENY)
            );
        }
        user(json!({"op":"publish","view":{"working":true,"title":"private content"}})).unwrap();
        form["op"] = json!("login");
        let other = call(&app, &form, "", "test").unwrap();
        assert_eq!(
            call(&app, &json!({"op":"metrics"}), "", "").unwrap_err(),
            AUTH
        );
        let metrics = admin(json!({"op":"metrics"})).unwrap();
        assert_eq!(metrics["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(metrics["relay"]["inflight"], 0);
        assert_eq!(metrics["relay"]["attachments"]["used"], 0);
        assert_eq!(metrics["relay"]["viewers"], 0);
        assert!(metrics.get("users").is_none());
        assert!(metrics.get("devices").is_none());
        let dashboard = admin(json!({"op":"admin"})).unwrap();
        assert_eq!(dashboard["stats"]["devices"], 2);
        assert_eq!(dashboard["stats"]["working"], 1);
        let dump = dashboard.to_string();
        for private in ["private content", "sixsix", token, &hash(token)] {
            assert!(!dump.contains(private));
        }
        assert!(admin(json!({"op":"adminRevoke","device":"root"})).is_err());
        app.lock()
            .unwrap()
            .db
            .execute(
                "INSERT INTO connections VALUES(?,?,1,unixepoch()+80,'test')",
                params![me["id"].as_str(), other["id"].as_str()],
            )
            .unwrap();
        let disconnect = json!({"op":"adminDisconnect","src":me["id"],"dst":other["id"]});
        assert_eq!(
            admin(json!({"op":"admin"})).unwrap()["stats"]["connections"],
            1
        );
        admin(disconnect.clone()).unwrap();
        assert!(admin(disconnect).is_err());
        admin(json!({"op":"adminRevoke","device":other["id"]})).unwrap();
        assert_eq!(
            call(
                &app,
                &json!({"op":"sync"}),
                other["token"].as_str().unwrap(),
                "test"
            ),
            Err(AUTH)
        );
        user(json!({"op":"sync"})).unwrap();
        for (who, pass) in [("admin", "newpass"), ("tester", "short")] {
            assert!(admin(json!({"op":"resetPassword","user":who,"password":pass})).is_err());
        }
        admin(json!({"op":"resetPassword","user":"tester","password":"newpass"})).unwrap();
        assert_eq!(user(json!({"op":"sync"})), Err(AUTH));
        assert!(call(&app, &form, "", "test").is_err());
        form["password"] = json!("newpass");
        call(&app, &form, "", "test").unwrap();
        assert!(
            !admin(json!({"op":"admin"}))
                .unwrap()
                .to_string()
                .contains("newpass")
        );
    }

    #[test]
    fn short_invite_duration_revocation_and_legacy_codes() {
        let app = boot();
        let start = now();
        let a = admin_request(&app, "invite", json!({})).unwrap();
        assert!((start + 86400..=now() + 86400).contains(&a["expires"].as_i64().unwrap()));
        for invalid in [
            json!({"ttlSeconds":-1}),
            json!({"ttlSeconds":0}),
            json!({"ttlSeconds":null}),
            json!({"ttlSeconds":60,"neverExpires":true}),
            json!({"ttlSeconds":2.5}),
            json!({"ttlSeconds":i64::MAX}),
        ] {
            assert_eq!(admin_request(&app, "invite", invalid).unwrap_err(), BAD);
        }
        let code = a["code"].as_str().unwrap();
        assert_eq!(code.len(), 4);
        assert!(
            code.bytes()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        );
        assert_ne!(a["id"], hash(code));
        let args = json!({"code":a["id"],"neverExpires":true});
        assert_eq!(
            admin_request(&app, "retime", args.clone()).unwrap()["expires"],
            V::Null
        );
        assert_eq!(
            admin_request(&app, "admin", json!({})).unwrap()["invites"][0][1],
            V::Null
        );
        let changed =
            admin_request(&app, "retime", json!({"code":a["id"],"ttlSeconds":300})).unwrap();
        assert!((start + 300..=now() + 300).contains(&changed["expires"].as_i64().unwrap()));
        admin_request(&app, "cancel", args.clone()).unwrap();
        assert!(admin_request(&app, "retime", args).is_err());
        let mut register = json!({"op":"register","user":"winner","email":"winner@example.com","password":"123456","label":"A","invite":code});
        assert_eq!(
            call(&app, &register, "", "a").unwrap_err().0,
            StatusCode::FORBIDDEN
        );
        let expired = admin_request(&app, "invite", json!({"ttlSeconds":60})).unwrap();
        let legacy = "0123456789abcdef01234567";
        {
            let db = &app.lock().unwrap().db;
            db.execute(
                "UPDATE invites SET expires=unixepoch() WHERE code=?",
                [expired["id"].as_str().unwrap()],
            )
            .unwrap();
            db.execute(
                "INSERT INTO invites VALUES(?,unixepoch()+300,NULL)",
                [hash(legacy)],
            )
            .unwrap();
        }
        register["invite"] = expired["code"].clone();
        assert_eq!(
            call(&app, &register, "", "a").unwrap_err().0,
            StatusCode::FORBIDDEN
        );
        register["invite"] = json!(legacy);
        assert!(call(&app, &register, "", "a").is_ok());
    }

    #[test]
    fn forever_is_single_use_even_with_parallel_registrations() {
        let app = boot();
        let a = admin_request(&app, "invite", json!({"neverExpires":true})).unwrap();
        assert_eq!(a["expires"], V::Null);
        let code = a["code"].as_str().unwrap().to_ascii_lowercase();
        let results=["one","two"].map(|user|{
            let app=app.clone();
            let b=json!({"op":"register","user":user,"email":format!("{user}@example.com"),"password":"123456","label":"B","invite":code});
            std::thread::spawn(move||call(&app,&b,"","sim"))
        }).map(|t|t.join().unwrap());
        assert_eq!(results.iter().filter(|v| v.is_ok()).count(), 1);
        assert!(
            results
                .iter()
                .any(|v| matches!(v, Err((StatusCode::FORBIDDEN, _))))
        );
        assert!(admin_request(&app, "retime", json!({"code":a["id"],"ttlSeconds":120})).is_err());
    }

    #[test]
    fn short_codes_are_throttled_across_usernames() {
        let app = boot();
        for n in 0..6 {
            let b = json!({"op":"register","user":format!("acct{n}"),"email":format!("acct{n}@example.com"),"password":"123456","label":"C","invite":"ABCD"});
            assert_eq!(
                call(&app, &b, "", "same").unwrap_err().0,
                if n < 5 {
                    StatusCode::FORBIDDEN
                } else {
                    StatusCode::TOO_MANY_REQUESTS
                }
            );
        }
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
        let mut b = json!({"op":"register","user":"demo","email":"demo@example.com","password":"validpassword","label":"android","invite":invite});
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

    #[test]
    fn remote_update_is_owner_only_and_rejects_unknown_commands() {
        let app = boot();
        let inv1 = admin_request(&app, "invite", json!({})).unwrap()["code"].clone();
        let inv2 = admin_request(&app, "invite", json!({})).unwrap()["code"].clone();
        let pc = call(
            &app,
            &json!({"op":"register","user":"alice","email":"alice@example.com","password":"validpassword","label":"PC","invite":inv1}),
            "",
            "ip1",
        )
        .unwrap();
        let pc_tok = pc["token"].as_str().unwrap().to_string();
        let pc_id = pc["id"].as_str().unwrap().to_string();
        let phone = call(
            &app,
            &json!({"op":"login","user":"alice","password":"validpassword","label":"Phone"}),
            "",
            "ip1",
        )
        .unwrap();
        let phone_tok = phone["token"].as_str().unwrap().to_string();
        let bob = call(
            &app,
            &json!({"op":"register","user":"bob","email":"bob@example.com","password":"validpassword","label":"BobPhone","invite":inv2}),
            "",
            "ip2",
        )
        .unwrap();
        let bob_tok = bob["token"].as_str().unwrap().to_string();

        // Bring PC online and publish a desktop view.
        call(
            &app,
            &json!({"op":"publish","view":{"title":"Desk","independent":true,"threads":[]}}),
            &pc_tok,
            "ip1",
        )
        .unwrap();
        // Owner can send valid remote update commands.
        call(&app, &json!({"op":"sync","watch":pc_id}), &phone_tok, "ip1").unwrap();
        call(
            &app,
            &json!({"op":"send","device":pc_id,"pin":"","action":{"kind":"update","command":"check"}}),
            &phone_tok,
            "ip1",
        )
        .unwrap();
        call(
            &app,
            &json!({"op":"send","device":pc_id,"pin":"","action":{"kind":"update","command":"install"}}),
            &phone_tok,
            "ip1",
        )
        .unwrap();
        // Unknown command is rejected.
        assert_eq!(
            call(
                &app,
                &json!({"op":"send","device":pc_id,"pin":"","action":{"kind":"update","command":"exec"}}),
                &phone_tok,
                "ip1",
            )
            .unwrap_err()
            .0,
            StatusCode::BAD_REQUEST
        );
        // Friend cannot trigger remote update even with level-2 chat consent.
        call(
            &app,
            &json!({"op":"request","user":"alice"}),
            &bob_tok,
            "ip2",
        )
        .unwrap();
        call(&app, &json!({"op":"accept","user":"bob"}), &pc_tok, "ip1").unwrap();
        call(
            &app,
            &json!({"op":"grant","user":"bob","level":2}),
            &pc_tok,
            "ip1",
        )
        .unwrap();
        call(
            &app,
            &json!({"op":"connect","device":pc_id}),
            &bob_tok,
            "ip2",
        )
        .unwrap();
        let sync = call(&app, &json!({"op":"sync"}), &pc_tok, "ip1").unwrap();
        let req = sync["links"][0]["request"].as_str().unwrap().to_string();
        let bob_id = bob["id"].as_str().unwrap().to_string();
        call(
            &app,
            &json!({"op":"permit","device":bob_id,"request":req}),
            &pc_tok,
            "ip1",
        )
        .unwrap();
        call(&app, &json!({"op":"sync","watch":pc_id}), &bob_tok, "ip2").unwrap();
        assert_eq!(
            call(
                &app,
                &json!({"op":"send","device":pc_id,"pin":"","action":{"kind":"update","command":"install"}}),
                &bob_tok,
                "ip2",
            )
            .unwrap_err()
            .0,
            StatusCode::FORBIDDEN
        );
    }
}
