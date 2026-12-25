use super::*;
use crate::config::continuity;
use serde_json::{Value as V, json};
use sha2::{Digest, Sha256};

mod projects;

const FILE: &str = "device-link.dpapi";
pub fn init() -> codex_link::Link {
    let session = if cfg!(any(test, feature = "ui-smoke")) {
        V::Null
    } else {
        continuity::read(FILE).unwrap_or_default()
    };
    codex_link::Link::new(session, false)
}
fn scope(c: &Chat) -> String {
    let a = &c.active;
    format!(
        "{:x}",
        Sha256::digest(format!("{}\0{}\0{}\0{}", a.id, a.cwd, c.turn, a.updated))
    )
}

fn provider_cloud_document(settings: &Settings) -> V {
    json!({
        "version": 1,
        "providers": settings.providers,
        "strategy": serde_json::to_value(&settings.strategy).unwrap_or_else(|_| json!("Priority")),
        "pool": settings.pool,
        "model": settings.model,
    })
}

fn provider_from_cloud(current: &Settings, document: &V) -> Option<Settings> {
    if document["version"] != 1 {
        return None;
    }
    let providers = serde_json::from_value(document["providers"].clone()).ok()?;
    let strategy = serde_json::from_value(document["strategy"].clone()).ok()?;
    let pool = document["pool"].as_bool()?;
    let model = document["model"].as_str()?.to_owned();
    let mut next = current.clone();
    next.providers = providers;
    next.strategy = strategy;
    next.pool = pool;
    next.model = model;
    Some(next)
}

fn account_cloud_document(session: &crate::config::accounts::Session) -> V {
    let accounts = session
        .profiles
        .iter()
        .filter_map(|(id, label)| {
            uuid::Uuid::try_parse(id).ok()?;
            Some(json!({"id":id,"label":label,"kind":"chatgpt"}))
        })
        .collect::<Vec<_>>();
    json!({"version":1,"accounts":accounts})
}

#[derive(Default)]
pub(super) struct CloudSync {
    revision: u64,
    hash: String,
    failed_hash: Option<String>,
    pending_hash: String,
    loaded: bool,
    reading: bool,
    writing: bool,
    failures: u32,
    retry_at: Option<Instant>,
}

impl CloudSync {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn failed(&mut self, retry_after: Option<u64>, conflict: bool) {
        self.failures = self.failures.saturating_add(1);
        let secs = retry_after
            .unwrap_or_else(|| (5u64 << self.failures.saturating_sub(1).min(5)).min(300));
        self.retry_at = Some(Instant::now() + Duration::from_secs(secs));
        if self.writing {
            self.writing = false;
            if conflict {
                self.pending_hash.clear();
                self.failed_hash = None;
                self.loaded = false;
            } else if !self.pending_hash.is_empty() {
                self.failed_hash = Some(std::mem::take(&mut self.pending_hash));
            }
        } else {
            self.reading = false;
            self.loaded = false;
        }
    }

    fn succeeded(&mut self, revision: u64) -> bool {
        self.failures = 0;
        self.retry_at = None;
        self.failed_hash = None;
        if self.writing {
            self.revision = revision;
            self.hash = std::mem::take(&mut self.pending_hash);
            self.writing = false;
            return true;
        }
        self.reading = false;
        self.loaded = true;
        self.revision = revision;
        false
    }

    fn can_run(&self, now: Instant) -> bool {
        !self.reading && !self.writing && self.retry_at.is_none_or(|at| now >= at)
    }

    fn step(
        &mut self,
        devices: &mut codex_link::Link,
        ctx: &Context,
        section: &str,
        now: Instant,
        document: impl FnOnce() -> V,
    ) {
        if !devices.is_online() || !self.can_run(now) {
            return;
        }
        let remote_newer = self.loaded
            && devices
                .config_revision(section)
                .is_some_and(|rev| rev > self.revision);
        if !self.loaded || remote_newer {
            self.reading = devices.config_read(ctx, section);
            return;
        }
        let doc = document();
        let hash = doc.to_string();
        if hash == self.hash {
            self.failed_hash = None;
            return;
        }
        if self.failed_hash.as_deref() == Some(hash.as_str()) {
            return;
        }
        if devices.config_write(ctx, section, self.revision, doc) {
            self.pending_hash = hash;
            self.writing = true;
        }
    }
}
fn approval(c: &Chat) -> Option<(String, String)> {
    let r = c.approvals.front()?;
    if !matches!(
        r["method"].as_str()?,
        "item/commandExecution/requestApproval" | "item/fileChange/requestApproval"
    ) {
        return None;
    }
    let p = &r["params"];
    let request = p["command"].as_str().or_else(|| p["reason"].as_str())?;
    if request.len() > 2500 {
        return None;
    }
    Some((
        format!("{:x}", Sha256::digest(r.to_string())),
        request.into(),
    ))
}
// Keep a complete UTF-8 suffix within both budgets. Count only the payload
// of a JSON string. Delimiters, attachments and flags are charged separately.
fn text_suffix(text: &str, raw: usize, mut wire: usize) -> (&str, usize) {
    let mut start = text.len();
    for (at, ch) in text.char_indices().rev() {
        if text.len() - at > raw {
            break;
        }
        let cost = match ch {
            '"' | '\\' | '\n' | '\r' | '\t' | '\u{08}' | '\u{0c}' => 2,
            '\0'..='\u{1f}' => 6,
            _ => ch.len_utf8(),
        };
        let Some(left) = wire.checked_sub(cost) else {
            break;
        };
        wire = left;
        start = at;
    }
    (&text[start..], wire)
}

const THREAD_LIMIT: usize = 24;

fn visible_history(c: &Chat) -> impl Iterator<Item = &Thread> {
    c.history.iter().take(THREAD_LIMIT).filter(|t| {
        !t.id.is_empty()
            && !(c.temporary && t.id == c.active.id)
            && !c
                .background
                .iter()
                .any(|d| d.temporary && d.active.id == t.id)
    })
}

fn title_row(t: &Thread) -> V {
    json!({"id":t.id,"title":t.title.chars().take(70).collect::<String>()})
}

fn thread_list(c: &Chat) -> Vec<V> {
    visible_history(c).map(title_row).collect()
}

// Compute once before borrowing any background document. A document swap
// temporarily parks the foreground thread outside the collection. Only a
// controller gets task badges and already-open work beyond the recent list.
fn controlled_threads(c: &Chat) -> V {
    use crate::chat::Outcome::*;
    let mut rows = Vec::with_capacity(THREAD_LIMIT);
    let mut ids = std::collections::HashSet::with_capacity(THREAD_LIMIT);
    let open = std::iter::once((&c.active, c.temporary, c.link_loading, true)).chain(
        c.background
            .iter()
            .map(|d| (&d.active, d.temporary, d.link_loading, d.link_hold)),
    );
    let mut tasks: Vec<_> = open
        .filter_map(|(t, private, loading, held)| {
            if private || loading || t.id.is_empty() || c.managing(&t.id) {
                return None;
            }
            let priority = match c.outcome(&t.id) {
                _ if t.id == c.active.id => 0,
                Some(Review) => 1,
                Some(Running) => 2,
                Some(Queued) => 3,
                _ if held => 4,
                _ => return None,
            };
            Some((priority, std::cmp::Reverse(t.updated), &t.id, t))
        })
        .collect();
    // Background documents move as they receive events. Keep the menu stable
    // across those moves and avoid publishing a fresh snapshot just for order.
    tasks.sort_unstable_by_key(|&(priority, updated, id, _)| (priority, updated, id));
    for t in tasks
        .into_iter()
        .map(|(_, _, _, t)| t)
        .chain(visible_history(c))
    {
        if !ids.insert(&t.id) {
            continue;
        }
        let mut row = title_row(t);
        if !t.forked_from.is_empty() {
            row["parent"] = json!(t.forked_from);
        }
        if let Some(state) = c.outcome(&t.id) {
            row["state"] = match state {
                Running => "running",
                Review => "review",
                Queued => "queued",
                Finished => "finished",
                Error => "failed",
            }
            .into();
        }
        if let Some(phase) = c.thread_phase(&t.id) {
            row["phase"] = json!(format!("{phase:?}"));
        }
        rows.push(row);
        if rows.len() == THREAD_LIMIT {
            break;
        }
    }
    let order = codex_link::thread_order(rows.iter().map(|row| {
        (
            row["id"].as_str().unwrap_or_default(),
            row["parent"].as_str().unwrap_or_default(),
        )
    }));
    V::Array(
        order
            .into_iter()
            .map(|(index, depth)| {
                let mut row = rows[index].take();
                row.as_object_mut().unwrap().remove("parent");
                if depth > 0 {
                    row["depth"] = json!(depth);
                }
                row
            })
            .collect(),
    )
}

