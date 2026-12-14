//! Label permissions by the *host* device. A phone never exposes desktop
//! controls. The relay intentionally withholds the peer type until connected.
use super::*;

pub(super) fn choices(en: bool, mobile: bool) -> [&'static str; 3] {
    let off = tr(en, "不共享", "Off");
    if mobile {
        [off, tr(en, "仅状态", "Status"), tr(en, "可留言", "Notes")]
    } else {
        [
            off,
            tr(en, "看对话", "View chats"),
            tr(en, "可操作", "Control"),
        ]
    }
}

pub(super) fn scope(en: bool, mobile: bool, level: &V) -> &'static str {
    match (mobile, level.as_u64()) {
        (true, Some(1)) => tr(en, "仅查看手机状态", "Phone status only"),
        (true, Some(2)) => tr(en, "可向手机留言", "Can send notes"),
        (false, Some(1)) => tr(en, "仅查看共享对话", "View shared chat"),
        (false, Some(2)) => tr(en, "可操作 Codex", "Control Codex"),
        _ => tr(en, "未共享", "Not shared"),
    }
}

pub(super) fn explain(en: bool, mobile: bool, level: &V) -> &'static str {
    let l = |a, b| tr(en, a, b);
    match (mobile, level.as_u64()) {
        (true, Some(1)) => l(
            "对方能看到手机名和在线状态，不能留言或查看对话。",
            "They can see this phone’s name and status. No notes or chat access.",
        ),
        (true, Some(2)) => l(
            "连接后可向本机留言，不能查看对话或操作手机。",
            "They can send notes after connecting. They cannot see chats or control this phone.",
        ),
        (false, Some(1)) => l(
            "连接后可查看这台电脑共享的对话，不能发消息或审批操作。",
            "They can read the shared conversation, but cannot send prompts or approve actions.",
        ),
        (false, Some(2)) => l(
            "连接后可切换对话、发指令、停止任务或批准工具调用，可能改动本机文件。",
            "They can switch chats, send prompts, stop tasks and approve tools that may change files.",
        ),
        _ => l(
            "对方看不到这台设备，也不能申请连接。好友仍能看到你的在线和工作状态。",
            "This device stays hidden. Your friend can still see your online and working status.",
        ),
    }
}

pub(super) fn grant_note(en: bool) -> &'static str {
    tr(
        en,
        "权限仅适用于本机。修改后会断开双方现有连接，再次连接需你同意。",
        "This setting applies here only. Changes end existing connections with this friend. Each connection needs your approval.",
    )
}

pub(super) fn device_art(device: &V) -> Art {
    if device["mobile"] == true {
        Art::Phone
    } else if device["online"] == true && device["connected"] == true {
        Art::Monitor
    } else {
        Art::Network
    }
}

pub(super) fn peer_scope(en: bool, device: &V) -> &'static str {
    if device["connected"] == true && device["online"] == true {
        scope(en, device["mobile"] == true, &device["level"])
    } else if device["level"] == 2 {
        tr(en, "可互动", "Interactive")
    } else {
        tr(en, "仅查看", "View only")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unconfirmed_type_never_promises_pc_control() {
        let mut device = json!({"level":2,"mobile":false,"online":true,"connected":false});
        assert!(device_art(&device) == Art::Network);
        assert_eq!(peer_scope(true, &device), "Interactive");
        device["connected"] = true.into();
        assert!(device_art(&device) == Art::Monitor);
        assert_eq!(peer_scope(true, &device), "Control Codex");
        device["mobile"] = true.into();
        assert!(device_art(&device) == Art::Phone);
        assert_eq!(peer_scope(true, &device), "Can send notes");
        device["level"] = 1.into();
        assert_eq!(peer_scope(true, &device), "Phone status only");
        assert_eq!(scope(true, true, &V::Null), "Not shared");
    }
}
