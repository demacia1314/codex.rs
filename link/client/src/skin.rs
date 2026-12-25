//! One set of pixel controls, with hit targets independent from animated paint.
use super::*;

fn ink(ui: &Ui) -> Color32 {
    ui.visuals().text_color()
}
fn border(ui: &Ui) -> Color32 {
    ui.visuals().widgets.noninteractive.bg_stroke.color
}
pub(super) fn hover(ui: &Ui, r: &Response) -> (f32, f32) {
    let t = ui.style().animation_time;
    let over =
        ui.ctx()
            .animate_bool_with_time(r.id.with("lit"), r.hovered() || r.has_focus(), t * 0.75);
    let down =
        ui.ctx()
            .animate_bool_with_time(r.id.with("down"), r.is_pointer_button_down_on(), t * 0.38);
    (over, down)
}

pub(super) fn button(ui: &mut Ui, text: &str, primary: bool) -> bool {
    desktop::button(ui, text, primary, false)
}

pub(super) fn card(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    let p = ui.painter().clone();
    let under = p.add(Shape::Noop);
    let area = Frame::new()
        .inner_margin(10)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            content(ui);
        })
        .response
        .rect;
    if ui.is_rect_visible(area) {
        p.set(
            under,
            desktop::frame_shape(
                &p,
                area,
                ui.visuals().faint_bg_color,
                Stroke::new(1_f32, border(ui)),
            ),
        );
    }
    ui.add_space(3.);
}

pub(super) fn notice_text(en: bool, message: &str) -> &str {
    let l = |a, b| tr(en, a, b);
    match message {
        "Message unconfirmed" => l(
            "电脑未确认接收，草稿已保留。请先检查会话，避免重复发送。",
            "No PC receipt. Draft kept. Check the chat before resending.",
        ),
        "Fork declined" => l(
            "分支未创建，原对话已保留",
            "Fork rejected. Original chat kept.",
        ),
        "Fork unconfirmed" => l(
            "分支未确认，请查看对话列表",
            "Fork unconfirmed. Check history.",
        ),
        "Message declined" => l(
            "消息未被接收，请检查会话状态再试。草稿已保留。",
            "Message not accepted. Draft kept. Check the chat before retrying.",
        ),
        "LOGOUT_UNCONFIRMED" => l(
            "[LOGOUT_UNCONFIRMED] 本机已退出。请在其他设备上移除此设备以撤销远程访问。",
            "[LOGOUT_UNCONFIRMED] Signed out locally. Remove this device on another device to revoke remote access.",
        ),
        "Session expired" => l(
            "登录已失效，请重新登录 codex.rs 账号。",
            "Your session ended. Sign in with your codex.rs account again.",
        ),
        transport::OFFLINE => l("连接中断，正在重连…", "Connection lost. Reconnecting…"),
        "Network unavailable" | "Could not reach Link. Check your connection and try again." => l(
            "暂时无法连接 Link，请检查网络后重试。",
            "Could not reach Link. Check your connection and try again.",
        ),
        "TLS unavailable" => l(
            "无法建立安全连接，请检查系统时间和网络。",
            "Secure connection unavailable. Check your clock and network.",
        ),
        "Check username and password" => l(
            "登录失败，请检查 codex.rs 账号和密码。",
            "Sign-in failed. Check your codex.rs username and password.",
        ),
        "Username unavailable" => l(
            "此账号不可用，请换一个账号名。",
            "Choose another username. This one is unavailable.",
        ),
        "Registration paused" => l(
            "管理员已暂停注册。已有账号仍可直接登录。",
            "Registration is paused. Existing users can still sign in.",
        ),
        "Invalid or expired invitation" => l(
            "邀请码无效、已使用或已过期，请向管理员索取新码。",
            "This invite is invalid, used or expired. Ask your administrator for a new code.",
        ),
        "Slow down and try again" => l(
            "操作过于频繁，请稍后重试。",
            "Too many attempts. Please wait before trying again.",
        ),
        "Friend request unavailable" => l(
            "申请未发送，请核对对方的 codex.rs 账号和已有申请。",
            "Request not sent. Check the codex.rs username and your pending requests.",
        ),
        "Device offline" => l(
            "目标设备已离线，请在它上线后重试。",
            "That device is offline. Retry when it reconnects.",
        ),
        "Permission denied" => l(
            "操作未获许可，请检查共享权限和连接状态。",
            "Access denied. Check sharing permissions and connection status.",
        ),
        "Invalid input" => l(
            "提交的内容无效，请核对后重试。",
            "Invalid input. Check the entries and retry.",
        ),
        "Valid email required" => l("请输入有效的邮箱地址。", "Enter a valid email address."),
        "Email already in use" => l(
            "此邮箱已被其他账号绑定，请更换其他邮箱。",
            "This email is already bound to another account.",
        ),
        "Email unchanged" => l(
            "新邮箱与当前绑定邮箱相同。",
            "That email is already linked to your account.",
        ),
        "Email reset is not configured" => l(
            "服务端尚未配置邮箱发信，请联系管理员重置密码。",
            "Email reset is not configured on the server. Contact your administrator.",
        ),
        "Failed to send verification email" => l(
            "验证码邮件发送失败，请稍后重试或联系管理员。",
            "Failed to send verification email. Retry later or contact your admin.",
        ),
        "Invalid or expired reset code" => l(
            "验证码无效、已过期或错误次数过多，请重新获取。",
            "Reset code is invalid, expired, or locked. Request a new code.",
        ),
        "Invalid or expired verification code" => l(
            "验证码无效、已过期或错误次数过多，请重新获取。",
            "Verification code is invalid, expired, or locked. Request a new code.",
        ),
        "Busy · retry" => l(
            "发送队列已满，请稍后重试。",
            "The send queue is full. Try again shortly.",
        ),
        _ => message,
    }
}