fn snapshot(c: &Chat) -> V {
    let mut view = transcript(c);
    view["threads"] = V::Array(thread_list(c));
    view
}
fn transcript(c: &Chat) -> V {
    let mut remaining = 16000;
    let mut encoded = 35000usize;
    let mut rows = Vec::new();
    for entry in c
        .entries
        .iter()
        .rev()
        .filter(|r| {
            r.activity.is_none()
                && !r.summary
                && (r.end.is_some() || !r.body.trim().is_empty() || (r.user && !r.media.is_empty()))
        })
        .take(36)
    {
        // A child activity otherwise contains just raw model and thread IDs.
        let named;
        let terminal = entry.end.map(|end| {
            let kind = match end {
                crate::chat::TurnEnd::Interrupted => "interrupted",
                crate::chat::TurnEnd::Failed => "failed",
                crate::chat::TurnEnd::MissingReply => "missing",
            };
            (kind, conversation::turn_title(end))
        });
        // Keep failure details and local paths on the host. Older clients
        // display the fallback text and newer ones localize the status.
        let body = if let Some((_, title)) = terminal {
            title
        } else if entry.agent_slot.is_some() {
            named = format!("{}\n{}", entry.label, entry.body);
            &named
        } else {
            &entry.body
        };
        let mut row = json!({"text":"","user":entry.user});
        if entry.user && !entry.media.is_empty() {
            // A remote thumbnail needs a name, never a local directory, data URI or URL.
            let files: Vec<_> = entry
                .media
                .iter()
                .take(crate::media::MAX_ATTACHMENTS)
                .map(|path| {
                    if !crate::media::local_path(path) {
                        return tr("图片", "Image").to_owned();
                    }
                    let name = crate::theme::file_name(path);
                    if name.chars().count() > 96 {
                        let tail = name
                            .char_indices()
                            .rev()
                            .nth(15)
                            .map_or(name.len(), |(i, _)| i);
                        format!(
                            "{}…{}",
                            name.chars().take(79).collect::<String>(),
                            &name[tail..]
                        )
                    } else {
                        name.to_owned()
                    }
                })
                .collect();
            row["files"] = json!(files);
        }
        if terminal.is_none()
            && !entry.turn_id.is_empty()
            && entry.turn_id.len() <= 128
            && entry.label.is_empty()
            && entry.agent_slot.is_none()
        {
            row["turnId"] = json!(entry.turn_id);
        }
        if let Some((kind, _)) = terminal {
            row["kind"] = kind.into();
            if kind == "failed"
                && let Some(reason) = entry.failure
            {
                row["reason"] = reason.code().into();
            }
        } else if entry.file_change {
            row["kind"] = "diff".into();
        } else if !entry.label.is_empty() {
            row["kind"] = "output".into();
        }
        // Questions are optional. A large prompt must never evict the
        // message itself or create an actionable fragment of an option.
        if let Some(questions) = &entry.questions
            && body.len() <= remaining
        {
            // Stable across a sliding window of rows. Never send the raw call ID.
            let digest = Sha256::digest(entry.id.as_bytes());
            let mut with_options = row.clone();
            with_options["questionId"] = json!(format!("{digest:x}"));
            with_options["questions"] = (**questions).clone();
            if c.quick_question()
                .is_some_and(|(_, e)| std::ptr::eq(entry, e))
                && c.link_can_follow_up()
            {
                with_options["answerable"] = true.into();
                with_options["multiAnswer"] = true.into();
            }
            let room = encoded.saturating_sub(with_options.to_string().len() + 1);
            if text_suffix(body, remaining, room).0.len() == body.len() {
                row = with_options;
            }
        }
        let Some(space) = encoded.checked_sub(row.to_string().len() + 1) else {
            break;
        };
        // Reserve the marker before cutting a row. Otherwise even the newest
        // message can disappear if metadata pushes its size past the limit.
        let (mut tail, mut left) = text_suffix(body, remaining, space);
        let truncated = tail.len() != body.len();
        if truncated {
            const MARKER: usize = r#","truncated":true"#.len();
            if left < MARKER {
                (tail, left) = text_suffix(tail, remaining, space.saturating_sub(MARKER));
            } else {
                left -= MARKER;
            }
            if tail.is_empty() {
                break;
            }
            row["truncated"] = true.into();
        }
        row["text"] = tail.into();
        encoded = left;
        rows.push(row);
        remaining -= tail.len();
        if truncated || remaining == 0 {
            break;
        }
    }
    rows.reverse();
    let (approval, request) = approval(c).unzip();
    json!({"rows":rows,"title":c.active.title.chars().take(120).collect::<String>(),"scope":scope(c),
 "thread":c.active.id,"turn":c.turn,"busy":c.busy,"working":c.link_working(),"approval":approval,"request":request,"model":c.effective_model(),"independent":true,"stats":options::metrics(c)})
}
#[tokio::test]
async fn remote_turn_status_never_forwards_diagnostics_or_an_actionable_turn_id() {
    let (engine, _rx) = crate::engine::Engine::test_channel();
    let mut c = Chat::with_engine(engine, &Settings::default());
    for (end, kind) in [
        (crate::chat::TurnEnd::Interrupted, "interrupted"),
        (crate::chat::TurnEnd::Failed, "failed"),
        (crate::chat::TurnEnd::MissingReply, "missing"),
    ] {
        c.entries = vec![crate::chat::Entry {
            turn_id: "sensitive".into(),
            label: "private path".into(),
            end: Some(end),
            ..Default::default()
        }];
        let state = snapshot(&c);
        let row = &state["rows"][0];
        assert_eq!(row["kind"], kind);
        assert!(row["turnId"].is_null());
        assert!(!row["text"].as_str().unwrap().is_empty());
        assert!(!state.to_string().contains("private"));
        assert!(!state.to_string().contains("sensitive"));
    }
}

#[tokio::test]
async fn questions_survive_budgeted_history_without_forwarding_private_fields() {
    let (engine, _rx) = crate::engine::Engine::test_channel();
    let mut c = Chat::with_engine(engine, &Settings::default());
    c.active.id = "demo".into();
    let mut item = json!({"type":"agentMessage","id":"ask","delivery":"async","phase":"final_answer",
        "text":"View?\n- Compact\n- Wide","questions":[{"title":"View?","options":["Compact","Wide"],"unrelated":"private"}]});
    c.entries = vec![c.parse_entry(&item, "turn").unwrap()];
    let s = snapshot(&c);
    let row = &s["rows"][0];
    assert_eq!(row["questions"][0]["options"][1], "Wide");
    assert!(!s.to_string().contains("private"));
    assert_eq!(row["text"], item["text"]);
    item["text"] = json!("你".repeat(6000));
    c.entries = vec![crate::chat::Entry::parse(&item, "turn").unwrap()];
    let s = snapshot(&c);
    assert!(s["rows"][0]["questions"].is_null());
    assert_eq!(s["rows"][0]["truncated"], true);
    assert!(!s["rows"][0]["text"].as_str().unwrap().is_empty());
}

#[tokio::test]
async fn linked_thread_titles_match_the_host_without_sending_search_excerpts() {
    let (engine, _rx) = crate::engine::Engine::test_channel();
    let mut c = Chat::with_engine(engine, &Settings::default());
    c.active.id = "demo".into();
    c.active
        .summarize("请帮我优化登录界面，more context for search", &[]);
    c.history.push(c.active.clone());
    let state = snapshot(&c);
    assert_eq!(state["title"], "优化登录界面");
    assert_eq!(state["threads"][0]["title"], state["title"]);
    assert!(!state.to_string().contains("more context for search"));
}

#[tokio::test]
async fn host_update_status_is_owner_only() {
    let (engine, _rx) = crate::engine::Engine::test_channel();
    let mut c = Chat::with_engine(engine, &Settings::default());
    c.active.id = "demo".into();
    let settings = Settings::default();
    let watchers = [
        json!({"id":"own","pin":"demo","owner":true}),
        json!({"id":"friend","pin":"demo","owner":false}),
    ];
    let update = json!({"current":crate::update::VERSION,"state":"available","target":"9.9.9","size":9800000});
    let state = build_snapshot(&mut c, &settings, &watchers, &[], &update);
    assert_eq!(
        state["private"]["own"]["view"]["hostUpdate"]["target"],
        "9.9.9"
    );
    assert!(state["private"]["friend"]["view"]["hostUpdate"].is_null());
}
#[tokio::test]
async fn remote_subagent_labels_match_the_desktop_and_keep_task_details() {
    let (engine, _rx) = crate::engine::Engine::test_channel();
    let mut c = Chat::with_engine(engine, &Settings::default());
    c.active.id = "root".into();
    c.observe_agent("child", "logs", "", "started", true);
    let item = json!({"type":"subAgentActivity","kind":"started","id":"signal",
        "agentThreadId":"child","agentPath":"/root/logs","model":"demo","reasoningEffort":"high"});
    let entry = c.parse_entry(&item, "t1").unwrap();
    let label = format!("{} · logs", Chat::agent_alias(0));
    assert_eq!(entry.label, label);
    c.entries.push(entry);
    let view = snapshot(&c);
    let text = view["rows"][0]["text"].as_str().unwrap();
    assert!(text.starts_with(&label));
    assert!(text.contains("demo") && text.ends_with("child"));
    assert_eq!(view["thread"], "root");
}

#[test]
fn text_budgets_count_json_escapes_and_never_split_unicode() {
    let test = "☃中a\"\\\t\u{08}\r\n\u{0c}\0\u{01}🌊".to_owned() + &"🌈\u{1f}".repeat(3);
    for limit in 0..=100 {
        let (suffix, left) = text_suffix(&test, 100, limit);
        assert!(test.ends_with(suffix));
        assert_eq!(
            serde_json::to_string(suffix).unwrap().len() - 2 + left,
            limit
        );
    }
}

#[tokio::test]
async fn snapshot_keeps_a_contiguous_utf8_suffix_without_empty_rows() {
    let (engine, _rx) = crate::engine::Engine::test_channel();
    let mut c = Chat::with_engine(engine, &Settings::default());
    for text in ["old".into(), "中".repeat(5400)] {
        c.entries.push(crate::chat::Entry {
            body: text,
            ..Default::default()
        });
    }
    let view = snapshot(&c);
    assert_eq!(view["rows"].as_array().unwrap().len(), 1);
    assert_eq!(view["rows"][0]["truncated"], true);
    c.entries.push(crate::chat::Entry {
        body: "a".repeat(15999),
        ..Default::default()
    });
    assert_eq!(snapshot(&c)["rows"].as_array().unwrap().len(), 1);
    c.entries.clear();
    c.entries.push(crate::chat::Entry {
        user: true,
        media: vec![
            r"C:\private\数学.pdf".into(),
            "data:image/png;base64,private".into(),
        ],
        ..Default::default()
    });
    let view = snapshot(&c);
    assert_eq!(view["rows"][0]["files"][0], "数学.pdf");
    assert!(!view["rows"].to_string().contains("private"));
    c.entries[0].body = "\0".repeat(5831) + "🌈";
    let rows = snapshot(&c)["rows"].clone();
    assert!(rows.to_string().len() <= 35001);
    assert!(rows[0]["text"].as_str().unwrap().ends_with("🌈"));
    assert_eq!(rows[0]["truncated"], true);
    assert_eq!(rows[0]["files"][0], "数学.pdf");
}

mod options;
mod placement;

