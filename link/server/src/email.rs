//! Account email binding, encrypted Resend API settings and password recovery.
use super::*;
use hmac::Mac;
use rand::Rng;
use ring::aead::{Aad, Nonce};

const RESEND_API: &str = "https://api.resend.com/emails";
const MAIL_AAD: &[u8] = b"codex-link/mail-config/v1";
const CODE_TTL: i64 = 600;
const COOLDOWN_SECS: u64 = 60;
const MAX_ATTEMPTS: i64 = 5;

const MAIL_UNAVAILABLE: Fail = (
    StatusCode::SERVICE_UNAVAILABLE,
    "Email reset is not configured",
);
const MAIL_SEND_FAILED: Fail = (StatusCode::BAD_GATEWAY, "Failed to send verification email");
const INVALID_RESET_CODE: Fail = (StatusCode::FORBIDDEN, "Invalid or expired reset code");
const INVALID_BIND_CODE: Fail = (
    StatusCode::FORBIDDEN,
    "Invalid or expired verification code",
);
const EMAIL_TAKEN: Fail = (StatusCode::CONFLICT, "Email already in use");
const EMAIL_REQUIRED: Fail = (StatusCode::BAD_REQUEST, "Valid email required");

#[cfg(test)]
#[derive(Clone, Debug)]
pub(super) struct MockMessage {
    pub(super) from: String,
    pub(super) to: String,
    pub(super) reply_to: String,
    pub(super) subject: String,
    pub(super) text: String,
    pub(super) code: String,
}

#[derive(Clone)]
pub(super) enum Mailer {
    Resend(reqwest::Client),
    #[cfg(test)]
    Mock(Arc<Mutex<Vec<MockMessage>>>),
    #[cfg(test)]
    Fail(Arc<String>),
}

impl Mailer {
    pub(super) fn live() -> Self {
        let client = reqwest::Client::builder()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(6))
            .timeout(Duration::from_secs(12))
            .user_agent(concat!("codex-link-server/", env!("CARGO_PKG_VERSION")))
            .build()
            .expect("TLS HTTP client for Resend");
        Self::Resend(client)
    }
}

struct MailConfig {
    enabled: bool,
    from: String,
    reply_to: String,
    api_key: String,
}

pub(super) fn init(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS user_emails(
           owner TEXT PRIMARY KEY REFERENCES users(name) ON DELETE CASCADE,
           email TEXT NOT NULL UNIQUE
         ) WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS mail_config(
           id INTEGER PRIMARY KEY CHECK(id=1),
           enabled INTEGER NOT NULL DEFAULT 0,
           from_addr TEXT NOT NULL DEFAULT '',
           reply_to TEXT NOT NULL DEFAULT '',
           key_hint TEXT NOT NULL DEFAULT '',
           nonce BLOB NOT NULL CHECK(length(nonce)=12),
           sealed BLOB NOT NULL CHECK(length(sealed) BETWEEN 16 AND 512),
           updated INTEGER NOT NULL DEFAULT 0
         );
         CREATE TABLE IF NOT EXISTS email_codes(
           purpose TEXT NOT NULL CHECK(purpose IN ('reset','bind')),
           owner TEXT NOT NULL REFERENCES users(name) ON DELETE CASCADE,
           email TEXT NOT NULL,
           salt TEXT NOT NULL,
           digest TEXT NOT NULL,
           expires INTEGER NOT NULL,
           issued INTEGER NOT NULL,
           attempts INTEGER NOT NULL DEFAULT 0,
           PRIMARY KEY(purpose,owner)
         ) WITHOUT ROWID;",
    )
    .map_err(sql)
}

pub(super) fn cleanup(db: &Connection) {
    let _ = db.execute("DELETE FROM email_codes WHERE expires<=unixepoch()", []);
}

pub(super) fn get(db: &Connection, owner: &str) -> Result<Option<String>> {
    db.query_row(
        "SELECT email FROM user_emails WHERE owner=?",
        [owner],
        |r| r.get(0),
    )
    .optional()
    .map_err(sql)
}

pub(super) fn parse_required(b: &V) -> Result<String> {
    let raw = b["email"].as_str().ok_or(EMAIL_REQUIRED)?;
    let addr = crate::email_check::normalize(raw);
    if !crate::email_check::valid(&addr) {
        return Err(EMAIL_REQUIRED);
    }
    Ok(addr)
}

pub(super) fn bind_initial(tx: &Connection, owner: &str, email: &str) -> Result<()> {
    tx.execute(
        "INSERT INTO user_emails(owner,email) VALUES(?,?)",
        params![owner, email],
    )
    .map_err(|_| EMAIL_TAKEN)?;
    Ok(())
}

pub(super) fn clear_codes(tx: &Connection, owner: &str) -> Result<()> {
    tx.execute("DELETE FROM email_codes WHERE owner=?", [owner])
        .map_err(sql)?;
    Ok(())
}

fn valid_sender(raw: &str) -> bool {
    let s = raw.trim();
    if s.len() < 5 || s.len() > crate::email_check::MAX_BYTES || s.chars().any(char::is_control) {
        return false;
    }
    if let Some((name, rest)) = s.split_once('<') {
        let Some(addr) = rest.strip_suffix('>') else {
            return false;
        };
        let display = name.trim();
        !display.is_empty()
            && display.len() <= 100
            && !display
                .bytes()
                .any(|b| matches!(b, b'<' | b'>' | b'"' | b'\\'))
            && crate::email_check::valid(addr)
    } else {
        crate::email_check::valid(s)
    }
}

fn key_hint(secret: &str) -> String {
    if secret.len() >= 10 && secret.is_ascii() {
        format!("{}****{}", &secret[..3], &secret[secret.len() - 4..])
    } else if !secret.is_empty() {
        "****".to_owned()
    } else {
        String::new()
    }
}

