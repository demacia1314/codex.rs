use super::*;
use crate::config::continuity;
use serde_json::{Value as V, json};
use sha2::{Digest, Sha256};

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

fn thread_list(c: &Chat) -> Vec<V> {
    c.history
        .iter()
        .take(24)
        .map(|t| json!({"id":t.id,"title":t.title.chars().take(70).collect::<String>()}))
        .collect()
}

fn snapshot(c: &Chat) -> V {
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
                && (!r.body.trim().is_empty() || (r.user && !r.media.is_empty()))
        })
        .take(36)
    {
        // A child activity otherwise contains just raw model and thread IDs.
        let named;
        let body = if entry.agent_slot.is_some() {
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
        if entry.file_change {
            row["kind"] = "diff".into();
        } else if !entry.label.is_empty() {
            row["kind"] = "output".into();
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
    let threads = thread_list(c);
    let (approval, request) = approval(c).unzip();
    json!({"rows":rows,"title":c.active.title.chars().take(120).collect::<String>(),"scope":scope(c),
 "thread":c.active.id,"turn":c.turn,"busy":c.busy,"working":c.link_working(),"threads":threads,"approval":approval,"request":request,"model":c.effective_model(),"independent":true,"stats":options::metrics(c)})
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
                        .inner_margin(16),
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
    fn remote(&mut self, watchers: &[V], envelope: &V, file: Option<&str>) -> bool {
        let a = &envelope["action"];
        let pin = envelope["pin"].as_str().unwrap_or_default();
        let source = envelope["source"].as_str().unwrap_or_default();
        let settings = &self.settings;
        if pin.is_empty() {
            return file.is_none()
                && a["preferences"].is_null()
                && a["steer"].is_null()
                && a["queue"].is_null()
                && a["messageId"].is_null()
                && apply_link(&mut self.chat, settings, a, None);
        }
        if !watchers
            .iter()
            .any(|w| w["id"] == source && w["pin"] == pin)
        {
            return false;
        }
        self.chat
            .with_link_document(source, pin, false, |c| apply_link(c, settings, a, file))
            .unwrap_or(false)
    }
    pub(super) fn link_tick(&mut self, ctx: &Context) {
        let before = self.devices.pending();
        let actions = self.devices.tick(ctx);
        let watchers = self.devices.watchers().to_vec();
        self.chat.pin_link_documents(&watchers);
        if self.devices.needs_save() && continuity::write(FILE, &self.devices.session).is_err() {
            self.devices
                .error(tr("登录状态保存失败", "Could not save sign-in state"));
        }
        if self.devices.pending() > before {
            self.notice = tr(
                "收到连接请求，请在右下角的设备与好友中确认",
                "Connection request · Open Devices & friends at the bottom right",
            )
            .into();
        }
        for action in actions {
            let ok = if action["action"]["attachment"].is_object() {
                // File jobs run independently of the UI, worker and long poll.
                if let Ok(home) = crate::runtime::home()
                    && self.devices.receive_attachment(
                        ctx,
                        &action,
                        home.join("media").join("link"),
                        prepare_link_file,
                    )
                {
                    self.notice = tr("Link · 正在接收附件…", "Link · Receiving attachment…").into();
                    continue;
                }
                false
            } else {
                self.remote(&watchers, &action, None)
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
            let accepted = self.remote(&watchers, &action, Some(file.path()));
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
        let chat = &mut self.chat;
        let settings = &self.settings;
        self.devices.publish(ctx, || {
            build_snapshot(chat, settings, &watchers, &self.cache_models)
        });
    }
}

#[cfg(test)]
fn shared_snapshot(chat: &mut Chat, settings: &Settings, watchers: &[V]) -> V {
    build_snapshot(chat, settings, watchers, &settings.models())
}

fn build_snapshot(
    chat: &mut Chat,
    settings: &Settings,
    watchers: &[V],
    pool_models: &[String],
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
    for w in watchers.iter().take(4) {
        let (Some(source), Some(pin)) = (w["id"].as_str(), w["pin"].as_str()) else {
            continue;
        };
        let mut view = chat
            .with_link_document(source, pin, true, |c| {
                if c.link_loading {
                    return json!({"independent":true,"loading":c.busy,"unavailable":!c.busy});
                }
                let mut v = if !pin.starts_with("draft-") && main["thread"] == pin {
                    main.clone()
                } else {
                    snapshot(c)
                };
                options::advertise(c, settings, &mut v, pool_models);
                v
            })
            .unwrap_or_else(|| {
                if chat.reading_history(pin) || (!chat.ready && chat.waiting("initialize")) {
                    json!({"independent":true,"loading":true})
                } else {
                    json!({"independent":true,"unavailable":true})
                }
            });
        if !view["threads"].is_array() {
            view["threads"] = main["threads"].clone();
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
    let name = path.to_str()?;
    if crate::media::video(name) {
        // Decode in the transfer thread rather than blocking egui.
        return crate::media::video_sheet(name, false)
            .ok()
            .map(|(_, file)| file.into());
    }
    Some(path.into())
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
    let text = a["text"].as_str().unwrap_or_default();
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
                && c.draft.is_empty()
                && c.images.is_empty()
                && (!text.trim().is_empty() || file.is_some())
                && text.len() <= 16000
                && a["attachment"].is_object() == file.is_some() =>
        {
            if !options::apply(c, s, &a["preferences"]) {
                return false;
            }
            c.draft = text.into();
            if let Some(file) = file {
                c.images.push(file.into());
            }
            c.send();
            if !c.busy {
                c.draft.clear();
                c.images.clear();
                return false;
            }
        }
        "settings" if a["preferences"].is_object() => {
            return options::apply(c, s, &a["preferences"]);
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
mod tests {
    use super::*;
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
        let after = shared_snapshot(&mut c, &s, &watchers);
        assert_eq!(after["private"]["phone"]["view"]["thread"], "target");
        assert!(std::iter::from_fn(|| wire.try_recv().ok()).all(|q| q["method"] != "thread/read"));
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
        let mut envelope = json!({"source":"phone","pin":"a","action":{"kind":"message","thread":"a","turn":"busy-1","scope":scope(&c),"text":"extra context","steer":true,"messageId":"text-one"}});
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
        let ctx = Context::default();
        c.dispatch_packet(&ctx, json!({"id":steer["id"],"result":{}}));
        let after = shared_snapshot(&mut c, &s, &watchers);
        assert_eq!(
            after["private"]["phone"]["view"]["messageAck"],
            json!({"id":"text-one","accepted":true})
        );
        assert!(after["private"]["other"]["view"]["messageAck"].is_null());
        assert!(after["messageAck"].is_null());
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
}
