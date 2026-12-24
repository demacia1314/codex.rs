use super::*;
use hmac::{Hmac, Mac};
use rand::Rng;
use ring::aead::{Aad, CHACHA20_POLY1305, LessSafeKey, Nonce, UnboundKey};
use std::io::{self, Write};

const ALPHABET: &[u8; 32] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";
const GONE: Fail = (StatusCode::CONFLICT, "Invitation no longer active");
const NO_COPY: Fail = (StatusCode::CONFLICT, "Invitation not recoverable");
const MISMATCH: Fail = (StatusCode::CONFLICT, "Invitation does not match");

// Existing IDs are one-way digests. Only entries issued or explicitly
// supplied by an operator after this migration can have encrypted material.
pub fn init(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS invite_vault(
         id TEXT PRIMARY KEY REFERENCES invites(code) ON DELETE CASCADE,
         nonce BLOB NOT NULL UNIQUE CHECK(length(nonce)=12),
         sealed BLOB NOT NULL CHECK(length(sealed)=20)
         ) WITHOUT ROWID;",
    )
    .map_err(sql)
}

pub(super) struct Codes {
    key: [u8; 32],
    attempts: HashMap<String, (Instant, u8)>,
}

impl Codes {
    // A short code has too little entropy for an unkeyed database digest.
    // Keep the key separate from SQLite, including its backups and admin exports.
    pub fn open() -> io::Result<Self> {
        use std::fs::{self, OpenOptions};
        let path = "invite.key";
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(path) {
            Ok(mut file) => {
                let key: [u8; 32] = OsRng.r#gen();
                file.write_all(&key)?;
                file.sync_all()?;
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
        let key = fs::read(path)?
            .try_into()
            .map_err(|_| io::Error::from(io::ErrorKind::InvalidData))?;
        Ok(Self {
            key,
            attempts: HashMap::new(),
        })
    }
    #[cfg(test)]
    pub fn test() -> Self {
        Self {
            key: [17; 32],
            attempts: HashMap::new(),
        }
    }
    pub fn throttle(&mut self, ip: &str) -> Result<()> {
        // Bound the table even if a proxy supplies many distinct IPs.
        if self.attempts.len() >= 2048 {
            self.attempts
                .retain(|_, (t, _)| t.elapsed().as_secs() < 3600);
            if self.attempts.len() >= 2048 {
                return Err(BUSY);
            }
        }
        let slot = self
            .attempts
            .entry(ip.to_owned())
            .or_insert((Instant::now(), 0));
        if slot.0.elapsed().as_secs() >= 3600 {
            *slot = (Instant::now(), 0);
        }
        if slot.1 >= 24 {
            return Err(BUSY);
        }
        slot.1 += 1;
        Ok(())
    }
    pub fn digest(&self, code: &str) -> String {
        if code.len() != 4 {
            // Keep 24-character invitations from earlier releases valid until expiry.
            return hash(code);
        }
        format!("{:x}", self.short_mac(code).finalize().into_bytes())
    }

    fn short_mac(&self, code: &str) -> Hmac<Sha256> {
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.key).expect("fixed-length HMAC key");
        mac.update(code.to_ascii_uppercase().as_bytes());
        mac
    }

    fn vault_key(&self) -> Result<LessSafeKey> {
        // The master key is random. The domain label is disjoint from the
        // four-byte HMAC inputs used for the unchanged registration index.
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.key).map_err(|_| DB)?;
        mac.update(b"codex-link/invite-vault/chacha20-poly1305/v1");
        UnboundKey::new(&CHACHA20_POLY1305, &mac.finalize().into_bytes())
            .map(LessSafeKey::new)
            .map_err(|_| DB)
    }