pub(super) fn mask_email(addr: &str) -> String {
    let Some((local, domain)) = addr.split_once('@') else {
        return "***".to_owned();
    };
    let head: String = local
        .chars()
        .take(if local.len() > 2 { 2 } else { 1 })
        .collect();
    format!("{head}***@{domain}")
}

fn check_cooldown(h: &mut Hub, key: &str) -> Result<()> {
    if h.cooldown.len() >= 4096 {
        h.cooldown
            .retain(|_, t| t.elapsed().as_secs() < COOLDOWN_SECS);
        if h.cooldown.len() >= 4096 {
            return Err(BUSY);
        }
    }
    if let Some(last) = h.cooldown.get(key)
        && last.elapsed().as_secs() < COOLDOWN_SECS
    {
        return Err(BUSY);
    }
    Ok(())
}

pub(super) fn config_summary(db: &Connection) -> Result<V> {
    let row = db
        .query_row(
            "SELECT enabled,from_addr,reply_to,key_hint,updated FROM mail_config WHERE id=1",
            [],
            |r| {
                Ok((
                    r.get::<_, bool>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)?,
                ))
            },
        )
        .optional()
        .map_err(sql)?;
    Ok(match row {
        Some((enabled, from, reply_to, hint, updated)) => json!({
            "enabled": enabled,
            "configured": !hint.is_empty() && !from.is_empty(),
            "from": from,
            "replyTo": reply_to,
            "keyHint": hint,
            "updated": updated,
        }),
        None => json!({
            "enabled": false,
            "configured": false,
            "from": "",
            "replyTo": "",
            "keyHint": "",
            "updated": 0,
        }),
    })
}

fn load_config(h: &Hub) -> Result<Option<MailConfig>> {
    let row =
        h.db.query_row(
            "SELECT enabled,from_addr,reply_to,nonce,sealed FROM mail_config WHERE id=1",
            [],
            |r| {
                Ok((
                    r.get::<_, bool>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Vec<u8>>(3)?,
                    r.get::<_, Vec<u8>>(4)?,
                ))
            },
        )
        .optional()
        .map_err(sql)?;
    let Some((enabled, from, reply_to, nonce, mut sealed)) = row else {
        return Ok(None);
    };
    let clear = h
        .invitations
        .mail_key()?
        .open_in_place(
            Nonce::try_assume_unique_for_key(&nonce).map_err(|_| DB)?,
            Aad::from(MAIL_AAD),
            &mut sealed,
        )
        .map_err(|_| DB)?;
    let api_key = std::str::from_utf8(clear).map_err(|_| DB)?.to_owned();
    Ok(Some(MailConfig {
        enabled,
        from,
        reply_to,
        api_key,
    }))
}

pub(super) fn save_config(h: &mut Hub, actor: &str, b: &V) -> Result<V> {
    let enabled = b["enabled"].as_bool().ok_or(BAD)?;
    let from = b["from"].as_str().unwrap_or_default().trim();
    let reply_to_raw = b["replyTo"].as_str().unwrap_or_default().trim();
    let reply_to = if reply_to_raw.is_empty() {
        String::new()
    } else {
        let norm = crate::email_check::normalize(reply_to_raw);
        if !crate::email_check::valid(&norm) {
            return Err(BAD);
        }
        norm
    };
    if !from.is_empty() && !valid_sender(from) {
        return Err(BAD);
    }
    let supplied_key = b
        .get("apiKey")
        .and_then(V::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(secret) = supplied_key
        && (secret.len() < 8
            || secret.len() > 256
            || !secret.is_ascii()
            || secret.bytes().any(|c| c <= 0x20 || c >= 0x7f))
    {
        return Err(BAD);
    }

    let existing =
        h.db.query_row(
            "SELECT key_hint,nonce,sealed FROM mail_config WHERE id=1",
            [],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Vec<u8>>(1)?,
                    r.get::<_, Vec<u8>>(2)?,
                ))
            },
        )
        .optional()
        .map_err(sql)?;

    let (hint, nonce, sealed) = if let Some(secret) = supplied_key {
        let mut nonce = [0u8; 12];
        OsRng.try_fill_bytes(&mut nonce).map_err(|_| DB)?;
        let mut buf = secret.as_bytes().to_vec();
        h.invitations
            .mail_key()?
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(MAIL_AAD),
                &mut buf,
            )
            .map_err(|_| DB)?;
        (key_hint(secret), nonce.to_vec(), buf)
    } else if let Some(prev) = existing {
        prev
    } else {
        if enabled {
            return Err(BAD);
        }
        let mut nonce = [0u8; 12];
        OsRng.try_fill_bytes(&mut nonce).map_err(|_| DB)?;
        let mut buf = Vec::new();
        h.invitations
            .mail_key()?
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(MAIL_AAD),
                &mut buf,
            )
            .map_err(|_| DB)?;
        (String::new(), nonce.to_vec(), buf)
    };

    if enabled && (from.is_empty() || hint.is_empty()) {
        return Err(BAD);
    }

    let ts = now();
    let tx = h.db.transaction().map_err(sql)?;
    tx.execute(
        "INSERT INTO mail_config(id,enabled,from_addr,reply_to,key_hint,nonce,sealed,updated)
         VALUES(1,?,?,?,?,?,?,?)
         ON CONFLICT(id) DO UPDATE SET
           enabled=excluded.enabled,
           from_addr=excluded.from_addr,
           reply_to=excluded.reply_to,
           key_hint=excluded.key_hint,
           nonce=excluded.nonce,
           sealed=excluded.sealed,
           updated=excluded.updated",
        params![enabled, from, reply_to, hint, nonce, sealed, ts],
    )
    .map_err(sql)?;
    audit(
        &tx,
        actor,
        "mailConfig",
        if enabled { "enabled" } else { "disabled" },
    )?;
    tx.commit().map_err(sql)?;
    config_summary(&h.db)
}

