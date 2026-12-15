//! Bounded, ephemeral relay for pinned messages. Bytes belong to the original
//! viewer object, not to a filename, account or globally addressable URL.
//! Dropping the subscription drops its uploads, queued files and downloads.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};

const CHUNK: usize = 240 * 1024;
const MIB: usize = 1024 * 1024;
const MAX_FILE: usize = 48 * MIB;
const PER_VIEWER: usize = 64 * MIB;
const GLOBAL: usize = 144 * MIB;
const IDLE: Duration = Duration::from_secs(120);
const LIFETIME: Duration = Duration::from_secs(15 * 60);
const REPLAY_WINDOW: Duration = Duration::from_secs(20 * 60);
const CONFLICT: Fail = (StatusCode::CONFLICT, "Attachment expired or changed");

#[derive(Default)]
pub(super) struct Budget {
    reserved: Arc<AtomicU64>,
    // Bounded tombstones prevent reuse after cancellation or a quick re-pin.
    recent: HashMap<(String, String), Instant>,
}

struct Reservation {
    reserved: Arc<AtomicU64>,
    bytes: u64,
}
impl Drop for Reservation {
    fn drop(&mut self) {
        self.reserved.fetch_sub(self.bytes, Relaxed);
    }
}

impl Budget {
    pub(super) fn usage(&self) -> (u64, usize) {
        (self.reserved.load(Relaxed), GLOBAL)
    }
    fn reserve(&mut self, source: &str, id: &str, total: usize) -> Result<Reservation> {
        let key = (source.to_owned(), id.to_owned());
        if self.recent.contains_key(&key) {
            return Err(CONFLICT);
        }
        // Reserve the declared size but allocate only the chunks received.
        // The minimum charge bounds metadata even for one-byte attachments.
        let bytes = total.max(2 * MIB) as u64;
        if self.recent.len() >= 4096 || self.reserved.load(Relaxed) + bytes > GLOBAL as u64 {
            return Err(BUSY);
        }
        self.recent.insert(key, Instant::now());
        self.reserved.fetch_add(bytes, Relaxed);
        Ok(Reservation {
            reserved: self.reserved.clone(),
            bytes,
        })
    }
}

enum Stage {
    Uploading(Sha256),
    Queued,
    Delivered { next: usize },
}

struct File {
    _reservation: Reservation,
    total: usize,
    chunks: Vec<Vec<u8>>,
    stage: Stage,
    started: Instant,
    touched: Instant,
}

impl File {
    fn active(&self) -> bool {
        self.touched.elapsed() < IDLE && self.started.elapsed() < LIFETIME
    }
    fn received(&self) -> usize {
        (self.chunks.len() * CHUNK).min(self.total)
    }
    fn append(&mut self, offset: usize, bytes: Vec<u8>) -> Result<V> {
        let expected = self.received();
        let Stage::Uploading(hash) = &mut self.stage else {
            return Err(CONFLICT);
        };
        if offset == expected {
            hash.update(&bytes);
            self.chunks.push(bytes);
        } else if offset + bytes.len() != expected || self.chunks.last() != Some(&bytes) {
            // A lost reply may retry exactly the last block, never rewrite it.
            return Err(CONFLICT);
        }
        self.touched = Instant::now();
        Ok(json!({"offset":self.received(), "complete":self.received()==self.total}))
    }
    fn queue(&mut self, meta: &V) -> Result<()> {
        let Stage::Uploading(hash) = &self.stage else {
            return Err(CONFLICT);
        };
        if self.received() != self.total
            || meta["size"].as_u64() != Some(self.total as u64)
            || meta["sha256"] != format!("{:x}", hash.clone().finalize())
        {
            return Err(CONFLICT);
        }
        self.stage = Stage::Queued;
        self.touched = Instant::now();
        Ok(())
    }
    fn read(&mut self, offset: usize) -> Result<V> {
        let Stage::Delivered { next } = &mut self.stage else {
            return Err(DENY);
        };
        let bytes = self.chunks.get(offset / CHUNK).ok_or(BAD)?;
        let end = offset + bytes.len();
        if offset != *next && end != *next {
            return Err(CONFLICT);
        }
        *next = end;
        self.touched = Instant::now();
        let mut response = json!({"offset":end,"total":self.total,"complete":end==self.total});
        response["data"] = V::String(STANDARD.encode(bytes));
        Ok(response)
    }
}

fn file_id(body: &V) -> Result<&str> {
    field(body, "id", 32).and_then(|id| {
        if id.len() == 32 && id.bytes().all(|b| matches!(b,b'0'..=b'9' | b'a'..=b'f')) {
            Ok(id)
        } else {
            Err(BAD)
        }
    })
}

fn offset(body: &V) -> Result<usize> {
    body["offset"]
        .as_u64()
        .filter(|&n| n < MAX_FILE as u64 && n.is_multiple_of(CHUNK as u64))
        .map(|n| n as usize)
        .ok_or(BAD)
}

#[derive(Default)]
pub(super) struct Inbox(HashMap<String, File>);

