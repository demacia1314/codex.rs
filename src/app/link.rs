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
fn snapshot(c: &Chat) -> V {
    let mut remaining = 16000;
    let mut rows = Vec::new();
    for entry in c
        .entries
        .iter()
        .rev()
        .filter(|r| r.activity.is_none() && !r.summary && !r.body.trim().is_empty())
        .take(36)
    {
        let mut start = entry.body.len().saturating_sub(remaining);
        while !entry.body.is_char_boundary(start) {
            start += 1;
        }
        let tail = &entry.body[start..];
        if tail.is_empty() {
            break;
        }
        let mut row = json!({"text":tail,"user":entry.user});
        if start != 0 {
            row["truncated"] = true.into();
        }
        if entry.file_change {
            row["kind"] = "diff".into();
        } else if !entry.label.is_empty() {
            row["kind"] = "output".into();
        }
        rows.push(row);
        remaining -= tail.len();
        if start != 0 || remaining == 0 {
            break;
        }
    }
    rows.reverse();
    let threads: Vec<_> = c
        .history
        .iter()
        .take(24)
        .map(|t| json!({"id":t.id,"title":t.title.chars().take(70).collect::<String>()}))
        .collect();
    let (approval, request) = approval(c).unzip();
    json!({"rows":rows,"title":c.active.title.chars().take(120).collect::<String>(),"scope":scope(c),
 "thread":c.active.id,"turn":c.turn,"busy":c.busy,"working":c.any_busy(),"threads":threads,"approval":approval,"request":request,"model":c.model})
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
}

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
    fn remote(&mut self, a: &V) -> bool {
        let c = &mut self.chat;
        if a["scope"] != scope(c)
            || a["thread"] != c.active.id
            || a["turn"] != c.turn
            || c.loading.is_some()
            || !c.ready
        {
            return false;
        }
        let text = a["text"].as_str().unwrap_or_default();
        match a["kind"].as_str().unwrap_or_default() {
            "message"
                if !c.busy
                    && c.draft.is_empty()
                    && c.images.is_empty()
                    && !text.trim().is_empty()
                    && text.len() <= 16000 =>
            {
                c.draft = text.into();
                c.send();
                if !c.busy {
                    c.draft.clear();
                    return false;
                }
            }
            "open" if c.draft.is_empty() && c.images.is_empty() && !c.submitting() => {
                let Some(t) = c.history.iter().find(|t| t.id == text).cloned() else {
                    return false;
                };
                c.navigate(t);
                self.reset_view();
            }
            "new" if !c.submitting() && c.draft.is_empty() && c.images.is_empty() => {
                let cwd = c.active.cwd.clone();
                self.new_chat(cwd);
            }
            "stop" if c.busy && !c.turn.is_empty() => c.stop_via_link(),
            "allow" | "deny" if approval(c).is_some_and(|(id, _)| a["approval"] == id) => {
                c.approve(a["kind"] == "allow")
            }
            _ => return false,
        }
        true
    }
    pub(super) fn link_tick(&mut self, ctx: &Context) {
        let before = self.devices.pending();
        let actions = self.devices.tick(ctx);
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
            let ok = self.remote(&action["action"]);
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
        self.devices.publish(ctx, || snapshot(&self.chat));
    }
}