pub(super) fn admin_set_user_email(h: &mut Hub, actor: &str, b: &V) -> Result<V> {
    let user = username(b)?;
    let raw = b["email"].as_str().ok_or(BAD)?.trim();
    let next = if raw.is_empty() {
        None
    } else {
        let norm = crate::email_check::normalize(raw);
        if !crate::email_check::valid(&norm) {
            return Err(EMAIL_REQUIRED);
        }
        Some(norm)
    };
    let tx = h.db.transaction().map_err(sql)?;
    tx.query_row(
        "SELECT 1 FROM users WHERE name=? AND admin=0",
        [&user],
        |_| Ok(()),
    )
    .map_err(|_| DENY)?;
    if let Some(addr) = &next {
        tx.execute(
            "INSERT INTO user_emails(owner,email) VALUES(?,?)
             ON CONFLICT(owner) DO UPDATE SET email=excluded.email",
            params![user, addr],
        )
        .map_err(|_| EMAIL_TAKEN)?;
    } else {
        tx.execute("DELETE FROM user_emails WHERE owner=?", [&user])
            .map_err(sql)?;
    }
    clear_codes(&tx, &user)?;
    audit(&tx, actor, "setUserEmail", &user)?;
    tx.commit().map_err(sql)?;
    Ok(json!({"user":user,"email":next}))
}

fn code_digest(h: &Hub, purpose: &str, owner: &str, email: &str, salt: &str, code: &str) -> String {
    format!(
        "{:x}",
        h.invitations
            .email_code_mac(purpose, owner, email, salt, code)
            .finalize()
            .into_bytes()
    )
}

fn verify_digest(
    invitations: &invite::Codes,
    purpose: &str,
    owner: &str,
    email: &str,
    salt: &str,
    code: &str,
    stored_hex: &str,
) -> bool {
    if stored_hex.len() != 64 || !stored_hex.bytes().all(|c| c.is_ascii_hexdigit()) {
        return false;
    }
    let mut expected = [0u8; 32];
    for (i, byte) in expected.iter_mut().enumerate() {
        let Ok(v) = u8::from_str_radix(&stored_hex[i * 2..i * 2 + 2], 16) else {
            return false;
        };
        *byte = v;
    }
    invitations
        .email_code_mac(purpose, owner, email, salt, code)
        .verify_slice(&expected)
        .is_ok()
}

fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

fn build_code_email(purpose: &str, user: &str, code: &str) -> (&'static str, String, String) {
    let safe_user = escape_html(user);
    if purpose == "reset" {
        let subject = "codex.rs 密码重置验证码 / Password Reset Code";
        let text = format!(
            "你好 @{user}，\n\n\
             你正在申请重置 codex.rs Link 账号密码。\n\
             验证码：{code}\n\
             有效期：10 分钟（仅限单次使用）。\n\n\
             如果这不是你本人操作，请忽略此邮件，你的密码不会被修改。请勿将验证码告知任何人。\n\n\
             ---\n\
             Hi @{user},\n\n\
             You requested a password reset for your codex.rs Link account.\n\
             Verification code: {code}\n\
             Valid for 10 minutes (single use).\n\n\
             If you did not request this, you can safely ignore this email."
        );
        let html = format!(
            "<!doctype html><html><body style=\"margin:0;padding:24px;background:#090c10;color:#eef4f5;font-family:'Microsoft YaHei',system-ui,-apple-system,sans-serif;\">\
             <div style=\"max-width:480px;margin:0 auto;background:#11171d;border:1px solid #2b343b;border-top:3px solid #4ceca7;padding:28px;\">\
             <div style=\"font-family:Consolas,ui-monospace,monospace;font-size:20px;font-weight:700;margin-bottom:16px;\">codex<span style=\"color:#ff8851;\">.rs</span> <span style=\"color:#4ceca7;font-size:13px;\">LINK</span></div>\
             <h2 style=\"margin:0 0 12px;font-size:18px;color:#eef4f5;\">重置账号密码 / Reset Password</h2>\
             <p style=\"margin:0 0 16px;font-size:14px;line-height:1.6;color:#a5b2bb;\">账号 <strong style=\"color:#eef4f5;\">@{safe_user}</strong> 正在申请重置密码。请在客户端输入以下 6 位验证码（10 分钟内有效）：</p>\
             <div style=\"margin:20px 0;padding:16px;background:#090c10;border:1px solid #29684b;text-align:center;font-family:Consolas,ui-monospace,monospace;font-size:32px;font-weight:700;letter-spacing:8px;color:#4ceca7;\">{code}</div>\
             <p style=\"margin:0 0 12px;font-size:13px;line-height:1.6;color:#a5b2bb;\">Verification code for <strong style=\"color:#eef4f5;\">@{safe_user}</strong> (valid for 10 minutes, single use). Resetting your password signs out all devices.</p>\
             <p style=\"margin:16px 0 0;padding-top:14px;border-top:1px solid #2b343b;font-size:12px;color:#87949c;\">若非本人操作，请直接忽略此邮件，切勿将验证码透露给他人。If you didn't request this, ignore this email.</p>\
             </div></body></html>"
        );
        (subject, html, text)
    } else {
        let subject = "codex.rs 邮箱绑定验证码 / Email Verification Code";
        let text = format!(
            "你好 @{user}，\n\n\
             你正在为 codex.rs Link 账号绑定或更换恢复邮箱。\n\
             验证码：{code}\n\
             有效期：10 分钟（仅限单次使用）。\n\n\
             如果这不是你本人操作，请忽略此邮件并及时修改密码。\n\n\
             ---\n\
             Hi @{user},\n\n\
             Use this verification code to bind this email address to your codex.rs Link account:\n\
             Verification code: {code}\n\
             Valid for 10 minutes (single use)."
        );
        let html = format!(
            "<!doctype html><html><body style=\"margin:0;padding:24px;background:#090c10;color:#eef4f5;font-family:'Microsoft YaHei',system-ui,-apple-system,sans-serif;\">\
             <div style=\"max-width:480px;margin:0 auto;background:#11171d;border:1px solid #2b343b;border-top:3px solid #4ceca7;padding:28px;\">\
             <div style=\"font-family:Consolas,ui-monospace,monospace;font-size:20px;font-weight:700;margin-bottom:16px;\">codex<span style=\"color:#ff8851;\">.rs</span> <span style=\"color:#4ceca7;font-size:13px;\">LINK</span></div>\
             <h2 style=\"margin:0 0 12px;font-size:18px;color:#eef4f5;\">绑定恢复邮箱 / Verify Email</h2>\
             <p style=\"margin:0 0 16px;font-size:14px;line-height:1.6;color:#a5b2bb;\">账号 <strong style=\"color:#eef4f5;\">@{safe_user}</strong> 正在绑定或更换邮箱。请输入以下 6 位验证码（10 分钟内有效）：</p>\
             <div style=\"margin:20px 0;padding:16px;background:#090c10;border:1px solid #29684b;text-align:center;font-family:Consolas,ui-monospace,monospace;font-size:32px;font-weight:700;letter-spacing:8px;color:#4ceca7;\">{code}</div>\
             <p style=\"margin:0 0 12px;font-size:13px;line-height:1.6;color:#a5b2bb;\">Verification code to link this email to <strong style=\"color:#eef4f5;\">@{safe_user}</strong> (valid for 10 minutes).</p>\
             <p style=\"margin:16px 0 0;padding-top:14px;border-top:1px solid #2b343b;font-size:12px;color:#87949c;\">若非本人操作，请忽略此邮件并尽快检查账号安全。</p>\
             </div></body></html>"
        );
        (subject, html, text)
    }
}

