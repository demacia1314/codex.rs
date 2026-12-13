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
 "thread":c.active.id,"turn":c.turn,"busy":c.busy,"threads":threads,"approval":approval,"request":request,"model":c.model})
}
impl App {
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
            "stop" if c.busy && !c.turn.is_empty() => c.stop(),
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
                "收到连接请求，请在设置 → 设备与好友中确认",
                "Connection request · Settings → Devices & friends",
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