pub(super) fn notice(ui: &mut Ui, en: bool, message: &str) {
    let text = notice_text(en, message);
    let c = ui.visuals().error_fg_color;
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(3., 16.), Sense::hover());
        ui.painter().rect_filled(r, 0, c);
        ui.add(Label::new(RichText::new(text).size(14.).color(c)).wrap());
    });
}

pub(super) fn info(ui: &mut Ui, message: &str) {
    let c = tint(ui);
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(3., 16.), Sense::hover());
        ui.painter().rect_filled(r, 0, c);
        ui.add(Label::new(RichText::new(message).size(13.5).color(c)).wrap());
    });
}

pub(super) fn heading(ui: &mut Ui, name: &str) {
    ui.add_space(4.);
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(4., 17.), Sense::hover());
        ui.painter().rect_filled(rect, 0, tint(ui));
        ui.add(Label::new(RichText::new(name).size(19.).strong()).wrap());
    });
}

/// A full-width row with a fixed hit rectangle while feedback animates.
fn thread_row(
    ui: &mut Ui,
    id: Id,
    label: &str,
    art: Art,
    selected: bool,
    disclosure: bool,
) -> bool {
    let (_, rect) = ui.allocate_space(vec2(ui.available_width(), 44.));
    let r = ui.interact(rect, id, Sense::click());
    let (over, down) = hover(ui, &r);
    let p = ui.painter();
    let mint = tint(ui);
    let fg = if selected {
        mint
    } else {
        ink(ui).lerp_to_gamma(mint, over)
    };
    let bg = ui
        .visuals()
        .faint_bg_color
        .lerp_to_gamma(mint, if selected { 0.10 } else { over * 0.05 });
    desktop::frame(
        p,
        rect.shrink(down),
        bg,
        Stroke::new(
            1_f32,
            if selected {
                mint.gamma_multiply(0.50)
            } else {
                border(ui)
            },
        ),
    );
    paint(ui, art, rect.left_center() + vec2(21., 0.), 22., over);
    let name = WidgetText::from(RichText::new(label).size(14.5)).into_galley(
        ui,
        Some(TextWrapMode::Truncate),
        (rect.width() - 72.).max(1.),
        TextStyle::Body,
    );
    p.galley(
        rect.left_center() + vec2(41., down - 0.5 * name.size().y),
        name,
        fg,
    );
    if disclosure {
        let progress = ui.ctx().animate_bool(r.id.with("caret"), selected);
        for i in -2..=2i32 {
            let point = rect.right_center()
                + vec2(
                    -18. + i as f32 * 2.,
                    (1. - i.abs() as f32) * 2. * (1. - 2. * progress),
                );
            p.rect_filled(Rect::from_center_size(point, Vec2::splat(2.5)), 0, fg);
        }
    } else if selected {
        p.rect_filled(
            Rect::from_center_size(rect.right_center() - vec2(16., 0.), Vec2::splat(6.)),
            0,
            mint,
        );
    }
    r.widget_info(|| {
        WidgetInfo::selected(
            WidgetType::SelectableLabel,
            ui.is_enabled(),
            selected,
            label,
        )
    });
    r.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

pub(super) fn thread_menu(ui: &mut Ui, en: bool, device: &str, view: &V) -> Option<String> {
    let id = ui.make_persistent_id(("threads", device));
    let mut state =
        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false);
    let title = tr(en, "切换主机会话", "Switch host conversation");
    if thread_row(ui, id.with("tab"), title, Art::Chat, state.is_open(), true) {
        state.toggle(ui);
    }
    let mut choice = None;
    state.show_body_unindented(ui, |ui| {
        let threads = array(&view["threads"]);
        if threads.is_empty() {
            ui.weak(tr(en, "暂无其他会话", "No other conversations"));
        }
        for item in threads {
            let key = txt(&item["id"]);
            if key.is_empty() {
                continue;
            }
            let active = item["id"] == view["thread"];
            let label = display_title(txt(&item["title"]), en, false);
            let state = task_label(item, en);
            let named;
            let label = if state.is_empty() {
                label
            } else {
                named = format!("{state} · {label}");
                &named
            };
            if thread_row(ui, id.with(("item", key)), label, Art::Files, active, false) {
                if !active || view["loading"] == true || view["unavailable"] == true {
                    choice = Some(key.to_owned());
                }
                ui.close();
            }
        }
    });
    if choice.is_some() {
        state.set_open(false);
        state.store(ui.ctx());
    }
    choice
}