fn sanitize_error(raw: &str, secret: &str) -> String {
    let cleaned = if !secret.is_empty() {
        raw.replace(secret, "[redacted]")
    } else {
        raw.to_owned()
    };
    cleaned
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(180)
        .collect::<String>()
        .trim()
        .to_owned()
}

async fn send_resend(
    mailer: &Mailer,
    cfg: &MailConfig,
    to: &str,
    subject: &str,
    html: &str,
    text: &str,
    #[cfg_attr(not(test), allow(unused_variables))] test_code: &str,
) -> std::result::Result<String, String> {
    match mailer {
        Mailer::Resend(client) => {
            let mut payload = json!({
                "from": cfg.from,
                "to": [to],
                "subject": subject,
                "html": html,
                "text": text,
            });
            if !cfg.reply_to.is_empty() {
                payload["reply_to"] = json!(cfg.reply_to);
            }
            let response = client
                .post(RESEND_API)
                .bearer_auth(&cfg.api_key)
                .json(&payload)
                .send()
                .await
                .map_err(|e| sanitize_error(&format!("Network error: {e}"), &cfg.api_key))?;
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            if status.is_success() {
                let id = serde_json::from_str::<V>(&body)
                    .ok()
                    .and_then(|v| v["id"].as_str().map(str::to_owned))
                    .unwrap_or_default();
                Ok(id)
            } else {
                let msg = serde_json::from_str::<V>(&body)
                    .ok()
                    .and_then(|v| {
                        v["message"]
                            .as_str()
                            .or_else(|| v["error"].as_str())
                            .map(str::to_owned)
                    })
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| format!("Resend HTTP {}", status.as_u16()));
                Err(sanitize_error(&msg, &cfg.api_key))
            }
        }
        #[cfg(test)]
        Mailer::Mock(log) => {
            log.lock().unwrap().push(MockMessage {
                from: cfg.from.clone(),
                to: to.to_owned(),
                reply_to: cfg.reply_to.clone(),
                subject: subject.to_owned(),
                text: text.to_owned(),
                code: test_code.to_owned(),
            });
            Ok("mock_email_id".to_owned())
        }
        #[cfg(test)]
        Mailer::Fail(reason) => Err((**reason).clone()),
    }
}

fn parse_account_id(b: &V) -> Result<String> {
    let raw = field(b, "account", crate::email_check::MAX_BYTES)?;
    let norm = raw.trim().to_ascii_lowercase();
    let is_user = (3..=32).contains(&norm.len())
        && norm
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-');
    if !is_user && !crate::email_check::valid(&norm) {
        return Err(BAD);
    }
    Ok(norm)
}