fn link_id() -> ViewportId {
    ViewportId::from_hash_of("codex-rs-link")
}
impl App {
    pub(super) fn open_link(&mut self, ctx: &Context) {
        placement::request(ctx, self.link_open, None);
        self.link_open = true;
    }
    pub(super) fn link_window(&mut self, ctx: &Context) {
        if !self.link_open {
            return;
        }
        let level = if self.devices.pinned {
            WindowLevel::AlwaysOnTop
        } else {
            WindowLevel::Normal
        };
        let mut builder = ViewportBuilder::default()
            .with_title("codex.rs · Link")
            .with_window_level(level);
        let placement = placement::begin(ctx, &mut builder, self.settings.link_window);
        let en = crate::i18n::english();
        ctx.show_viewport_immediate(link_id(), builder, |ctx, class| {
            if class == ViewportClass::Embedded {
                placement::embedded(ctx, &mut self.link_open)
                    .show(ctx, |ui| self.devices.show(ui, en));
                return;
            }
            // Record the final geometry even if the drag and close arrived
            // in the same frame. Coalesce resize events with pending saves.
            if placement.is_none()
                && let Some(window) = placement::changed(ctx)
                && self.settings.link_window != Some(window)
            {
                self.settings.link_window = Some(window);
                self.edit.link_window = Some(window);
                let delay = Duration::from_millis(350);
                self.save_choice_at = Some(Instant::now() + delay);
                ctx.request_repaint_after_for(delay, ViewportId::ROOT);
            }
            if ctx.input(|i| i.viewport().close_requested()) {
                self.link_open = false;
                ctx.request_repaint_of(ViewportId::ROOT);
                return;
            }
            CentralPanel::default()
                .frame(
                    Frame::NONE
                        .fill(ctx.style().visuals.panel_fill)
                        .inner_margin(Margin::symmetric(12, 10)),
                )
                .show(ctx, |ui| self.devices.show(ui, en));
            if let Some(placement) = placement {
                placement.apply(ctx);
            }
        });
    }
    pub(super) fn friend_button(&mut self, ui: &mut Ui, width: f32) {
        let pending = self.devices.pending();
        let state = self.devices.presence();
        let (label, color) = match state {
            _ if pending > 0 => (
                format!("{pending} {}", tr("待确认", "requests")),
                ui.visuals().warn_fg_color,
            ),
            None if !self.devices.logged_in() => (tr("设备与好友", "Friends").into(), muted(ui)),
            None => (tr("已离线", "Offline").into(), muted(ui)),
            Some((_, n)) if n > 0 => (
                format!("{n} {}", tr("人工作中", "working")),
                ui.visuals().warn_fg_color,
            ),
            Some((n, _)) => (format!("{n} {}", tr("人在线", "online")), accent(ui)),
        };
        let (r, res) = ui.allocate_exact_size(vec2(width, 28.), Sense::click());
        let t = ui.ctx().animate_bool(
            res.id.with("hover"),
            res.hovered() || res.has_focus() || self.link_open,
        );
        let p = ui.painter();
        pixel::panel(
            p,
            r,
            color.gamma_multiply(0.05 + 0.07 * t),
            Stroke::new(1_f32, color.gamma_multiply(0.15 + 0.5 * t)),
        );
        pixel::paint(ui, Art::Agent(2), r.left_center() + vec2(17., 0.), 22., t);
        p.rect_filled(
            Rect::from_center_size(r.left_center() + vec2(26., 7.), Vec2::splat(6.)),
            0,
            color,
        );
        if width > 60. {
            let text = WidgetText::from(RichText::new(&label).size(13.)).into_galley(
                ui,
                Some(TextWrapMode::Truncate),
                width - 39.,
                TextStyle::Body,
            );
            p.galley(
                r.left_center() + vec2(34., -text.size().y * 0.5),
                text,
                if state.is_none() { ink(ui) } else { color },
            );
        }
        let tip = tr("设备与好友", "Devices & friends");
        res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, tip));
        if res
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(format!("{tip} · Ctrl+Shift+L\n{label}"))
            .clicked()
        {
            placement::request(ui.ctx(), self.link_open, Some(r.right_top()));
            self.link_open = true;
        }
    }
    fn remote(&mut self, ctx: &Context, watchers: &[V], envelope: &V, file: Option<&str>) -> bool {
        let a = &envelope["action"];
        let pin = envelope["pin"].as_str().unwrap_or_default();
        let source = envelope["source"].as_str().unwrap_or_default();
        if a["kind"] == "update" {
            let Some(command) = a["command"].as_str() else {
                return false;
            };
            let is_owner = envelope["from"].is_string()
                && envelope["from"] == self.devices.session["user"]
                && watchers
                    .iter()
                    .any(|w| w["id"] == source && w["owner"] == true);
            if file.is_some() || !is_owner {
                return false;
            }
            let blocker = self.restart_blocker();
            if self.updater.remote_command(ctx, command, blocker) {
                self.last_host_update = None;
                self.devices.prioritize_publish();
                self.notice = match command {
                    "install" => tr("Link · 已收到远端更新指令", "Link · Remote update started"),
                    "cancel" => tr("Link · 已取消远端更新", "Link · Remote update cancelled"),
                    _ => tr("Link · 正在远端检查更新…", "Link · Checking for updates…"),
                }
                .into();
                return true;
            }
            return false;
        }
        let settings = &self.settings;
        if a["kind"] == "delete" {
            let Some(id) = a["targetId"].as_str().filter(|id| !id.is_empty()) else {
                return false;
            };
            if pin.is_empty()
                || file.is_some()
                || self.chat.history_pending()
                || !self.chat.link_lifetimes.contains_key(source)
                || !self
                    .on_remote_document(watchers, envelope, |c, _| {
                        a["scope"] == scope(c) && a["thread"] == c.active.id && a["turn"] == c.turn
                    })
                    .unwrap_or(false)
            {
                return false;
            }
            let mut ack = json!({"id":id,"ok":false,"code":"CHAT_BUSY"});
            if let Some(doc) = self.chat.background.iter().find(|d| {
                d.temporary
                    && !d.busy
                    && d.link_origin.starts_with(&format!("{source}/draft-temp-"))
                    && d.active
                        .draft_key
                        .starts_with(&self.chat.link_lifetimes[source])
                    && (d.active.id == id
                        || d.active.id.is_empty() && d.link_origin == format!("{source}/{id}"))
            }) {
                let key = doc.active.draft_key.clone();
                self.chat.close_temporary(&key);
                ack = json!({"id":id,"ok":true});
            } else if !self.chat.running(id)
                && controlled_threads(&self.chat)
                    .as_array()
                    .is_some_and(|rows| rows.iter().any(|r| r["id"] == id))
                && let Some(t) = self
                    .chat
                    .history
                    .iter()
                    .chain(std::iter::once(&self.chat.active))
                    .chain(self.chat.background.iter().map(|s| &s.active))
                    .find(|t| t.id == id && !t.ephemeral)
                    .cloned()
            {
                self.chat.delete_chats(&[t]);
                ack = V::Null;
            }
            self.chat
                .link_deletions
                .insert(source.into(), (id.into(), ack));
            self.chat.link_ready = true;
            return true;
        }
        if pin.is_empty() {
            return a["kind"] != "fork"
                && file.is_none()
                && a["preferences"].is_null()
                && a["steer"].is_null()
                && a["queue"].is_null()
                && a["messageId"].is_null()
                && apply_link(&mut self.chat, settings, a, None);
        }
        self.on_remote_document(watchers, envelope, |c, settings| {
            if a["kind"] == "fork" {
                return file.is_none() && apply_fork(c, source, pin, a);
            }
            if let Some(file) = file
                && !crate::media::workspace::folder(c.media_project())
                    .is_ok_and(|dir| std::path::Path::new(file).parent() == Some(&dir))
            {
                return false;
            }
            apply_link(c, settings, a, file)
        })
        .unwrap_or(false)
    }

    // Resolve on the host, both before scheduling the download and on delivery.
    // A different chat can be visible on the PC throughout the entire transfer.
    fn on_remote_document<T>(
        &mut self,
        watchers: &[V],
        envelope: &V,
        run: impl FnOnce(&mut Chat, &Settings) -> T,
    ) -> Option<T> {
        let source = envelope["source"].as_str()?;
        let pin = envelope["pin"].as_str()?;
        let settings = &self.settings;
        let watcher = watchers
            .iter()
            .find(|w| w["id"] == source && w["pin"] == pin)?;
        if let Some(key) = projects::selected(pin)
            && (watcher["owner"] != true || projects::Projects::from(settings).path(key).is_none())
        {
            return None;
        }
        if !self.chat.can_link_command(source, pin, &envelope["action"]) {
            return None;
        }
        self.chat
            .with_link_document(source, pin, false, |c| run(c, settings))
    }
    pub(super) fn link_tick(&mut self, ctx: &Context) {
        let before = self.devices.pending();
        let importing = self.devices.provider_pending();
        let actions = self.devices.tick(ctx);
        let active_client = if self.devices.logged_in() {
            self.devices.session["id"].as_str().unwrap_or_default()
        } else {
            ""
        };
        if active_client != self.cloud_client {
            self.cloud_client = active_client.to_owned();
            self.cloud_providers.reset();
            self.cloud_accounts.reset();
        }
        while let Some(reply) = self.devices.take_config_result() {
            let section = reply["section"].as_str().unwrap_or_default();
            if reply["error"] == true {
                let retry_after = reply["retryAfter"].as_u64();
                let conflict = reply["conflict"] == true;
                match section {
                    "providers" => self.cloud_providers.failed(retry_after, conflict),
                    "accounts" => self.cloud_accounts.failed(retry_after, conflict),
                    _ => {}
                }
                continue;
            }
            let revision = reply["revision"].as_u64().unwrap_or(0);
            match section {
                "providers" => {
                    if self.cloud_providers.succeeded(revision) {
                        continue;
                    }
                    if let Some(document) = reply.get("document").filter(|v| v.is_object()) {
                        if let Some(next) = provider_from_cloud(&self.settings, document)
                            && provider_cloud_document(&self.settings) != *document
                        {
                            self.apply_providers(next);
                            self.persist();
                        }
                        self.cloud_providers.hash = document.to_string();
                    } else {
                        // No remote document yet. The next pass uploads the
                        // current local provider set using revision zero.
                        self.cloud_providers.hash.clear();
                    }
                }
                "accounts" => {
                    if self.cloud_accounts.succeeded(revision) {
                        continue;
                    }
                    if let Some(document) = reply.get("document").filter(|v| v.is_object()) {
                        if let Some(rows) = document["accounts"].as_array() {
                            for row in rows {
                                let id = row["id"].as_str().unwrap_or_default();
                                let label = row["label"].as_str().unwrap_or_default();
                                if self
                                    .chat
                                    .external_auth
                                    .profiles
                                    .iter()
                                    .any(|(key, _)| key == id)
                                {
                                    let _ = self.chat.external_auth.rename(id, label);
                                }
                            }
                        }
                        self.cloud_accounts.hash =
                            account_cloud_document(&self.chat.external_auth).to_string();
                    } else {
                        self.cloud_accounts.hash.clear();
                    }
                }
                _ => {}
            }
        }
        if !self.cloud_client.is_empty() {
            let now = Instant::now();
            self.cloud_providers
                .step(&mut self.devices, ctx, "providers", now, || {
                    provider_cloud_document(&self.settings)
                });
            self.cloud_accounts
                .step(&mut self.devices, ctx, "accounts", now, || {
                    account_cloud_document(&self.chat.external_auth)
                });
        }
        if let Some(job) = self.devices.take_provider_job() {
            let result = self.exchange_providers(&job);
            self.devices.provider_result(ctx, &job.transfer, result);
            ctx.request_repaint();
        }
        let watchers = self.devices.watchers().to_vec();
        self.chat.pin_link_documents(&watchers);
        if self.devices.needs_save() && continuity::write(FILE, &self.devices.session).is_err() {
            self.devices
                .error(tr("登录状态保存失败", "Could not save sign-in state"));
        }
        if !importing && self.devices.provider_pending() && !self.link_open {
            self.notice = tr(
                "收到模型服务导入请求，请在右下角的设备与好友中核对",
                "Provider request · Check Devices & friends at the bottom right",
            )
            .into();
        } else if self.devices.pending() > before && !self.devices.provider_pending() {
            self.notice = tr(
                "收到连接请求，请在右下角的设备与好友中确认",
                "Connection request · Open Devices & friends at the bottom right",
            )
            .into();
        }
        for action in actions {
            let ok = if action["action"]["attachment"].is_object() {
                // File jobs run independently of the UI, worker and long poll.
                if let Some(cwd) =
                    self.on_remote_document(&watchers, &action, |c, _| c.media_project().to_owned())
                    && self.devices.receive_attachment(
                        ctx,
                        &action,
                        move || {
                            let dir = crate::media::workspace::folder(&cwd).ok()?;
                            crate::media::workspace::prepare(&dir).ok()?;
                            Some(dir)
                        },
                        prepare_link_file,
                    )
                {
                    self.notice = tr("Link · 正在接收附件…", "Link · Receiving attachment…").into();
                    continue;
                }
                false
            } else {
                self.remote(ctx, &watchers, &action, None)
            };
            self.chat.record_link_result(&action, ok);
            if ok && action["from"].is_string() && action["from"] == self.devices.session["user"] {
                continue;
            }
            self.notice = format!(
                "Link · {} · {}",
                action["from"].as_str().unwrap_or_default(),
                if ok {
                    tr("已操作", "Applied")
                } else {
                    tr(
                        "会话或草稿已变化，未执行",
                        "Skipped · session or draft changed",
                    )
                }
            );
        }
        for (action, file) in self.devices.downloads() {
            let Some(file) = file else {
                self.chat.record_link_result(&action, false);
                self.notice = tr(
                    "附件接收失败，检查格式、连接和权限",
                    "Attachment failed. Check format, connection and access.",
                )
                .into();
                continue;
            };
            self.devices.prioritize_publish();
            let accepted = self.remote(ctx, &watchers, &action, Some(file.path()));
            self.chat.record_link_result(&action, accepted);
            if accepted {
                file.keep();
                self.notice = tr("已发送附件", "Attachment sent").into();
            } else {
                self.notice = tr(
                    "会话已变化，未发送附件",
                    "Conversation changed. Attachment not sent.",
                )
                .into();
            }
        }
        let host_update = self.updater.summary(self.restart_blocker());
        let update_key = host_update.to_string();
        let update_state = host_update["state"].as_str().unwrap_or_default();
        let changed = match &self.last_host_update {
            None => !watchers.is_empty(),
            Some((prev, at)) if prev != &update_key => {
                update_state != "downloading" || at.elapsed() >= Duration::from_millis(500)
            }
            _ => false,
        };
        if changed && !watchers.is_empty() {
            self.last_host_update = Some((update_key, Instant::now()));
            self.devices.prioritize_publish();
        }
        let chat = &mut self.chat;
        if !watchers.is_empty() {
            self.devices
                .report_deliveries(ctx, chat.take_steer_receipts());
        }
        if std::mem::take(&mut chat.link_ready) && !watchers.is_empty() {
            self.devices.prioritize_publish();
        }
        let settings = &self.settings;
        self.devices.publish(ctx, || {
            build_snapshot(chat, settings, &watchers, &self.cache_models, &host_update)
        });
    }

    pub(super) fn publish_host_update(&mut self, ctx: &Context) {
        let watchers = self.devices.watchers().to_vec();
        if watchers.is_empty() {
            return;
        }
        let host_update = self.updater.summary(self.restart_blocker());
        let update_key = host_update.to_string();
        if self
            .last_host_update
            .as_ref()
            .is_some_and(|(prev, _)| prev == &update_key)
        {
            return;
        }
        self.last_host_update = Some((update_key, Instant::now()));
        self.devices.prioritize_publish();
        let chat = &mut self.chat;
        let settings = &self.settings;
        self.devices.publish(ctx, || {
            build_snapshot(chat, settings, &watchers, &self.cache_models, &host_update)
        });
    }
}