impl Inbox {
    fn upload(&mut self, budget: &mut Budget, source: &str, id: &str, body: &V) -> Result<V> {
        let offset = offset(body)?;
        let total = body["total"]
            .as_u64()
            .filter(|&n| n > offset as u64 && n <= MAX_FILE as u64)
            .ok_or(BAD)? as usize;
        let size = CHUNK.min(total - offset);
        let data = body["data"]
            .as_str()
            .filter(|s| s.len() == 4 * size.div_ceil(3))
            .ok_or(BAD)?;
        let bytes = STANDARD.decode(data).map_err(|_| BAD)?;
        if bytes.len() != size {
            return Err(BAD);
        }
        if let Some(file) = self.0.get_mut(id) {
            if file.total != total {
                return Err(CONFLICT);
            }
            return file.append(offset, bytes);
        }
        if offset != 0 {
            return Err(CONFLICT);
        }
        if self.0.len() >= 3 || self.0.values().map(|f| f.total).sum::<usize>() + total > PER_VIEWER
        {
            return Err(BUSY);
        }
        let file = File {
            _reservation: budget.reserve(source, id, total)?,
            total,
            chunks: Vec::with_capacity(total.div_ceil(CHUNK)),
            stage: Stage::Uploading(Sha256::new()),
            started: Instant::now(),
            touched: Instant::now(),
        };
        self.0
            .entry(id.to_owned())
            .or_insert(file)
            .append(offset, bytes)
    }
}

pub(super) fn request(h: &mut Hub, me: &Identity, b: &V, op: &str) -> Result<V> {
    if me.admin {
        return Err(DENY);
    }
    let id = file_id(b)?;
    let pin = subscriptions::pin(b)?;
    let (source, target) = match (op, b.get("source"), b.get("device")) {
        ("upload" | "discard", None, Some(_)) => (me.id.as_str(), field(b, "device", 32)?),
        ("download" | "discard", Some(_), None) => (field(b, "source", 32)?, me.id.as_str()),
        _ => return Err(BAD),
    };
    if op == "upload" && b["offset"] == 0 {
        h.limit(format!("transfer-start:{source}"), 24)?;
    }
    let inbox = subscriptions::inbox(&h.db, &mut h.live, source, target, pin)?;
    inbox.0.retain(|_, f| f.active());
    let result = match op {
        "upload" => inbox.upload(&mut h.files, source, id, b)?,
        "download" => inbox.0.get_mut(id).ok_or(DENY)?.read(offset(b)?)?,
        "discard" => {
            inbox.0.remove(id);
            json!({})
        }
        _ => return Err(BAD),
    };
    // A large upload can temporarily own the client's transport loop.
    if let Some(p) = h.live.get_mut(&me.id) {
        p.seen = now();
    }
    Ok(result)
}

pub(super) fn queue(peer: &mut Live, source: &str, b: &V, pin: &str) -> Result<()> {
    let action = &b["action"];
    let Some(meta) = action.get("attachment") else {
        return Ok(());
    };
    if pin.is_empty() || b["pin"] != pin || action["kind"] != "message" {
        return Err(DENY);
    }
    let id = file_id(meta)?;
    let name = field(meta, "name", 255)?;
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    if name.trim().is_empty()
        || name.ends_with([' ', '.'])
        || name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
        || name
            .chars()
            .any(|c| matches!(c,'\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        || matches!(
            stem.as_str(),
            "CON" | "NUL" | "PRN" | "AUX" | "CONIN$" | "CONOUT$"
        )
        || ["COM", "LPT"].iter().any(|prefix| {
            stem.strip_prefix(prefix)
                .is_some_and(|n| n.chars().count() == 1 && "123456789¹²³".contains(n))
        })
    {
        return Err(BAD);
    }
    peer.watchers
        .get_mut(source)
        .and_then(|v| v.inbox.0.get_mut(id))
        .filter(|f| f.active())
        .ok_or(CONFLICT)?
        .queue(meta)
}

pub(super) fn deliver(watchers: &mut BTreeMap<String, subscriptions::Viewer>, p: &Pending) -> bool {
    let Some(meta) = p.action.get("attachment") else {
        return true;
    };
    let Some(file) = watchers
        .get_mut(&p.source)
        .and_then(|v| v.inbox.0.get_mut(meta["id"].as_str()?))
        .filter(|f| f.active())
    else {
        return false;
    };
    match file.stage {
        Stage::Uploading(_) => false,
        Stage::Queued => {
            file.stage = Stage::Delivered { next: 0 };
            file.touched = Instant::now();
            true
        }
        // An unacknowledged redelivery must not rewind an ongoing download.
        Stage::Delivered { .. } => true,
    }
}

pub(super) fn collect(h: &mut Hub) {
    h.files.recent.retain(|_, t| t.elapsed() < REPLAY_WINDOW);
    let hosts: Vec<_> = h
        .live
        .iter()
        .filter(|(_, t)| !t.watchers.is_empty())
        .map(|(id, _)| id.clone())
        .collect();
    for target in hosts {
        subscriptions::prune(h, &target);
        if let Some(peer) = h.live.get_mut(&target) {
            for viewer in peer.watchers.values_mut() {
                viewer.inbox.0.retain(|_, f| f.active());
            }
        }
    }
}