    // Reuse the deployment's random master secret, never an invitation
    // digest or a password hash. Each owner has a separate encryption key.
    pub(super) fn model_key(&self, owner: &str) -> Result<LessSafeKey> {
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.key).map_err(|_| DB)?;
        mac.update(b"codex-link/model-settings/chacha20-poly1305/v1\0");
        mac.update(owner.as_bytes());
        UnboundKey::new(&CHACHA20_POLY1305, &mac.finalize().into_bytes())
            .map(LessSafeKey::new)
            .map_err(|_| DB)
    }

    pub(super) fn mail_key(&self) -> Result<LessSafeKey> {
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.key).map_err(|_| DB)?;
        mac.update(b"codex-link/mail-config/chacha20-poly1305/v1");
        UnboundKey::new(&CHACHA20_POLY1305, &mac.finalize().into_bytes())
            .map(LessSafeKey::new)
            .map_err(|_| DB)
    }

    pub(super) fn email_code_mac(
        &self,
        purpose: &str,
        owner: &str,
        email: &str,
        salt: &str,
        code: &str,
    ) -> Hmac<Sha256> {
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.key).expect("fixed-length HMAC key");
        mac.update(b"codex-link/email-code/v1\0");
        mac.update(purpose.as_bytes());
        mac.update(b"\0");
        mac.update(owner.as_bytes());
        mac.update(b"\0");
        mac.update(email.as_bytes());
        mac.update(b"\0");
        mac.update(salt.as_bytes());
        mac.update(b"\0");
        mac.update(code.as_bytes());
        mac
    }

    fn store(&self, db: &Connection, id: &str, code: &str) -> Result<()> {
        let mut nonce = [0u8; 12];
        OsRng.try_fill_bytes(&mut nonce).map_err(|_| DB)?;
        let mut sealed = code.as_bytes().to_vec();
        self.vault_key()?
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(id.as_bytes()),
                &mut sealed,
            )
            .map_err(|_| DB)?;
        // Never overwrite an existing ciphertext or create a grant. A save
        // only attaches a verified copy to an existing registration digest.
        let n = db
            .execute(
                "INSERT INTO invite_vault(id,nonce,sealed)
             SELECT code,?,? FROM invites WHERE code=? ON CONFLICT(id) DO NOTHING",
                params![nonce.as_slice(), sealed, id],
            )
            .map_err(sql)?;
        if n != 1 {
            return Err((
                StatusCode::CONFLICT,
                "Invitation unavailable or already saved",
            ));
        }
        Ok(())
    }

    fn copy(&self, db: &Connection, id: &str) -> Result<String> {
        let (nonce, mut sealed) = db
            .query_row(
                "SELECT nonce,sealed FROM invite_vault WHERE id=?",
                [id],
                |row| Ok((row.get::<_, Vec<u8>>(0)?, row.get::<_, Vec<u8>>(1)?)),
            )
            .optional()
            .map_err(sql)?
            .ok_or(NO_COPY)?;
        let clear = self
            .vault_key()?
            .open_in_place(
                Nonce::try_assume_unique_for_key(&nonce).map_err(|_| NO_COPY)?,
                Aad::from(id.as_bytes()),
                &mut sealed,
            )
            .map_err(|_| NO_COPY)?;
        let code = std::str::from_utf8(clear).map_err(|_| NO_COPY)?;
        if code.len() != 4 || self.digest(code) != id {
            return Err(NO_COPY);
        }
        Ok(code.to_owned())
    }

    fn recover(&self, db: &mut Connection, user: &str, b: &V, op: &str) -> Result<V> {
        let id = field(b, "id", 64)?;
        if id.len() != 64 || !id.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err(BAD);
        }
        let tx = db.transaction().map_err(sql)?;
        let result = if op == "save_invite" {
            let code = field(b, "code", 4)?.to_ascii_uppercase();
            if code.len() != 4 || !code.bytes().all(|c| ALPHABET.contains(&c)) {
                return Err(BAD);
            }
            let mut expected = [0u8; 32];
            for (i, byte) in expected.iter_mut().enumerate() {
                *byte = u8::from_str_radix(&id[i * 2..i * 2 + 2], 16).map_err(|_| BAD)?;
            }
            self.short_mac(&code)
                .verify_slice(&expected)
                .map_err(|_| MISMATCH)?;
            self.store(&tx, id, &code)?;
            json!({})
        } else {
            json!({"code":self.copy(&tx,id)?})
        };
        audit(&tx, user, op, &id[..12])?;
        tx.commit().map_err(sql)?;
        Ok(result)
    }

    pub fn manage(&self, db: &mut Connection, user: &str, b: &V, op: &str) -> Result<V> {
        if matches!(op, "copy_invite" | "save_invite") {
            return self.recover(db, user, b, op);
        }
        let until = if op == "cancel" {
            Some(0)
        } else {
            expiry(b, now(), op == "invite")?
        };
        let tx = db.transaction().map_err(sql)?;
        let out = if op == "invite" {
            let mut issued = None;
            for _ in 0..32 {
                let code: String = (0..4)
                    .map(|_| ALPHABET[OsRng.gen_range(0..ALPHABET.len())] as char)
                    .collect();
                let id = self.digest(&code);
                let inserted = tx.execute("INSERT INTO invites(code,expires,used) VALUES(?,?,NULL) ON CONFLICT(code) DO NOTHING",params![id,until]).map_err(sql)?;
                if inserted == 1 {
                    self.store(&tx, &id, &code)?;
                    issued = Some(json!({"code":code,"id":id,"expires":until}));
                    break;
                }
            }
            issued.ok_or(BUSY)?
        } else {
            // Leave revoked digests reserved. No new invitation can revive an old code.
            if tx.execute("UPDATE invites SET expires=? WHERE code=? AND used IS NULL AND (expires IS NULL OR expires>unixepoch())",
                params![until,field(b,"code",64)?]).map_err(sql)? != 1 {
                return Err(GONE);
            }
            json!({"expires":until})
        };
        let note = until.map_or_else(|| "never".to_owned(), |s| s.to_string());
        audit(&tx, user, op, &note)?;
        tx.commit().map_err(sql)?;
        Ok(out)
    }
}