#[cfg(test)]
fn shared_snapshot(chat: &mut Chat, settings: &Settings, watchers: &[V]) -> V {
    build_snapshot(
        chat,
        settings,
        watchers,
        &settings.models(),
        &json!({"current":crate::update::VERSION,"state":"idle"}),
    )
}

fn build_snapshot(
    chat: &mut Chat,
    settings: &Settings,
    watchers: &[V],
    pool_models: &[String],
    host_update: &V,
) -> V {
    let mut main = if chat.temporary {
        // The first, public frame is shown before a private subscription is
        // ready. Apply the same temporary-chat rule here as on private reads.
        json!({"independent":true,"unavailable":true,"working":chat.link_working(),"threads":thread_list(chat)})
    } else {
        snapshot(chat)
    };
    // Keep receipts out of the reusable projection, even for two devices
    // reading the same thread. Draft ids are local to each device.
    let mut private = V::Null;
    let projects = projects::Projects::from(settings);
    projects.advertise(
        &mut private,
        if chat.temporary { "" } else { &chat.active.cwd },
    );
    let controllers = if watchers.is_empty() {
        V::Null
    } else {
        controlled_threads(chat)
    };
    for w in watchers.iter().take(4) {
        let (Some(source), Some(pin)) = (w["id"].as_str(), w["pin"].as_str()) else {
            continue;
        };
        let owner = w["owner"] == true;
        let key = projects::selected(pin);
        let path = key.filter(|_| owner).and_then(|id| projects.path(id));
        let cleared = chat
            .link_deletions
            .get(source)
            .is_some_and(|(id, ack)| id == pin && ack["ok"] == true);
        let mut view = if cleared || key.is_some() && path.is_none() {
            // An expired or forged reference must never open the foreground folder.
            json!({"independent":true,"unavailable":true})
        } else {
            chat.with_link_project(source, pin, true, path, |c| {
                if c.link_loading {
                    return json!({"independent":true,"loading":c.busy,"unavailable":!c.busy});
                }
                let mut v = if !pin.starts_with("draft-") && main["thread"] == pin {
                    main.clone()
                } else {
                    transcript(c)
                };
                if c.temporary {
                    v["temporary"] = true.into();
                }
                if !c.temporary
                    && !pin.starts_with("draft-")
                    && pin == c.active.id
                    && c.can_branch()
                {
                    v["forkSupported"] = true.into();
                    if let Some(turn) = rewind_target(c, &v).map(str::to_owned) {
                        v["rewindTurnId"] = turn.into();
                    }
                }
                if owner {
                    v["projectId"] = projects.current(&c.active.cwd);
                }
                options::advertise(c, settings, &mut v, pool_models);
                v
            })
            .unwrap_or_else(|| {
                if chat.reading_history(pin) || (!chat.ready && chat.waiting("initialize")) {
                    json!({"independent":true,"loading":true})
                } else {
                    json!({"independent":true,"unavailable":true})
                }
            })
        };
        view["threads"] = controllers.clone();
        if owner && host_update.is_object() {
            view["hostUpdate"] = host_update.clone();
        }
        if owner && let Some(epoch) = chat.link_lifetimes.get(source) {
            view["temporarySupported"] = true.into();
            view["deleteSupported"] = true.into();
            if let Some((_, ack)) = chat.link_deletions.get(source) {
                view["deleteAck"] = ack.clone();
            }
            if let Some(rows) = view["threads"].as_array_mut() {
                for d in chat.background.iter().filter(|s| {
                    s.temporary
                        && s.link_origin.starts_with(&format!("{source}/draft-temp-"))
                        && s.active.draft_key.starts_with(epoch)
                }) {
                    let mut row = title_row(&d.active);
                    if d.active.id.is_empty() {
                        row["id"] = json!(d.link_origin.split_once('/').unwrap().1);
                    }
                    row["temporary"] = true.into();
                    rows.insert(0, row);
                }
            }
        }
        chat.attach_link_receipt(source, pin, &mut view);
        private[source] = json!({"pin":pin,"view":view});
        if let Some(id) = w["refreshId"].as_u64() {
            private[source]["refreshId"] = json!(id);
        }
    }
    main["supportsRefresh"] = true.into();
    if !private.is_null() {
        main["private"] = private;
    }
    main
}

fn prepare_link_file(path: &std::path::Path) -> Option<std::path::PathBuf> {
    static LINK_VIDEOS: std::sync::Mutex<
        std::collections::VecDeque<std::sync::Arc<codex_link::video::Clip>>,
    > = std::sync::Mutex::new(std::collections::VecDeque::new());
    let name = path.to_str()?;
    if crate::media::video(name) {
        // Decode in the transfer thread rather than blocking egui, and retain a
        // bounded handle to the original video so native video models can use it.
        let (_, file) = crate::media::video_sheet(name, Some(path.parent()?)).ok()?;
        if let Some(clip) = codex_link::video::Clip::register(&file, name, None)
            && let Ok(mut ring) = LINK_VIDEOS.lock()
        {
            ring.push_front(clip);
            ring.truncate(4);
        }
        return Some(file.into());
    }
    Some(path.into())
}