pub(super) async fn request_reset(app: &App, b: &V, ip: &str) -> Result<V> {
    let account = parse_account_id(b)?;
    let target_key = format!("reset:{}", hash(&account));
    let pending = {
        let mut h = app.lock()?;
        h.limit(format!("reset-ip:{ip}"), 8)?;
        h.limit("reset-global".into(), 40)?;
        let cfg = load_config(&h)?
            .filter(|c| c.enabled && !c.api_key.is_empty() && !c.from.is_empty())
            .ok_or(MAIL_UNAVAILABLE)?;
        check_cooldown(&mut h, &target_key)?;
        let found: Option<(String, Option<String>)> =
            h.db.query_row(
                "SELECT u.name, e.email
                 FROM users u
                 LEFT JOIN user_emails e ON e.owner=u.name
                 WHERE u.disabled=0 AND u.admin=0 AND (u.name=?1 OR e.email=?1)",
                [&account],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(sql)?;
        if let Some((user, Some(addr))) = found {
            let recent: Option<i64> =
                h.db.query_row(
                    "SELECT issued FROM email_codes WHERE purpose='reset' AND owner=?",
                    [&user],
                    |r| r.get(0),
                )
                .optional()
                .map_err(sql)?;
            if recent.is_some_and(|t| t > now() - COOLDOWN_SECS as i64) {
                return Err(BUSY);
            }
            let code = format!("{:06}", OsRng.gen_range(0..1_000_000u32));
            let salt = key()[..32].to_owned();
            let digest = code_digest(&h, "reset", &user, &addr, &salt, &code);
            let ts = now();
            h.db.execute(
                "INSERT INTO email_codes(purpose,owner,email,salt,digest,expires,issued,attempts)
                 VALUES('reset',?,?,?,?,?,?,0)
                 ON CONFLICT(purpose,owner) DO UPDATE SET
                   email=excluded.email,
                   salt=excluded.salt,
                   digest=excluded.digest,
                   expires=excluded.expires,
                   issued=excluded.issued,
                   attempts=0",
                params![user, addr, salt, digest, ts + CODE_TTL, ts],
            )
            .map_err(sql)?;
            h.cooldown.insert(target_key.clone(), Instant::now());
            Some((cfg, user, addr, salt, code))
        } else {
            // Anti-enumeration: apply the same cooldown and return success.
            h.cooldown.insert(target_key.clone(), Instant::now());
            None
        }
    };

    if let Some((cfg, user, addr, salt, code)) = pending {
        let (subject, html, text) = build_code_email("reset", &user, &code);
        match send_resend(&app.mailer, &cfg, &addr, subject, &html, &text, &code).await {
            Ok(_) => {
                if let Ok(h) = app.lock() {
                    let _ = audit(&h.db, &user, "resetRequest", &mask_email(&addr));
                }
            }
            Err(reason) => {
                if let Ok(mut h) = app.lock() {
                    let _ = h.db.execute(
                        "DELETE FROM email_codes WHERE purpose='reset' AND owner=? AND salt=?",
                        params![user, salt],
                    );
                    h.cooldown.remove(&target_key);
                    let detail = format!("{}: {reason}", mask_email(&addr));
                    let _ = audit(&h.db, &user, "mailError", &detail);
                }
                eprintln!("[mail] reset delivery failed for {user}: {reason}");
                return Err(MAIL_SEND_FAILED);
            }
        }
    }
    Ok(json!({"sent": true, "expiresIn": CODE_TTL}))
}

pub(super) fn confirm_reset(app: &App, b: &V, ip: &str) -> Result<V> {
    let _slot = app.slots.try_acquire().map_err(|_| BUSY)?;
    let account = parse_account_id(b)?;
    let code = field(b, "code", 16)?.trim();
    if !crate::email_check::valid_code(code) {
        return Err(BAD);
    }
    let pass = field(b, "password", password::MAX_BYTES)?;
    if !password::valid(pass) {
        return Err((StatusCode::BAD_REQUEST, "Use at least 6 characters"));
    }
    {
        let mut h = app.lock()?;
        h.limit(format!("reset-confirm-ip:{ip}"), 10)?;
        h.limit(format!("reset-confirm:{}", hash(&account)), 8)?;
    }
    let secret = encode(pass)?;
    let mut h = app.lock()?;
    let user: Option<String> =
        h.db.query_row(
            "SELECT u.name
             FROM users u
             LEFT JOIN user_emails e ON e.owner=u.name
             WHERE u.disabled=0 AND u.admin=0 AND (u.name=?1 OR e.email=?1)",
            [&account],
            |r| r.get(0),
        )
        .optional()
        .map_err(sql)?;
    let Some(user) = user else {
        return Err(INVALID_RESET_CODE);
    };
    let row: Option<(String, String, String, i64)> =
        h.db.query_row(
            "SELECT email,salt,digest,attempts FROM email_codes
             WHERE purpose='reset' AND owner=? AND expires>unixepoch() AND attempts<?",
            params![user, MAX_ATTEMPTS],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()
        .map_err(sql)?;
    let Some((addr, salt, digest, attempts)) = row else {
        return Err(INVALID_RESET_CODE);
    };
    if !verify_digest(&h.invitations, "reset", &user, &addr, &salt, code, &digest) {
        if attempts + 1 >= MAX_ATTEMPTS {
            let _ = h.db.execute(
                "DELETE FROM email_codes WHERE purpose='reset' AND owner=?",
                [&user],
            );
        } else {
            let _ = h.db.execute(
                "UPDATE email_codes SET attempts=attempts+1 WHERE purpose='reset' AND owner=?",
                [&user],
            );
        }
        return Err(INVALID_RESET_CODE);
    }
    let tx = h.db.transaction().map_err(sql)?;
    let updated = tx
        .execute(
            "UPDATE users SET pass=? WHERE name=? AND admin=0 AND disabled=0",
            params![secret, user],
        )
        .map_err(sql)?;
    if updated != 1 {
        return Err(INVALID_RESET_CODE);
    }
    clear_codes(&tx, &user)?;
    let revoked = list(&tx, "SELECT id FROM devices WHERE owner=?", [&user], |r| {
        Ok(json!(r.get::<_, String>(0)?))
    })?;
    tx.execute(
        "DELETE FROM connections
         WHERE src IN (SELECT id FROM devices WHERE owner=?1)
            OR dst IN (SELECT id FROM devices WHERE owner=?1)",
        [&user],
    )
    .map_err(sql)?;
    tx.execute("DELETE FROM devices WHERE owner=?", [&user])
        .map_err(sql)?;
    audit(&tx, &user, "emailReset", &user)?;
    tx.commit().map_err(sql)?;
    for id in revoked.iter().filter_map(V::as_str) {
        pocket_auth::forget(&mut h, id);
    }
    attachments::collect(&mut h);
    app.wake(&h.db, &user, None)?;
    Ok(json!({"ok": true, "user": user}))
}

pub(super) async fn request_bind_code(app: &App, token: &str, b: &V) -> Result<V> {
    let new_email = parse_required(b)?;
    let pass = field(b, "password", password::MAX_BYTES)?.to_owned();
    let (user, stored_hash) = {
        let mut h = app.lock()?;
        let me = identity(&h.db, token)?;
        if me.admin {
            return Err(DENY);
        }
        h.limit(format!("email-bind:{}", me.user), 6)?;
        load_config(&h)?
            .filter(|c| c.enabled && !c.api_key.is_empty() && !c.from.is_empty())
            .ok_or(MAIL_UNAVAILABLE)?;
        let existing_owner: Option<String> =
            h.db.query_row(
                "SELECT owner FROM user_emails WHERE email=?",
                [&new_email],
                |r| r.get(0),
            )
            .optional()
            .map_err(sql)?;
        if let Some(owner) = existing_owner {
            if owner == me.user {
                return Err((StatusCode::CONFLICT, "Email unchanged"));
            }
            return Err(EMAIL_TAKEN);
        }
        check_cooldown(&mut h, &format!("bind:{}", me.user))?;
        let pass_hash: String =
            h.db.query_row(
                "SELECT pass FROM users WHERE name=? AND disabled=0 AND admin=0",
                [&me.user],
                |r| r.get(0),
            )
            .map_err(|_| AUTH)?;
        (me.user, pass_hash)
    };

    // Verify current password outside the relay lock.
    let permit = app.slots.clone().try_acquire_owned().map_err(|_| BUSY)?;
    let verified = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        PasswordHash::new(&stored_hash).ok().is_some_and(|parsed| {
            Argon2::default()
                .verify_password(pass.as_bytes(), &parsed)
                .is_ok()
        })
    })
    .await
    .map_err(|_| DB)?;
    if !verified {
        return Err((StatusCode::FORBIDDEN, "Check username and password"));
    }

    let cool_key = format!("bind:{user}");
    let (cfg, salt, code) = {
        let mut h = app.lock()?;
        let me = identity(&h.db, token)?;
        if me.admin || me.user != user {
            return Err(AUTH);
        }
        let cfg = load_config(&h)?
            .filter(|c| c.enabled && !c.api_key.is_empty() && !c.from.is_empty())
            .ok_or(MAIL_UNAVAILABLE)?;
        let taken: Option<String> =
            h.db.query_row(
                "SELECT owner FROM user_emails WHERE email=?",
                [&new_email],
                |r| r.get(0),
            )
            .optional()
            .map_err(sql)?;
        if let Some(owner) = taken {
            if owner == user {
                return Err((StatusCode::CONFLICT, "Email unchanged"));
            }
            return Err(EMAIL_TAKEN);
        }
        check_cooldown(&mut h, &cool_key)?;
        let code = format!("{:06}", OsRng.gen_range(0..1_000_000u32));
        let salt = key()[..32].to_owned();
        let digest = code_digest(&h, "bind", &user, &new_email, &salt, &code);
        let ts = now();
        h.db.execute(
            "INSERT INTO email_codes(purpose,owner,email,salt,digest,expires,issued,attempts)
             VALUES('bind',?,?,?,?,?,?,0)
             ON CONFLICT(purpose,owner) DO UPDATE SET
               email=excluded.email,
               salt=excluded.salt,
               digest=excluded.digest,
               expires=excluded.expires,
               issued=excluded.issued,
               attempts=0",
            params![user, new_email, salt, digest, ts + CODE_TTL, ts],
        )
        .map_err(sql)?;
        h.cooldown.insert(cool_key.clone(), Instant::now());
        (cfg, salt, code)
    };

    let (subject, html, text) = build_code_email("bind", &user, &code);
    match send_resend(&app.mailer, &cfg, &new_email, subject, &html, &text, &code).await {
        Ok(_) => {
            if let Ok(h) = app.lock() {
                let _ = audit(&h.db, &user, "emailCode", &mask_email(&new_email));
            }
            Ok(json!({"sent": true, "expiresIn": CODE_TTL}))
        }
        Err(reason) => {
            if let Ok(mut h) = app.lock() {
                let _ = h.db.execute(
                    "DELETE FROM email_codes WHERE purpose='bind' AND owner=? AND salt=?",
                    params![user, salt],
                );
                h.cooldown.remove(&cool_key);
                let detail = format!("{}: {reason}", mask_email(&new_email));
                let _ = audit(&h.db, &user, "mailError", &detail);
            }
            eprintln!("[mail] bind delivery failed for {user}: {reason}");
            Err(MAIL_SEND_FAILED)
        }
    }
}

