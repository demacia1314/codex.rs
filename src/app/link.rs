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
        rows.push(json!({"text":tail,"user":entry.user}));
        remaining -= tail.len();
        if remaining == 0 {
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
fn link_id() -> ViewportId {
    ViewportId::from_hash_of("codex-rs-link")
}
impl App {
    pub(super) fn open_link(&mut self, ctx: &Context) {
        if self.link_open {
            ctx.send_viewport_cmd_to(link_id(), ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd_to(link_id(), ViewportCommand::Focus);
        }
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
        let builder = ViewportBuilder::default()
            .with_title("codex.rs · Link")
            .with_inner_size([426., 684.])
            .with_min_inner_size([350., 420.])
            .with_window_level(level);
        let en = crate::i18n::english();
        ctx.show_viewport_immediate(link_id(), builder, |ctx, class| {
            if class == ViewportClass::Embedded {
                Window::new("codex.rs · Link")
                    .default_size([415., 600.])
                    .open(&mut self.link_open)
                    .show(ctx, |ui| self.devices.show(ui, en));
                return;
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
            self.open_link(ui.ctx());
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
