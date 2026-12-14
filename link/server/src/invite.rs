use super::*;
use hmac::{Hmac, Mac};
use rand::Rng;
use std::io::{self, Write};

const ALPHABET: &[u8; 32] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";
const GONE: Fail = (StatusCode::CONFLICT, "Invitation no longer active");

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
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.key).expect("fixed-length HMAC key");
        mac.update(code.to_ascii_uppercase().as_bytes());
        format!("{:x}", mac.finalize().into_bytes())
    }
    pub fn manage(&self, db: &mut Connection, user: &str, b: &V, op: &str) -> Result<V> {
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