pub(super) fn confirm_bind(h: &mut Hub, me: &Identity, b: &V) -> Result<V> {
    if me.admin {
        return Err(DENY);
    }
    let new_email = parse_required(b)?;
    let code = field(b, "code", 16)?.trim();
    if !crate::email_check::valid_code(code) {
        return Err(BAD);
    }
    h.limit(format!("email-set:{}", me.user), 10)?;
    let row: Option<(String, String, i64)> =
        h.db.query_row(
            "SELECT salt,digest,attempts FROM email_codes
             WHERE purpose='bind' AND owner=? AND email=? AND expires>unixepoch() AND attempts<?",
            params![me.user, new_email, MAX_ATTEMPTS],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .map_err(sql)?;
    let Some((salt, digest, attempts)) = row else {
        return Err(INVALID_BIND_CODE);
    };
    if !verify_digest(
        &h.invitations,
        "bind",
        &me.user,
        &new_email,
        &salt,
        code,
        &digest,
    ) {
        if attempts + 1 >= MAX_ATTEMPTS {
            let _ = h.db.execute(
                "DELETE FROM email_codes WHERE purpose='bind' AND owner=?",
                [&me.user],
            );
        } else {
            let _ = h.db.execute(
                "UPDATE email_codes SET attempts=attempts+1 WHERE purpose='bind' AND owner=?",
                [&me.user],
            );
        }
        return Err(INVALID_BIND_CODE);
    }
    let tx = h.db.transaction().map_err(sql)?;
    tx.execute(
        "INSERT INTO user_emails(owner,email) VALUES(?,?)
         ON CONFLICT(owner) DO UPDATE SET email=excluded.email",
        params![me.user, new_email],
    )
    .map_err(|_| EMAIL_TAKEN)?;
    tx.execute(
        "DELETE FROM email_codes WHERE purpose='bind' AND owner=?",
        [&me.user],
    )
    .map_err(sql)?;
    audit(&tx, &me.user, "setEmail", &mask_email(&new_email))?;
    tx.commit().map_err(sql)?;
    Ok(json!({"email": new_email}))
}

pub(super) async fn send_test_mail(app: &App, token: &str, b: &V) -> Result<V> {
    let to = crate::email_check::normalize(field(b, "to", crate::email_check::MAX_BYTES)?);
    if !crate::email_check::valid(&to) {
        return Err(EMAIL_REQUIRED);
    }
    let (actor, cfg) = {
        let mut h = app.lock()?;
        let me = identity(&h.db, token)?;
        if !me.admin {
            return Err(DENY);
        }
        h.limit(format!("test-mail:{}", me.user), 5)?;
        let cfg = load_config(&h)?
            .filter(|c| !c.api_key.is_empty() && !c.from.is_empty())
            .ok_or(MAIL_UNAVAILABLE)?;
        (me.user, cfg)
    };
    let subject = "codex.rs Link 发信测试 / Mail Configuration Test";
    let text = "这是一封来自 codex.rs Link 管理后台的测试邮件。收到此邮件说明 Resend 发信配置正常。\n\nThis is a test email from the codex.rs Link admin console. Your Resend configuration is working.";
    let html = "<!doctype html><html><body style=\"margin:0;padding:24px;background:#090c10;color:#eef4f5;font-family:'Microsoft YaHei',system-ui,sans-serif;\">\
        <div style=\"max-width:480px;margin:0 auto;background:#11171d;border:1px solid #2b343b;border-top:3px solid #4ceca7;padding:28px;\">\
        <div style=\"font-family:Consolas,ui-monospace,monospace;font-size:20px;font-weight:700;margin-bottom:14px;\">codex<span style=\"color:#ff8851;\">.rs</span> <span style=\"color:#4ceca7;font-size:13px;\">LINK</span></div>\
        <h2 style=\"margin:0 0 10px;font-size:18px;\">Resend 发信配置正常</h2>\
        <p style=\"margin:0;font-size:14px;line-height:1.6;color:#a5b2bb;\">这是一封来自 codex.rs Link 管理后台的测试邮件。收到此邮件说明账号邮箱验证与忘记密码发信链路可用。</p>\
        </div></body></html>";
    match send_resend(&app.mailer, &cfg, &to, subject, html, text, "").await {
        Ok(id) => {
            if let Ok(h) = app.lock() {
                let _ = audit(&h.db, &actor, "testMail", &mask_email(&to));
            }
            Ok(json!({"ok": true, "id": id}))
        }
        Err(error) => Ok(json!({"ok": false, "error": error})),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boot_with_mailer(mailer: Mailer) -> (App, String) {
        let db = Connection::open_in_memory().unwrap();
        crate::init(&db).unwrap();
        let root = key();
        db.execute(
            "INSERT INTO users(name,pass,admin) VALUES('admin',?,1)",
            [encode("operator-passphrase-123456").unwrap()],
        )
        .unwrap();
        db.execute(
            "INSERT INTO devices VALUES('root','admin','Console',?,?)",
            params![hash(&root), i64::MAX],
        )
        .unwrap();
        let mut app = App::new(db, invite::Codes::test());
        app.mailer = mailer;
        (app, root)
    }

    #[tokio::test]
    async fn email_reset_flow_verifies_code_revokes_sessions_and_prevents_enumeration() {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let (app, root) = boot_with_mailer(Mailer::Mock(sent.clone()));

        // Without mail config, reset returns 503.
        assert_eq!(
            request_reset(&app, &json!({"account":"alice"}), "1.1.1.1")
                .await
                .unwrap_err(),
            MAIL_UNAVAILABLE
        );

        // Admin configures Resend; API key is encrypted at rest and never exposed.
        let saved = call(
            &app,
            &json!({
                "op":"saveMail",
                "enabled":true,
                "from":"codex.rs <noreply@codex.rs.demacia1314.icu>",
                "replyTo":"help@codex.rs.demacia1314.icu",
                "apiKey":"re_test_secret_1234567890"
            }),
            &root,
            "",
        )
        .unwrap();
        assert_eq!(saved["enabled"], true);
        assert_eq!(saved["configured"], true);
        assert_eq!(saved["keyHint"], "re_****7890");
        assert!(!saved.to_string().contains("re_test_secret"));
        let dash = call(&app, &json!({"op":"admin"}), &root, "").unwrap();
        assert!(!dash.to_string().contains("re_test_secret"));

        // Preserves existing encrypted key when apiKey is omitted.
        let updated = call(
            &app,
            &json!({
                "op":"saveMail",
                "enabled":true,
                "from":"codex.rs <noreply@codex.rs.demacia1314.icu>",
                "replyTo":""
            }),
            &root,
            "",
        )
        .unwrap();
        assert_eq!(updated["keyHint"], "re_****7890");

        // Test mail works and audits.
        let test_res = send_test_mail(&app, &root, &json!({"to":"ops@example.com"}))
            .await
            .unwrap();
        assert_eq!(test_res["ok"], true);
        {
            let log = sent.lock().unwrap();
            assert_eq!(log.len(), 1);
            assert_eq!(log[0].to, "ops@example.com");
            assert_eq!(log[0].from, "codex.rs <noreply@codex.rs.demacia1314.icu>");
            assert!(log[0].reply_to.is_empty());
            assert!(log[0].subject.contains("codex.rs"));
            assert!(log[0].text.contains("Resend"));
        }
        sent.lock().unwrap().clear();

        // Register requires valid email.
        let invite = call(&app, &json!({"op":"invite"}), &root, "").unwrap()["code"].clone();
        assert_eq!(
            call(
                &app,
                &json!({"op":"register","user":"alice","password":"oldpassword","label":"PC","invite":invite}),
                "",
                "1.1.1.1"
            )
            .unwrap_err(),
            EMAIL_REQUIRED
        );
        let session = call(
            &app,
            &json!({
                "op":"register",
                "user":"alice",
                "email":"Alice@Example.COM",
                "password":"oldpassword",
                "label":"PC",
                "invite":invite
            }),
            "",
            "1.1.1.1",
        )
        .unwrap();
        let token = session["token"].as_str().unwrap().to_owned();
        let sync_res = call(&app, &json!({"op":"sync"}), &token, "").unwrap();
        assert_eq!(sync_res["email"], "alice@example.com");

        // Unknown account returns 200 anti-enumeration without sending email.
        let ghost = request_reset(&app, &json!({"account":"nobody@example.com"}), "2.2.2.2")
            .await
            .unwrap();
        assert_eq!(ghost["sent"], true);
        assert!(sent.lock().unwrap().is_empty());

        // Real account can request reset using email (case-insensitive).
        let ok = request_reset(&app, &json!({"account":"ALICE@example.com"}), "1.1.1.1")
            .await
            .unwrap();
        assert_eq!(ok["sent"], true);
        assert_eq!(sent.lock().unwrap().len(), 1);
        let code = sent.lock().unwrap()[0].code.clone();
        assert_eq!(code.len(), 6);

        // Cooldown blocks immediate re-send.
        assert_eq!(
            request_reset(&app, &json!({"account":"alice@example.com"}), "1.1.1.1")
                .await
                .unwrap_err(),
            BUSY
        );

        // Wrong code fails and increments attempts.
        assert_eq!(
            confirm_reset(
                &app,
                &json!({"account":"alice","code":"000000","password":"newpassword123"}),
                "1.1.1.1"
            )
            .unwrap_err(),
            INVALID_RESET_CODE
        );

        // Right code resets password and revokes existing session immediately.
        let done = confirm_reset(
            &app,
            &json!({"account":"alice@example.com","code":code,"password":"newpassword123"}),
            "1.1.1.1",
        )
        .unwrap();
        assert_eq!(done["ok"], true);
        assert_eq!(done["user"], "alice");
        assert_eq!(call(&app, &json!({"op":"sync"}), &token, ""), Err(AUTH));

        // Code cannot be reused.
        assert_eq!(
            confirm_reset(
                &app,
                &json!({"account":"alice","code":code,"password":"anotherpassword"}),
                "1.1.1.1"
            )
            .unwrap_err(),
            INVALID_RESET_CODE
        );

        // Old password fails; new password logs in.
        assert!(
            call(
                &app,
                &json!({"op":"login","user":"alice","password":"oldpassword","label":"PC"}),
                "",
                "1.1.1.1"
            )
            .is_err()
        );
        let relogin = call(
            &app,
            &json!({"op":"login","user":"alice","password":"newpassword123","label":"PC"}),
            "",
            "1.1.1.1",
        )
        .unwrap();
        let tok2 = relogin["token"].as_str().unwrap().to_owned();

        // Bind/change email requires current password + verification code.
        assert!(
            request_bind_code(
                &app,
                &tok2,
                &json!({"email":"new@example.com","password":"wrongpassword"})
            )
            .await
            .is_err()
        );
        sent.lock().unwrap().clear();
        request_bind_code(
            &app,
            &tok2,
            &json!({"email":"new@example.com","password":"newpassword123"}),
        )
        .await
        .unwrap();
        let bind_code = sent.lock().unwrap()[0].code.clone();
        let bound = call(
            &app,
            &json!({"op":"setEmail","email":"new@example.com","code":bind_code}),
            &tok2,
            "",
        )
        .unwrap();
        assert_eq!(bound["email"], "new@example.com");
        assert_eq!(
            call(&app, &json!({"op":"sync"}), &tok2, "").unwrap()["email"],
            "new@example.com"
        );

        // Admin can override or clear a user's email.
        call(
            &app,
            &json!({"op":"setUserEmail","user":"alice","email":"ops-set@example.com"}),
            &root,
            "",
        )
        .unwrap();
        assert_eq!(
            call(&app, &json!({"op":"sync"}), &tok2, "").unwrap()["email"],
            "ops-set@example.com"
        );
    }

    #[tokio::test]
    async fn resend_failure_rolls_back_code_and_cooldown() {
        let (app, root) = boot_with_mailer(Mailer::Fail(Arc::new("Resend 403".into())));
        call(
            &app,
            &json!({
                "op":"saveMail",
                "enabled":true,
                "from":"noreply@example.com",
                "apiKey":"re_test_secret_1234567890"
            }),
            &root,
            "",
        )
        .unwrap();
        let invite = call(&app, &json!({"op":"invite"}), &root, "").unwrap()["code"].clone();
        call(
            &app,
            &json!({
                "op":"register",
                "user":"bob",
                "email":"bob@example.com",
                "password":"validpassword",
                "label":"PC",
                "invite":invite
            }),
            "",
            "1.1.1.1",
        )
        .unwrap();
        assert_eq!(
            request_reset(&app, &json!({"account":"bob"}), "1.1.1.1")
                .await
                .unwrap_err(),
            MAIL_SEND_FAILED
        );
        // Pending code and cooldown were cleared so retry is not stuck.
        let count: i64 = app
            .lock()
            .unwrap()
            .db
            .query_row("SELECT count(*) FROM email_codes", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 0);
        assert_eq!(
            request_reset(&app, &json!({"account":"bob"}), "1.1.1.1")
                .await
                .unwrap_err(),
            MAIL_SEND_FAILED
        );
    }
}