pub(super) fn identity(ui: &mut Ui, art: Art, title: &str, secondary: &str) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(40., 44.), Sense::hover());
        paint(ui, art, rect.center(), 35., 0.);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 3.;
            ui.label(RichText::new(title).strong().size(17.));
            ui.label(
                RichText::new(secondary)
                    .size(13.)
                    .color(ui.visuals().weak_text_color()),
            );
        });
    });
}

pub(super) fn editor(
    ui: &mut Ui,
    art: Art,
    edit: TextEdit<'_>,
    hint: &str,
    accent: Option<Color32>,
) -> Response {
    let p = ui.painter().clone();
    let bg = p.add(Shape::Noop);
    let r = ui.add(
        edit.frame(false)
            .margin(Margin {
                left: 36,
                right: 9,
                top: 9,
                bottom: 9,
            })
            .desired_width(f32::INFINITY),
    );
    let (over, _) = hover(ui, &r);
    let line = if let Some(tint) = accent {
        border(ui).lerp_to_gamma(tint, if r.has_focus() { 1. } else { 0.58 + 0.3 * over })
    } else {
        border(ui).lerp_to_gamma(desktop::accent(ui), over)
    };
    p.set(
        bg,
        desktop::frame_shape(
            &p,
            r.rect,
            ui.visuals().extreme_bg_color,
            Stroke::new(1_f32, line),
        ),
    );
    paint(ui, art, r.rect.left_center() + vec2(18., 0.), 20., over);
    r.on_hover_text(hint)
}

pub(super) fn enter(ui: &mut Ui, page: Id) -> f32 {
    let id = Id::new("link-enter");
    let now = ui.input(|i| i.time);
    let start = ui.data_mut(|d| {
        let state = d.get_temp_mut_or_insert_with(id, || (page, now));
        if state.0 != page {
            *state = (page, now)
        }
        state.1
    });
    let elapsed = (now - start) as f32;
    if ui.style().animation_time <= 0. {
        return 1.;
    }
    let t = (elapsed / 0.18).clamp(0., 1.);
    if t < 1. {
        ui.multiply_opacity(1. - 0.6 * (1. - t).powi(3));
        ui.ctx().request_repaint();
    }
    elapsed
}