fn expiry(b: &V, now: i64, allow_default: bool) -> Result<Option<i64>> {
    match (b.get("neverExpires"), b.get("ttlSeconds")) {
        (Some(V::Bool(true)), None) => Ok(None),
        (None, None) if allow_default => Ok(Some(now + 86400)),
        (None | Some(V::Bool(false)), Some(ttl)) => {
            let seconds = ttl
                .as_i64()
                .filter(|s| (60..=3_153_600_000).contains(s))
                .ok_or(BAD)?;
            Ok(Some(now + seconds))
        }
        _ => Err(BAD),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (Hub, Identity) {
        let db = Connection::open_in_memory().unwrap();
        crate::init(&db).unwrap();
        let h = Hub {
            db,
            live: Default::default(),
            rate: Default::default(),
            cooldown: Default::default(),
            seq: 0,
            invitations: Codes::test(),
            files: Default::default(),
        };
        let admin = Identity {
            user: "operator".into(),
            id: "test".into(),
            admin: true,
        };
        (h, admin)
    }

    #[test]
    fn only_valid_admin_sessions_can_recover_codes_and_save_limit_spans_sessions() {
        let (h, _) = setup();
        let (first, other, member) = (key(), key(), key());
        h.db.execute(
            "INSERT INTO users(name,pass,admin) VALUES('operator','dummy',1),('member','dummy',0)",
            [],
        )
        .unwrap();
        h.db.execute("INSERT INTO devices VALUES ('a','operator','pc',?,unixepoch()+300),('b','operator','pc',?,unixepoch()+300),('c','member','pc',?,unixepoch()+300)",
           params![hash(&first),hash(&other),hash(&member)]).unwrap();
        let app = App::new(h.db, h.invitations);
        let issued = call(&app, &json!({"op":"invite"}), &first, "").unwrap();
        let copy = json!({"op":"copy_invite","id":issued["id"]});
        assert_eq!(call(&app, &copy, "", ""), Err(AUTH));
        assert_eq!(call(&app, &copy, &member, ""), Err(DENY));
        assert_eq!(
            call(&app, &copy, &first, "").unwrap()["code"],
            issued["code"]
        );
        let save = json!({"op":"save_invite","id":issued["id"],"code":issued["code"]});
        assert_eq!(call(&app, &save, &member, ""), Err(DENY));
        for _ in 0..10 {
            assert_eq!(
                call(&app, &save, &first, "").unwrap_err().0,
                StatusCode::CONFLICT
            );
        }
        assert_eq!(call(&app, &save, &other, ""), Err(BUSY));
        app.lock()
            .unwrap()
            .db
            .execute("UPDATE users SET disabled=1 WHERE name='operator'", [])
            .unwrap();
        assert_eq!(call(&app, &copy, &first, ""), Err(AUTH));
    }

    #[test]
    fn issuing_and_copying_are_atomic_and_admin_only() {
        let (mut h, admin) = setup();
        let user = Identity {
            user: "member".into(),
            id: "other".into(),
            admin: false,
        };
        let offer = manage(&mut h, &admin, &json!({}), "invite").unwrap();
        let id = offer["id"].as_str().unwrap();
        let code = offer["code"].as_str().unwrap();
        let copy = json!({"id":id});
        assert_eq!(manage(&mut h, &user, &copy, "copy_invite"), Err(DENY));
        assert_eq!(manage(&mut h, &user, &offer, "save_invite"), Err(DENY));
        let dashboard = manage(&mut h, &admin, &json!({}), "admin").unwrap();
        assert_eq!(
            dashboard["invites"][0],
            json!([id, offer["expires"], null, true])
        );
        assert_eq!(
            manage(&mut h, &admin, &copy, "copy_invite").unwrap(),
            json!({"code":code})
        );
        let (actor, target): (String, String) =
            h.db.query_row(
                "SELECT actor,target FROM audit WHERE event='copy_invite'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(actor, "operator");
        assert_eq!(target, &id[..12]);
        assert_eq!(h.invitations.digest(code), id);
        h.db.execute_batch("DROP TABLE audit").unwrap();
        assert_eq!(manage(&mut h, &admin, &copy, "copy_invite"), Err(DB));
        assert_eq!(manage(&mut h, &admin, &json!({}), "invite"), Err(DB));
        for query in [
            "SELECT count(*) FROM invites",
            "SELECT count(*) FROM invite_vault",
        ] {
            assert_eq!(
                h.db.query_row(query, [], |r| r.get::<_, i64>(0)).unwrap(),
                1
            );
        }
    }

    #[test]
    fn digest_only_migration_requires_the_original_code_and_preserves_state() {
        let (mut h, admin) = setup();
        h.db.execute_batch("DROP TABLE invite_vault").unwrap();
        let id = h.invitations.digest("F456");
        let legacy = h.invitations.digest("legacy-24-character-code");
        h.db.execute(
            "INSERT INTO invites VALUES (?,NULL,NULL),(?,0,NULL)",
            params![id, legacy],
        )
        .unwrap();
        init(&h.db).unwrap();
        init(&h.db).unwrap();
        let before = manage(&mut h, &admin, &json!({}), "admin").unwrap();
        assert_eq!(before["invites"][0], json!([id, null, null, false]));
        assert_eq!(before["invites"][1], json!([legacy, 0, null, false]));
        assert_eq!(
            manage(&mut h, &admin, &json!({"id":id}), "copy_invite"),
            Err(NO_COPY)
        );
        for bad in [
            "B234",
            "F45",
            "F4567",
            "O0I1",
            "中文",
            "legacy-24-character-code",
        ] {
            assert!(manage(&mut h, &admin, &json!({"id":id,"code":bad}), "save_invite").is_err());
        }
        let save = json!({"id":id,"code":"f456"});
        assert_eq!(
            manage(&mut h, &admin, &save, "save_invite").unwrap(),
            json!({})
        );
        assert!(manage(&mut h, &admin, &save, "save_invite").is_err());
        let after = manage(&mut h, &admin, &json!({}), "admin").unwrap();
        assert_eq!(after["invites"][0], json!([id, null, null, true]));
        assert_eq!(after["invites"][1], before["invites"][1]);
        assert!(!after.to_string().contains("F456"));
        for (expiry, used) in [
            (None, None),
            (Some(0), None),
            (Some(1234), None),
            (None, Some("member")),
        ] {
            h.db.execute(
                "UPDATE invites SET expires=?,used=? WHERE code=?",
                params![expiry, used, id],
            )
            .unwrap();
            assert_eq!(
                manage(&mut h, &admin, &json!({"id":id}), "copy_invite").unwrap(),
                json!({"code":"F456"})
            );
            let saved: (Option<i64>, Option<String>) =
                h.db.query_row(
                    "SELECT expires,used FROM invites WHERE code=?",
                    [&id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .unwrap();
            assert_eq!(saved, (expiry, used.map(String::from)));
        }
    }

    #[test]
    fn vault_rejects_modified_rows_and_wrong_keys() {
        let (mut h, admin) = setup();
        let a = manage(&mut h, &admin, &json!({}), "invite").unwrap();
        let b = manage(&mut h, &admin, &json!({}), "invite").unwrap();
        let id = a["id"].as_str().unwrap();
        let other = b["id"].as_str().unwrap();
        let mut wrong_key = Codes::test();
        wrong_key.key[0] ^= 1;
        assert_eq!(wrong_key.copy(&h.db, id), Err(NO_COPY));
        // Keep nonce + ciphertext intact and change only the associated digest.
        h.db.execute("DELETE FROM invite_vault WHERE id=?", [other])
            .unwrap();
        h.db.execute(
            "UPDATE invite_vault SET id=? WHERE id=?",
            params![other, id],
        )
        .unwrap();
        assert_eq!(h.invitations.copy(&h.db, other), Err(NO_COPY));
        h.db.execute(
            "UPDATE invite_vault SET id=?,sealed=zeroblob(20) WHERE id=?",
            params![id, other],
        )
        .unwrap();
        assert_eq!(h.invitations.copy(&h.db, id), Err(NO_COPY));
    }
}