// A remote rewind is a private fork before the latest user turn. Only
// offer it for a complete, unambiguous text already visible to this device.
// Never transmit a local draft or media path in a receipt.
fn rewind_target<'a>(c: &Chat, view: &'a V) -> Option<&'a str> {
    let rows = view["rows"].as_array()?;
    let row = rows.iter().rev().find(|r| r["user"] == true)?;
    let turn = row["turnId"].as_str()?;
    let text = row["text"].as_str()?;
    let mut users = c.entries.iter().rev().filter(|e| e.user);
    let entry = users.next()?;
    if turn.is_empty()
        || turn != entry.turn_id
        || row["truncated"] == true
        || text.trim().is_empty()
        || text.len() > 16000
        || text != entry.body
        || users.any(|e| e.turn_id == turn)
    {
        return None;
    }
    Some(turn)
}

fn apply_fork(c: &mut Chat, source: &str, pin: &str, a: &V) -> bool {
    if pin.is_empty()
        || pin.starts_with("draft-")
        || pin != c.active.id
        || a["thread"] != pin
        || a["scope"] != scope(c)
        || a["turn"] != c.turn
        || a["kind"] != "fork"
        || !c.can_branch()
        || a.as_object().is_none_or(|m| {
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
        return false;
    }
    let Some(id) = a["forkId"].as_str() else {
        return false;
    };
    let after = match a.get("afterTurnId") {
        None => None,
        Some(V::String(turn))
            if !turn.is_empty()
                && snapshot(c)["rows"]
                    .as_array()
                    .is_some_and(|rows| rows.iter().any(|r| r["turnId"] == *turn)) =>
        {
            Some(turn.as_str())
        }
        _ => return false,
    };
    let before = match a.get("beforeTurnId") {
        None => None,
        Some(V::String(turn))
            if after.is_none() && rewind_target(c, &snapshot(c)) == Some(turn.as_str()) =>
        {
            Some(turn.as_str())
        }
        _ => return false,
    };
    c.start_link_fork(source, id, after, before)
}

fn apply_link(c: &mut Chat, s: &Settings, a: &V, file: Option<&str>) -> bool {
    if a["scope"] != scope(c)
        || a["thread"] != c.active.id
        || a["turn"] != c.turn
        || c.loading.is_some()
        || c.link_loading
        || !c.ready
        || c.managing(&c.active.id)
    {
        return false;
    }
    if a["kind"] == "message" && !c.check_send_route() {
        return false;
    }
    let text = a["text"].as_str().unwrap_or_default();
    if a.get("answerTo").is_some() || a.get("picks").is_some() {
        if a["kind"] != "message"
            || a["steer"] != true
            || a["queue"] == true
            || file.is_some()
            || !a["attachment"].is_null()
            || !a["preferences"].is_null()
            || text.len() > 16000
        {
            return false;
        }
        let Some((slot, entry)) = c.quick_question() else {
            return false;
        };
        let Some(picks) = a["picks"]
            .as_array()
            .filter(|v| v.len() <= 32)
            .and_then(|v| {
                v.iter()
                    .map(|x| x.as_u64().and_then(|n| usize::try_from(n).ok()))
                    .collect::<Option<Vec<_>>>()
            })
        else {
            return false;
        };
        return a["answerTo"] == format!("{:x}", Sha256::digest(entry.id.as_bytes()))
            && entry
                .questions
                .as_deref()
                .and_then(|q| codex_link::questions::assemble(q, &picks))
                .as_deref()
                == Some(text)
            && c.choose_answer(slot, &picks);
    }
    match a["kind"].as_str().unwrap_or_default() {
        "message" if a["queue"] == true || a["steer"] == true => {
            if (a["queue"] == true) == (a["steer"] == true)
                || text.len() > 16000
                || a["attachment"].is_object() != file.is_some()
                || !c.link_can_follow_up()
                || !options::apply(c, s, &a["preferences"])
            {
                return false;
            }
            return c.link_follow_up(text, file, a["queue"] == true);
        }
        "message"
            if !c.busy
                && (file.is_some() || c.draft.is_empty() && c.images.is_empty())
                && (!text.trim().is_empty() || file.is_some())
                && text.len() <= 16000
                && a["attachment"].is_object() == file.is_some() =>
        {
            if !options::apply(c, s, &a["preferences"]) {
                return false;
            }
            // A pinned file submission must never collect or overwrite the
            // desktop user's draft. submit() takes ownership of just this input.
            let draft = std::mem::replace(&mut c.draft, text.into());
            let images =
                std::mem::replace(&mut c.images, file.into_iter().map(str::to_owned).collect());
            c.send();
            c.draft = draft;
            c.images = images;
            if !c.busy {
                return false;
            }
        }
        "settings" if a["preferences"].is_object() => {
            let applied = options::apply(c, s, &a["preferences"]);
            if applied {
                c.link_ready = true;
            }
            return applied;
        }
        "stop" if c.busy && !c.turn.is_empty() => c.stop_via_link(),
        "allow" | "deny" if approval(c).is_some_and(|(id, _)| a["approval"] == id) => {
            c.approve(a["kind"] == "allow")
        }
        _ => return false,
    }
    true
}

#[cfg(test)]
mod loopback;

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn remote_rewind_uses_latest_visible_turn_and_never_archives_or_shares_pc_draft() {
        for count in [1, 2] {
            let (engine, mut wire) = crate::engine::Engine::test_channel();
            let dir = tempfile::tempdir().unwrap();
            let s = Settings::default();
            let mut c = Chat::with_engine(engine, &s);
            c.ready = true;
            c.active.id = "base".into();
            c.active.cwd = dir.path().display().to_string();
            c.access = crate::engine::Access::Full;
            c.draft = "private local input".into();
            for id in ["one", "two"].into_iter().take(count) {
                c.entries.push(crate::chat::Entry {
                    user: true,
                    turn_id: id.into(),
                    body: format!("ask {id}"),
                    ..Default::default()
                });
            }
            let last = if count == 1 { "one" } else { "two" };
            let device = [json!({"id":"phone","pin":"base"})];
            let state = shared_snapshot(&mut c, &s, &device);
            assert!(state["rewindTurnId"].is_null());
            assert_eq!(state["private"]["phone"]["view"]["rewindTurnId"], last);
            let mut invalid = state["private"]["phone"]["view"].clone();
            invalid["rows"][count - 1]["truncated"] = true.into();
            assert!(rewind_target(&c, &invalid).is_none());
            let a = json!({"kind":"fork","thread":"base","scope":scope(&c),"turn":"","beforeTurnId":last,"forkId":"rewind-request"});
            let mut bad = a.clone();
            bad["afterTurnId"] = "one".into();
            assert!(!apply_fork(&mut c, "phone", "base", &bad));
            bad = a.clone();
            bad["beforeTurnId"] = if count == 1 { "two" } else { "one" }.into();
            assert!(!apply_fork(&mut c, "phone", "base", &bad));
            assert!(apply_fork(&mut c, "phone", "base", &a));
            c.record_link_result(&json!({"source":"phone","pin":"base","action":a}), true);
            let req = wire.try_recv().unwrap();
            assert_eq!(req["params"]["beforeTurnId"], last);
            assert_eq!(req["params"]["sandbox"], "read-only");
            let turns = if count == 1 {
                json!([])
            } else {
                json!([{"id":"one","items":[{"type":"userMessage","content":[{"type":"text","text":"ask one"}]}]}])
            };
            c.dispatch_packet(&Context::default(),json!({"id":req["id"],"result":{"thread":{"id":"new","cwd":c.active.cwd,"turns":turns,"forkedFromId":"base"}}}));
            let reply = shared_snapshot(&mut c, &s, &device);
            assert_eq!(
                reply["private"]["phone"]["view"]["forkAck"]["thread"],
                "new"
            );
            assert!(!reply.to_string().contains("private local input"));
            assert_eq!(c.active.id, "base");
            assert_eq!(c.draft, "private local input");
            assert_eq!(c.access, crate::engine::Access::Full);
            assert_eq!(c.entries.iter().filter(|e| e.user).count(), count);
            assert!(
                !std::iter::from_fn(|| wire.try_recv().ok())
                    .any(|v| matches!(v["method"].as_str(), Some("thread/archive" | "turn/start")))
            );
        }
    }

    #[tokio::test]
    async fn link_fork_uses_one_private_receipt_and_never_moves_or_edits_local_chats() {
        let (engine, mut wire) = crate::engine::Engine::test_channel();
        let root = tempfile::tempdir().unwrap();
        let s = Settings::default();
        let mut c = Chat::with_engine(engine, &s);
        c.ready = true;
        c.active.id = "base".into();
        c.active.cwd = root.path().display().to_string();
        c.draft = "local draft".into();
        c.access = crate::engine::Access::Full;
        for turn in ["one", "two"] {
            c.entries.push(crate::chat::Entry {
                user: true,
                body: turn.into(),
                turn_id: turn.into(),
                ..Default::default()
            });
        }
        let watchers = [
            json!({"id":"phone","pin":"base"}),
            json!({"id":"tablet","pin":"base"}),
        ];
        let view = shared_snapshot(&mut c, &s, &watchers);
        assert!(view["forkSupported"].is_null());
        assert_eq!(view["private"]["phone"]["view"]["forkSupported"], true);
        let a = json!({"kind":"fork","thread":"base","turn":"","scope":scope(&c),
            "afterTurnId":"one","forkId":"request-1"});
        let packet = json!({"source":"phone","pin":"base","action":a});
        for (k, v) in [
            ("thread", "other"),
            ("scope", "old"),
            ("afterTurnId", "unknown"),
            ("preferences", "inject"),
            ("forkId", "bad/id"),
        ] {
            let mut bad = a.clone();
            bad[k] = json!(v);
            assert!(!apply_fork(&mut c, "phone", "base", &bad));
        }
        assert!(!apply_fork(&mut c, "phone", "draft-1", &a));
        assert!(!apply_link(&mut c, &s, &a, None));
        assert!(apply_fork(&mut c, "phone", "base", &a));
        c.record_link_result(&packet, true);
        let req = wire.try_recv().unwrap();
        assert_eq!(req["params"]["beforeTurnId"], "two");
        assert_eq!(req["params"]["sandbox"], "read-only");
        assert!(!c.can_link_command("phone", "base", &a));
        c.record_link_result(&packet, false);
        assert!(!c.busy && wire.try_recv().is_err());
        let before = shared_snapshot(&mut c, &s, &watchers);
        assert!(before["private"]["phone"]["view"]["forkAck"].is_null());
        c.dispatch_packet(&Context::default(),json!({"id":req["id"],"result":{"thread":{"id":"forked","cwd":c.active.cwd,"turns":[{"id":"one","items":[{"type":"userMessage","content":[{"type":"text","text":"one"}]}]}]}}}));
        assert!(!apply_fork(&mut c, "phone", "base", &a));
        c.record_link_result(&packet, false);
        let done = shared_snapshot(&mut c, &s, &watchers);
        assert_eq!(
            done["private"]["phone"]["view"]["forkAck"],
            json!({"id":"request-1","accepted":true,"thread":"forked"})
        );
        assert!(
            done["private"]["tablet"]["view"]["forkAck"].is_null() && done["forkAck"].is_null()
        );
        let new = shared_snapshot(&mut c, &s, &[json!({"id":"phone","pin":"forked"})]);
        let private = &new["private"]["phone"]["view"];
        assert_eq!(private["thread"], "forked");
        assert_eq!(private["rows"].as_array().unwrap().len(), 1);
        assert_eq!(private["rows"][0]["turnId"], "one");
        assert!(private["forkAck"].is_null());
        assert_eq!(c.active.id, "base");
        assert_eq!(c.access, crate::engine::Access::Full);
        assert_eq!(c.draft, "local draft");
        assert_eq!(c.entries.len(), 2);
        assert!(
            !std::iter::from_fn(|| wire.try_recv().ok()).any(|p| matches!(
                p["method"].as_str(),
                Some("thread/archive" | "turn/start" | "thread/fork")
            ))
        );
    }

    #[tokio::test]
    async fn pinned_file_only_turn_keeps_the_desktop_draft_private() {
        let (engine, mut wire) = crate::engine::Engine::test_channel();
        let s = Settings::default();
        let mut c = Chat::with_engine(engine, &s);
        c.ready = true;
        c.active.id = "a".into();
        c.active.cwd = "C:/project".into();
        c.draft = "my private draft".into();
        c.images.push("secret.pdf".into());
        let action = json!({"kind":"message","thread":"a","turn":"","scope":scope(&c),"text":"","attachment":{"id":"one"}});
        assert!(apply_link(&mut c, &s, &action, Some("C:/media/phone.pdf")));
        assert_eq!(c.draft, "my private draft");
        assert_eq!(c.images, ["secret.pdf"]);
        let first = wire.try_recv().unwrap();
        let mut input = first.clone();
        if first["method"] == "thread/resume" {
            c.dispatch_packet(
                &Context::default(),
                json!({"id":first["id"],"result":{"thread":{"id":"a","cwd":"C:/project"}}}),
            );
            input = std::iter::from_fn(|| wire.try_recv().ok())
                .find(|m| m["method"] == "turn/start")
                .unwrap();
        }
        assert_eq!(input["method"], "turn/start");
        let wire = input.to_string();
        assert!(
            wire.contains("phone.pdf") && !wire.contains("private") && !wire.contains("secret.pdf")
        );
    }

    #[tokio::test]
    async fn phone_waits_on_the_desktop_read_without_a_second_request_or_wrong_chat() {
        let (engine, mut wire) = crate::engine::Engine::test_channel();
        let s = Settings::default();
        let mut c = Chat::with_engine(engine, &s);
        c.ready = true;
        c.active.id = "home".into();
        let target = Thread {
            id: "target".into(),
            ..Default::default()
        };
        c.history.push(target.clone());
        c.navigate(target);
        let first = wire.try_recv().unwrap();
        let watchers = [json!({"id":"phone","pin":"target"})];
        let before = shared_snapshot(&mut c, &s, &watchers);
        let view = &before["private"]["phone"]["view"];
        assert_eq!(view["loading"], true);
        assert!(view["unavailable"].is_null() && view["rows"].is_null());
        assert!(wire.try_recv().is_err());
        c.dispatch_packet(&Context::default(),json!({"id":first["id"],"result":{"thread":{"id":"target","cwd":"C:/test","turns":[]}}}));
        assert!(std::mem::take(&mut c.link_ready));
        let after = shared_snapshot(&mut c, &s, &watchers);
        assert_eq!(after["private"]["phone"]["view"]["thread"], "target");
        assert!(std::iter::from_fn(|| wire.try_recv().ok()).all(|q| q["method"] != "thread/read"));
    }

    #[tokio::test]
    async fn controllers_can_find_long_running_work_beyond_recent_history() {
        let (engine, _wire) = crate::engine::Engine::test_channel();
        let settings = Settings::default();
        let mut c = Chat::with_engine(engine, &settings);
        c.ready = true;
        c.history = (0..50)
            .map(|i| Thread {
                id: format!("chat-{i}"),
                title: format!("Title {i}"),
                ..Default::default()
            })
            .collect();
        for id in [47, 3, 42] {
            c.active = c.history[id].clone();
            c.temporary = id == 3;
            c.busy = true;
            c.turn = "turn".into();
            c.reset("test".into());
        }
        c.temporary = false;
        c.active = c.history[0].clone();
        c.busy = true;
        c.turn = "second".into();
        let watchers = [
            json!({"id":"phone","pin":"chat-47"}),
            json!({"id":"tablet","pin":"chat-0"}),
        ];
        c.pin_link_documents(&watchers);
        let shared = shared_snapshot(&mut c, &settings, &watchers);
        assert!(
            shared["threads"]
                .as_array()
                .unwrap()
                .iter()
                .all(|t| t["id"] != "chat-3")
        );
        assert!(
            shared["threads"]
                .as_array()
                .unwrap()
                .iter()
                .all(|t| t["state"].is_null() && t["id"] != "chat-47")
        );
        let phone = &shared["private"]["phone"]["view"];
        assert_eq!(phone["thread"], "chat-47");
        assert_eq!(
            phone["threads"],
            shared["private"]["tablet"]["view"]["threads"]
        );
        let list = phone["threads"].as_array().unwrap();
        assert_eq!(list.len(), 24);
        assert_eq!(list.iter().filter(|r| r["state"] == "running").count(), 3);
        let mut order: Vec<_> = list
            .iter()
            .take(3)
            .map(|t| t["id"].as_str().unwrap())
            .collect();
        assert_eq!(order.remove(0), "chat-0");
        assert_eq!(order, ["chat-42", "chat-47"]);
        c.background.reverse();
        assert_eq!(controlled_threads(&c), phone["threads"]);
        assert_eq!(list.iter().filter(|r| r["id"] == "chat-0").count(), 1);
        assert!(list.iter().all(|r| r["id"] != "chat-3"));
        c.dispatch_packet(
            &Context::default(),
            json!({"method":"turn/completed","params":{
            "threadId":"chat-47","turn":{"id":"turn","status":"completed"}}}),
        );
        let next = shared_snapshot(&mut c, &settings, &watchers);
        let list = next["private"]["phone"]["view"]["threads"]
            .as_array()
            .unwrap();
        assert!(
            list.iter()
                .any(|r| r["id"] == "chat-47" && r["state"] != "running")
        );
        assert!(
            list.iter()
                .any(|r| r["id"] == "chat-0" && r["state"] == "running")
        );
    }

    #[tokio::test]
    async fn shared_history_keeps_capabilities_and_receipts_private() {
        let (engine, _wire) = crate::engine::Engine::test_channel();
        let s = Settings::default();
        let mut c = Chat::with_engine(engine, &s);
        c.ready = true;
        c.active.id = "a".into();
        c.use_model(false, "selected");
        c.models = vec!["selected".into(), "fallback".into(), "selected".into()];
        c.record_link_result(
            &json!({"source":"one","pin":"a","action":{"kind":"message","messageId":"m1"}}),
            false,
        );
        let watchers = [
            json!({"id":"one","pin":"a","refreshId":12}),
            json!({"id":"two","pin":"a"}),
        ];
        let out = shared_snapshot(&mut c, &s, &watchers);
        let one = &out["private"]["one"];
        let two = &out["private"]["two"];
        assert_eq!(one["refreshId"], 12);
        assert_eq!(one["view"]["messageAck"]["id"], "m1");
        assert!(two["refreshId"].is_null() && two["view"]["messageAck"].is_null());
        assert!(out["messageAck"].is_null() && out["choices"].is_null());
        for record in [one, two] {
            let view = &record["view"];
            assert!(view["private"].is_null());
            assert_eq!(view["thread"], "a");
            assert_eq!(view["choices"].as_array().unwrap().len(), 2);
            assert_eq!(view["choices"][1]["id"], "fallback");
        }
        c.temporary = true;
        let hidden = shared_snapshot(&mut c, &s, &watchers);
        assert!(hidden["rows"].is_null() && hidden["thread"].is_null());
        assert_eq!(hidden["private"]["two"]["view"]["unavailable"], true);
    }

    #[tokio::test]
    async fn project_picker_can_only_start_in_the_selected_owners_saved_project() {
        let (engine, mut wire) = crate::engine::Engine::test_channel();
        let root = tempfile::tempdir().unwrap();
        let work = root.path().join("remote");
        std::fs::create_dir(&work).unwrap();
        let work = work.display().to_string();
        let mut settings = Settings {
            projects: vec![root.path().display().to_string(), work.clone()],
            ..Default::default()
        };
        let mut c = Chat::with_engine(engine, &settings);
        c.ready = true;
        c.active.id = "pc".into();
        c.draft = "stay on desktop".into();
        let public = shared_snapshot(&mut c, &settings, &[]);
        let key = &public["private"]["_projects"]["items"][1]["id"];
        assert!(public["projects"].is_null());
        assert!(!public["private"]["_projects"].to_string().contains(&work));
        let pin = format!("draft-123_p-{}", key.as_str().unwrap());
        let viewers = [
            json!({"id":"phone","pin":pin,"owner":true}),
            json!({"id":"guest","pin":pin}),
            json!({"id":"stale","pin":"draft-124_p-000","owner":true}),
        ];
        c.pin_link_documents(&viewers);
        let view = shared_snapshot(&mut c, &settings, &viewers);
        let chosen = &view["private"]["phone"]["view"];
        assert_eq!(&chosen["projectId"], key);
        assert_eq!(view["private"]["guest"]["view"]["unavailable"], true);
        assert_eq!(view["private"]["stale"]["view"]["unavailable"], true);
        let sent = c.with_link_document("phone",&pin,false,|doc| {
            assert_eq!(doc.active.cwd,work);
            apply_link(doc,&settings,&json!({"kind":"message","scope":chosen["scope"],"turn":"","thread":"","text":"in remote project"}),None)
        });
        assert_eq!(sent, Some(true));
        let start = wire.try_recv().unwrap();
        assert_eq!(start["method"], "thread/start");
        assert_eq!(start["params"]["cwd"], work);
        assert_eq!(c.active.id, "pc");
        assert_eq!(c.draft, "stay on desktop");
        settings.projects.pop();
        let gone = shared_snapshot(&mut c, &settings, &viewers);
        assert_eq!(gone["private"]["phone"]["view"]["unavailable"], true);
    }

    #[tokio::test]
    async fn private_read_and_send_do_not_navigate_or_consume_local_input() {
        let (engine, mut wire) = crate::engine::Engine::test_channel();
        let settings = Settings::default();
        let mut chat = Chat::with_engine(engine, &settings);
        chat.ready = true;
        chat.active = Thread {
            id: "a".into(),
            cwd: "C:/projectA".into(),
            ..Default::default()
        };
        chat.draft = "desktop text".into();
        chat.history.push(Thread {
            id: "b".into(),
            cwd: "C:/projectB".into(),
            ..Default::default()
        });
        let watchers = [
            json!({"id":"phone","pin":"b"}),
            json!({"id":"laptop","pin":"draft-abc_b"}),
        ];
        chat.pin_link_documents(&watchers);
        assert!(
            chat.with_link_document("phone", "missing", true, |_| ())
                .is_none()
        );
        assert!(
            chat.with_link_document("phone", "b", true, |c| c.link_loading)
                .unwrap()
        );
        assert!(chat.any_busy() && !chat.link_working());
        assert_eq!(snapshot(&chat)["working"], false);
        let request = wire.try_recv().unwrap();
        assert_eq!(request["params"]["threadId"], "b");
        chat.dispatch_packet(&Context::default(),json!({"id":request["id"],"result":{"thread":{"id":"b","cwd":"C:/projectB","turns":[]}}}));
        assert!(std::mem::take(&mut chat.link_ready));
        let local =
            chat.with_link_document("laptop", "draft-abc_b", true, |c| c.active.cwd.clone());
        assert_eq!(local.as_deref(), Some("C:/projectB"));
        assert_eq!(
            chat.with_link_document("phone", "draft-abc_b", false, |_| ()),
            None
        );
        chat.with_link_document("phone","b",false,|c|{
            assert!(!c.busy && !c.link_loading);
            let mut action=json!({"kind":"message","scope":scope(c),"thread":"b","turn":"","text":"from phone"});
            assert!(apply_link(c,&settings,&action,None));
            assert!(!apply_link(c,&settings,&action,None));
            action["kind"]=json!("open");
            assert!(!apply_link(c,&settings,&action,None));
        }).unwrap();
        let mut resumed = false;
        while let Ok(msg) = wire.try_recv() {
            if msg["method"] == "thread/resume" {
                assert_eq!(msg["params"]["threadId"], "b");
                resumed = true;
            }
        }
        assert!(resumed);
        assert_eq!(chat.active.id, "a");
        assert_eq!(chat.draft, "desktop text");
        assert!(!chat.busy && chat.running("b"));
        chat.pin_link_documents(&[]);
        assert_eq!(chat.background.len(), 1);
    }
    #[tokio::test]
    async fn live_choice_is_bound_to_item_text_turn_and_worker_receipt() {
        let (engine, mut wire) = crate::engine::Engine::test_channel();
        let s = Settings::default();
        let mut c = Chat::with_engine(engine, &s);
        c.ready = true;
        c.loaded = true;
        c.active = Thread {
            id: "one".into(),
            cwd: "C:/fixture".into(),
            ..Default::default()
        };
        c.turn = "t".into();
        c.busy = true;
        c.draft = "draft".into();
        c.images.push("draft.png".into());
        let ctx = Context::default();
        c.dispatch_packet(&ctx,json!({"method":"item/completed","params":{"threadId":"one","turnId":"t",
            "item":{"type":"agentMessage","delivery":"async","phase":"final_answer","id":"secret-id",
            "questions":[{"title":"Pick","options":["A","B"]}],"text":"Pick\n- A\n- B"}}}));
        let watchers = [json!({"id":"phone","pin":"one"})];
        let before = shared_snapshot(&mut c, &s, &watchers);
        let view = &before["private"]["phone"]["view"];
        assert_eq!(view["threads"][0]["phase"], "Answer");
        assert_eq!(view["rows"][0]["answerable"], true);
        assert!(!before.to_string().contains("secret-id"));
        let action = json!({"kind":"message","turn":"t","thread":"one","scope":scope(&c),"text":"B","picks":[1],
            "answerTo":view["rows"][0]["questionId"],"steer":true,"messageId":"choice-1"});
        for (key, value) in [
            ("text", json!("A")),
            ("picks", json!([0])),
            ("turn", json!("tx")),
            ("queue", json!(true)),
            ("answerTo", json!("wrong")),
            ("preferences", json!({})),
            ("attachment", json!({})),
        ] {
            let mut changed = action.clone();
            changed[key] = value;
            assert!(!apply_link(&mut c, &s, &changed, None));
        }
        assert!(!apply_link(&mut c, &s, &action, Some("secret.pdf")));
        assert!(wire.try_recv().is_err());
        assert!(apply_link(&mut c, &s, &action, None));
        c.record_link_result(&json!({"source":"phone","pin":"one","action":action}), true);
        assert!(!apply_link(&mut c, &s, &action, None));
        let rpc = wire.try_recv().unwrap();
        assert_eq!(
            rpc["params"]["input"],
            json!([{"type":"text","text":"B","text_elements":[]}])
        );
        assert!(wire.try_recv().is_err());
        c.dispatch_packet(&ctx, json!({"id":rpc["id"],"result":{"turnId":"t"}}));
        let after = shared_snapshot(&mut c, &s, &watchers);
        assert_eq!(
            after["private"]["phone"]["view"]["messageAck"],
            json!({"id":"choice-1","accepted":true})
        );
        assert!(c.quick_question().is_none());
        assert_eq!(c.draft, "draft");
        assert_eq!(c.images, ["draft.png"]);
    }

    #[tokio::test]
    async fn steer_and_queue_are_turn_bound_and_only_acknowledged_by_the_worker() {
        let (engine, mut wire) = crate::engine::Engine::test_channel();
        let s = Settings::default();
        let mut c = Chat::with_engine(engine, &s);
        c.ready = true;
        c.active = Thread {
            id: "a".into(),
            cwd: "C:/project".into(),
            ..Default::default()
        };
        c.turn = "busy-1".into();
        c.busy = true;
        c.draft = "private desktop input".into();
        c.images.push("mine.pdf".into());
        let watchers = [
            json!({"id":"phone","pin":"a","refreshId":u64::MAX}),
            json!({"id":"other","pin":"a"}),
        ];
        let before = shared_snapshot(&mut c, &s, &watchers);
        let initial = &before["private"]["phone"];
        assert_eq!(before["supportsRefresh"], true);
        assert_eq!(initial["refreshId"], u64::MAX);
        for k in ["steerSupported", "queueSupported", "messageAckSupported"] {
            assert_eq!(initial["view"][k], true);
            assert!(before.get(k).is_none());
        }
        let mut envelope = json!({"receipt":"nonce","source":"phone","pin":"a","action":{"kind":"message","thread":"a","turn":"busy-1","scope":scope(&c),"text":"extra context","steer":true,"messageId":"text-one"}});
        let mut both = envelope["action"].clone();
        both["queue"] = json!(true);
        assert!(!apply_link(&mut c, &s, &both, None));
        assert!(apply_link(&mut c, &s, &envelope["action"], None));
        c.record_link_result(&envelope, true);
        assert!(!apply_link(&mut c, &s, &envelope["action"], None));
        let steer = wire.try_recv().unwrap();
        assert_eq!(steer["method"], "turn/steer");
        assert_eq!(steer["params"]["expectedTurnId"], "busy-1");
        assert!(!steer.to_string().contains("mine.pdf"));
        let pending = shared_snapshot(&mut c, &s, &watchers);
        assert!(pending["private"]["phone"]["view"]["messageAck"].is_null());
        assert_eq!(
            pending["private"]["phone"]["view"]["rows"]
                .as_array()
                .unwrap()
                .last()
                .unwrap()["text"],
            "extra context"
        );
        assert!(c.take_steer_receipts().is_empty());
        let ctx = Context::default();
        assert!(!c.can_link_command("phone", "a", &envelope["action"]));
        c.record_link_result(&envelope, false);
        assert!(c.take_steer_receipts().is_empty());
        c.dispatch_packet(&ctx, json!({"id":steer["id"],"result":{"turnId":"busy-1"}}));
        assert!(!c.can_link_command("phone", "a", &envelope["action"]));
        assert!(c.can_link_command("other", "a", &envelope["action"]));
        c.record_link_result(&envelope, false);
        let after = shared_snapshot(&mut c, &s, &watchers);
        assert_eq!(
            after["private"]["phone"]["view"]["messageAck"],
            json!({"id":"text-one","accepted":true})
        );
        assert!(after["private"]["other"]["view"]["messageAck"].is_null());
        assert!(after["messageAck"].is_null());
        assert_eq!(
            c.take_steer_receipts(),
            [json!({"receipt":"nonce","accepted":true})]
        );
        assert!(c.take_steer_receipts().is_empty());
        c.dispatch_packet(&ctx,json!({"method":"item/completed","params":{"threadId":"a","turnId":"busy-1",
          "item":{"type":"userMessage","id":"original","clientId":steer["params"]["clientUserMessageId"],"content":[{"type":"text","text":"extra context"}]}}}));
        assert_eq!(
            c.entries
                .iter()
                .filter(|e| e.body == "extra context")
                .count(),
            1
        );
        envelope["action"]["messageId"] = json!("text-again");
        assert!(c.can_link_command("phone", "a", &envelope["action"]));
        assert!(apply_link(&mut c, &s, &envelope["action"], None));
        c.record_link_result(&envelope, true);
        let wrong = wire.try_recv().unwrap();
        c.dispatch_packet(
            &ctx,
            json!({"id":wrong["id"],"result":{"turnId":"different"}}),
        );
        assert_eq!(
            c.take_steer_receipts(),
            [json!({"receipt":"nonce","accepted":false})]
        );
        assert!(apply_link(&mut c, &s, &envelope["action"], None));
        let failed = wire.try_recv().unwrap();
        c.dispatch_packet(
            &ctx,
            json!({"id":failed["id"],"error":{"message":"turn ended"}}),
        );
        assert_eq!(
            c.entries
                .iter()
                .filter(|e| e.body == "extra context")
                .count(),
            1
        );
        assert_eq!(c.draft, "private desktop input");
        assert_eq!(c.images, ["mine.pdf"]);
        let a = &mut envelope["action"];
        a["steer"] = json!(false);
        a["queue"] = json!(true);
        a["attachment"] = json!({"id":"file-two"});
        assert!(apply_link(&mut c, &s, a, Some("from-phone.pdf")));
        c.record_link_result(&envelope, true);
        let queue = wire.try_recv().unwrap();
        assert_eq!(queue["method"], "thread/queue/add");
        assert!(queue.to_string().contains("from-phone.pdf"));
        c.dispatch_packet(&ctx, json!({"id":queue["id"],"error":{"message":"full"}}));
        let rejected = shared_snapshot(&mut c, &s, &watchers);
        assert_eq!(
            rejected["private"]["phone"]["view"]["uploadAck"],
            json!({"id":"file-two","accepted":false})
        );
        assert_eq!(c.draft, "private desktop input");
        assert_eq!(c.images, ["mine.pdf"]);
        assert!(c.busy);
        c.turn = "busy-2".into();
        assert!(!apply_link(
            &mut c,
            &s,
            &envelope["action"],
            Some("from-phone.pdf")
        ));
        c.pin_link_documents(&[]);
        let cleared = shared_snapshot(&mut c, &s, &watchers);
        assert!(cleared["private"]["phone"]["view"]["uploadAck"].is_null());
    }

    #[tokio::test]
    async fn new_chat_receipt_follows_start_to_turn_and_never_leaks_to_another_pin() {
        let (engine, mut wire) = crate::engine::Engine::test_channel();
        let s = Settings::default();
        let mut c = Chat::with_engine(engine, &s);
        c.ready = true;
        c.active.cwd = "C:/project".into();
        let watchers = [json!({"id":"phone","pin":"draft-1"})];
        let initial = shared_snapshot(&mut c, &s, &watchers);
        let envelope = json!({"source":"phone","pin":"draft-1","action":{"kind":"message","thread":"","turn":"","scope":initial["private"]["phone"]["view"]["scope"],"text":"hello","messageId":"first"}});
        assert_eq!(
            c.with_link_document("phone", "draft-1", false, |c| apply_link(
                c,
                &s,
                &envelope["action"],
                None
            )),
            Some(true)
        );
        c.record_link_result(&envelope, true);
        let ctx = Context::default();
        let start = wire.try_recv().unwrap();
        assert_eq!(start["method"], "thread/start");
        c.dispatch_packet(
            &ctx,
            json!({"id":start["id"],"result":{"thread":{"id":"real","cwd":"C:/project"}}}),
        );
        let interim = shared_snapshot(&mut c, &s, &watchers);
        assert!(interim["private"]["phone"]["view"]["messageAck"].is_null());
        let turn = wire.try_recv().unwrap();
        assert_eq!(turn["method"], "turn/start");
        c.dispatch_packet(&ctx, json!({"id":turn["id"],"result":{"turn":{"id":"t"}}}));
        let final_view = shared_snapshot(&mut c, &s, &watchers);
        assert_eq!(
            final_view["private"]["phone"]["view"]["messageAck"],
            json!({"id":"first","accepted":true})
        );
        let mut wrong = json!({});
        c.attach_link_receipt("phone", "real", &mut wrong);
        assert_eq!(wrong, json!({}));
    }

    #[tokio::test]
    async fn preferences_validate_capability_route_and_approval_boundaries() {
        let (engine, mut wire) = crate::engine::Engine::test_channel();
        let s = Settings::default();
        let mut c = Chat::with_engine(engine, &s);
        c.ready = true;
        c.active.id = "a".into();
        c.turn = "t".into();
        c.busy = true;
        c.models = vec!["abc".into(), "xyz".into()];
        c.efforts.insert("xyz".into(), vec!["high".into()]);
        c.fast_tiers.insert("xyz".into(), "priority".into());
        c.use_model(false, "abc");
        let mut v = snapshot(&c);
        assert!(v["prefs"].is_null());
        options::advertise(&c, &s, &mut v, &s.models());
        assert_eq!(v["choices"][1]["id"], "xyz");
        let mut p =
            json!({"model":"xyz","pool":false,"tier":"fast","plan":true,"effort":"invalid"});
        assert!(!options::apply(&mut c, &s, &p));
        assert_eq!(c.model, "abc");
        p["effort"] = "high".into();
        p["pool"] = true.into();
        assert!(!options::apply(&mut c, &s, &p));
        p["pool"] = false.into();
        assert!(options::apply(&mut c, &s, &p));
        let msg = wire.try_recv().unwrap();
        assert_eq!(msg["method"], "thread/settings/update");
        assert_eq!(msg["params"]["threadId"], "a");
        assert_eq!(msg["params"]["serviceTier"], "priority");
        assert!(c.plan_mode);
        assert_eq!(c.effort, "high");
    }

    #[tokio::test]
    async fn remote_failed_turn_forwards_structured_reason_without_raw_diagnostics() {
        let (engine, _rx) = crate::engine::Engine::test_channel();
        let mut c = Chat::with_engine(engine, &Settings::default());
        c.ready = true;
        c.active.id = "chat".into();
        c.dispatch_packet(
            &Context::default(),
            json!({"method":"turn/started","params":{"threadId":"chat","turn":{"id":"t1"}}}),
        );
        c.dispatch_packet(
            &Context::default(),
            json!({"method":"turn/completed","params":{"threadId":"chat","turn":{
                "id":"t1",
                "status":"failed",
                "error":{
                    "message":"unexpected status 401 Unauthorized: secret token C:\\private\\key",
                    "codexErrorInfo":{"httpConnectionFailed":{"httpStatusCode":401}}
                }
            }}}),
        );
        let state = snapshot(&c);
        let row = &state["rows"][0];
        assert_eq!(row["kind"], "failed");
        assert_eq!(row["reason"], "AUTH");
        assert!(!state.to_string().contains("secret"));
        assert!(!state.to_string().contains("private"));
    }

    #[tokio::test]
    async fn link_preferences_expose_codex_auth_and_allow_idle_route_switch() {
        let (engine, mut wire) = crate::engine::Engine::test_channel();
        let mut s = Settings::default();
        let mut p = crate::config::Provider {
            name: "Custom".into(),
            base: "https://example.test/v1".into(),
            keys: vec!["k".into()],
            ..Default::default()
        };
        p.sync_models(&["gpt-6.3-astra".into()]);
        s.providers.push(p);
        let mut c = Chat::with_engine(engine, &s);
        c.ready = true;
        c.active.id = "chat-1".into();
        c.active.cwd = "C:/project".into();
        c.active.provider = "openai".into();
        c.models = vec!["gpt-6.3-astra".into()];
        c.use_model(false, "gpt-6.3-astra");
        // Simulate account/read returning no signed-in Codex account.
        c.rpc("account/read", json!({"refreshToken":false}));
        let req = wire.try_recv().unwrap();
        c.dispatch_packet(
            &Context::default(),
            json!({"id":req["id"],"result":{"account":null}}),
        );
        assert_eq!(c.codex_signed_in(), Some(false));
        let mut v = snapshot(&c);
        options::advertise(&c, &s, &mut v, &s.models());
        assert_eq!(v["codexSignedIn"], false);
        assert!(
            v["choices"]
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m["pool"] == true && m["id"] == "gpt-6.3-astra")
        );
        // Unsigned Codex send fails fast without starting a thread or sending RPCs.
        c.draft = "hi".into();
        c.send();
        assert!(!c.busy && !c.error.is_empty());
        assert!(wire.try_recv().is_err());
        // Switching an idle non-temporary chat from Codex to routed pool succeeds via Link.
        let switch =
            json!({"model":"gpt-6.3-astra","pool":true,"effort":"high","tier":"","plan":false});
        assert!(options::apply(&mut c, &s, &switch));
        assert!(c.pool && c.model == "gpt-6.3-astra" && c.effort == "high");
        // Next send unsubscribes to switch route cleanly onto codex_relay.
        c.send();
        assert!(c.busy);
        assert_eq!(wire.try_recv().unwrap()["method"], "thread/unsubscribe");
        // Temporary non-draft chats still refuse route switching.
        c.busy = false;
        c.temporary = true;
        let back = json!({"model":"gpt-6.3-astra","pool":false,"effort":"","tier":"","plan":false});
        assert!(!options::apply(&mut c, &s, &back));
    }

    #[test]
    fn cloud_sync_backs_off_and_tracks_failed_hashes_and_conflicts() {
        let mut state = CloudSync::default();
        let now = Instant::now();
        assert!(state.can_run(now));

        // Read failure triggers exponential backoff instead of immediate retry.
        state.reading = true;
        state.failed(None, false);
        assert!(!state.reading && !state.loaded);
        assert!(!state.can_run(now + Duration::from_secs(4)));
        assert!(state.can_run(now + Duration::from_secs(6)));

        // Successful read loads revision 1.
        state.reading = true;
        assert!(!state.succeeded(1));
        assert!(state.loaded && state.revision == 1 && state.failures == 0);

        // Permanent write failure records failed_hash and respects retryAfter.
        state.writing = true;
        state.pending_hash = "doc-bad".into();
        state.failed(Some(12), false);
        assert!(!state.writing && state.loaded);
        assert_eq!(state.failed_hash.as_deref(), Some("doc-bad"));
        assert!(!state.can_run(now + Duration::from_secs(10)));

        // Conflict forces re-read and clears failed_hash.
        state.writing = true;
        state.pending_hash = "doc-stale".into();
        state.failed(None, true);
        assert!(!state.writing && !state.loaded && state.failed_hash.is_none());

        // Successful write commits hash and revision.
        state.writing = true;
        state.pending_hash = "doc-ok".into();
        assert!(state.succeeded(2));
        assert_eq!(state.revision, 2);
        assert_eq!(state.hash, "doc-ok");
    }
}
