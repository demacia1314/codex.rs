use super::*;

struct Phone {
    app: Link,
    ctx: Context,
    size: Vec2,
    rx: tokio::sync::mpsc::Receiver<V>,
}

impl Phone {
    fn new(size: Vec2) -> Self {
        let ctx = Context::default();
        ctx.style_mut(|s| {
            s.visuals.override_text_color = Some(NIGHT.text);
            s.animation_time = 0.;
        });
        let mut app = Link::new(V::Null, true);
        let (tx, rx) = tokio::sync::mpsc::channel(16);
        let (_, events) = std::sync::mpsc::sync_channel(1);
        app.net = Some(Transport { tx, events });
        Self { app, ctx, size, rx }
    }
    fn voice_event(&mut self, pos: Pos2, pressed: bool) {
        self.draw(vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                pressed,
                button: PointerButton::Primary,
                modifiers: Modifiers::NONE,
            },
        ]);
    }
    fn press_voice(&mut self) {
        if !self.app.capture.voice {
            let y = self.find("+").y;
            self.tap_at(pos2(31., y));
        }
        let pos = self.find("Hold to talk");
        self.voice_event(pos, true);
    }
    fn release_voice(&mut self, cancel: bool) {
        let pos = self.ctx.input(|i| i.pointer.interact_pos().unwrap());
        self.voice_event(pos - vec2(0., if cancel { 70. } else { 0. }), false);
    }
    fn signed(&mut self) {
        self.app
            .account(json!({"user":"test","token":"fixture","id":"mobile","label":"Android"}));
        self.app.update_roster(json!({"devices":[{"label":"Studio PC","id":"pc","user":"test","connected":true,"online":true,"level":2}],
            "friends":[{"user":"alice","accepted":true,"online":true,"level":0}]}));
    }
    fn draw(&mut self, events: Vec<egui::Event>) -> FullOutput {
        self.draw_language(events, true)
    }
    fn draw_language(&mut self, events: Vec<egui::Event>, en: bool) -> FullOutput {
        self.ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
                events,
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default()
                    .frame(Frame::NONE)
                    .show(ctx, |ui| self.app.show(ui, en));
            },
        )
    }
    fn find(&mut self, label: &str) -> Pos2 {
        self.draw(vec![]);
        let shapes = self.draw(vec![]).shapes;
        let mut seen = Vec::new();
        // Modal controls may have the same label as the page below.
        for item in shapes.iter().rev() {
            if let Shape::Text(t) = &item.shape {
                let r = t.visual_bounding_rect();
                if item.clip_rect.contains(r.center()) {
                    if t.galley.text() == label {
                        return r.center();
                    }
                    seen.push(t.galley.text());
                }
            }
        }
        panic!("Missing {label} on {:?}, visible {seen:?}", self.size);
    }
    fn tap(&mut self, label: &str) {
        self.tap_commands(label);
    }
    fn tap_commands(&mut self, label: &str) -> Vec<OutputCommand> {
        let pos = self.find(label);
        self.tap_at(pos)
    }
    fn tap_at(&mut self, pos: Pos2) -> Vec<OutputCommand> {
        let mut commands = Vec::new();
        for pressed in [true, false] {
            let frame = self.draw(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ]);
            commands.extend(frame.platform_output.commands);
        }
        commands
    }
}

#[test]
fn registration_names_the_field_and_disables_repeat_submission() {
    let mut p = Phone::new(vec2(320., 810.));
    p.tap("Register");
    assert_eq!(p.app.auth_mode, AuthMode::Register);
    p.tap("Choose a username");
    assert_eq!(p.app.edit.as_ref().unwrap().field_id(), 0);
    p.app.commit_edit(Some("test_phone".into()));
    p.tap("Create account");
    assert!(!p.app.error.is_empty() && p.rx.try_recv().is_err());
    p.app.inputs[7] = "phone@example.com".into();
    p.app.inputs[1] = "sample".into();
    p.app.inputs[2] = "F456".into();
    p.tap("Create account");
    let req = p.rx.try_recv().unwrap();
    assert_eq!(req["op"], "register");
    assert_eq!(req["email"], "phone@example.com");
    p.tap("Connecting");
    assert!(p.rx.try_recv().is_err());
}

#[test]
fn forgot_password_flow_validates_inputs_and_submits_reset_ops() {
    let mut p = Phone::new(vec2(340., 820.));
    p.tap("Forgot password");
    assert_eq!(p.app.auth_mode, AuthMode::Reset);
    p.tap("Send reset code");
    assert!(!p.app.error.is_empty() && p.rx.try_recv().is_err());
    p.app.inputs[8] = "alice@example.com".into();
    p.tap("Send reset code");
    let req = p.rx.try_recv().unwrap();
    assert_eq!(req["op"], "resetRequest");
    assert_eq!(req["account"], "alice@example.com");
    p.app.busy = false;
    p.app.reset_sent = true;
    p.app.inputs[9] = "123456".into();
    p.app.inputs[10] = "newpass123".into();
    p.app.inputs[11] = "mismatch".into();
    p.tap("Reset password");
    assert!(!p.app.error.is_empty() && p.rx.try_recv().is_err());
    p.app.inputs[11] = "newpass123".into();
    p.tap("Reset password");
    let confirm = p.rx.try_recv().unwrap();
    assert_eq!(confirm["op"], "resetConfirm");
    assert_eq!(confirm["account"], "alice@example.com");
    assert_eq!(confirm["code"], "123456");
    assert_eq!(confirm["password"], "newpass123");
}

#[test]
fn bottom_tabs_and_permissions_are_reachable_without_implicit_grants() {
    let mut p = Phone::new(vec2(306., 700.));
    p.signed();
    p.tap("Friends");
    assert_eq!(p.app.tab, 1);
    p.tap("@alice");
    p.tap("Notes");
    assert_eq!(p.app.confirm.as_ref().unwrap().1["op"], "grant");
    let shield = p.find("Change friend access?");
    let details = p.find("@alice  ·  Notes");
    assert!(
        details.y - shield.y >= 30.,
        "modal title and explanation must leave space for the shield"
    );
    assert!(p.rx.try_recv().is_err());
    p.tap("Cancel");
    assert!(p.app.confirm.is_none());
    p.tap("Me");
    assert_eq!(p.app.tab, 2);
    p.tap("Revoke");
    p.tap("Cancel");
    assert!(p.rx.try_recv().is_err());
}

#[test]
fn phone_sharing_distinguishes_notes_from_desktop_and_rechecks_consent() {
    let mut p = Phone::new(vec2(340., 750.));
    p.signed();
    p.tap("Friends");
    p.tap("@alice");
    p.find("Off");
    p.tap("Status");
    assert_eq!(p.app.confirm.as_ref().unwrap().1["level"], 1);
    p.tap("Cancel");
    assert!(p.rx.try_recv().is_err());
    p.tap("Notes");
    p.tap("Confirm");
    assert_eq!(
        p.rx.try_recv().unwrap(),
        json!({"op":"grant","user":"alice","level":2})
    );
    Arc::make_mut(&mut p.app.data)["links"] = json!([{"id":"tablet","request":"pending","allowed":false,"user":"alice","label":"Tablet","level":1}]);
    p.tap("Allow 30 min");
    Arc::make_mut(&mut p.app.data)["links"][0]["level"] = 2.into();
    p.draw(vec![]);
    assert!(p.app.confirm.is_none() && p.rx.try_recv().is_err());
}

#[test]
fn compact_chat_keeps_picker_and_send_separate_across_rotation() {
    let mut p = Phone::new(vec2(284., 560.));
    p.signed();
    p.tap("Studio PC");
    assert_eq!(p.rx.try_recv().unwrap()["op"], "watch");
    p.app.change_view(json!({"title":"Task","thread":"one","independent":true,"threads":[{"title":"Other","id":"two"}],"rows":[{"text":"Test ".repeat(800)}]}));
    p.tap("Task");
    p.find("Other");
    assert!(p.app.back(&p.ctx));
    assert_eq!(p.app.target, "pc");
    p.size = vec2(662., 276.);
    p.tap("Message Codex");
    assert_eq!(p.app.edit.as_ref().unwrap().field_id(), 5);
    p.app.commit_edit(Some("hi".into()));
    p.tap("Send");
    assert_eq!(p.rx.try_recv().unwrap()["action"]["text"], "hi");
    p.tap("Send");
    assert!(p.rx.try_recv().is_err());
    p.app.view["busy"] = true.into();
    if let Some(t) = &mut p.app.last_mobile_send {
        *t -= Duration::from_secs(1);
    }
    p.tap("Stop");
    p.tap("Cancel");
    assert!(p.rx.try_recv().is_err());
}

#[test]
fn inline_composition_follows_the_keyboard_and_sends_the_latest_text_once() {
    let mut p = Phone::new(vec2(304., 640.));
    p.signed();
    p.tap("Studio PC");
    p.rx.try_recv().unwrap();
    p.app
        .change_view(json!({"title":"Chat","thread":"one","rows":[]}));
    p.tap("Message Codex");
    let initial = p.app.take_inline_bounds(&p.ctx).unwrap();
    assert!(initial[2] >= 170 && initial[3] >= 48);
    for text in ["ni", "你", "你好", "你好\n第二行😀", "你好\n第二行"] {
        p.app.inline_changed(&p.ctx, text.into(), 320, false);
        assert_eq!(p.app.inputs[5], text);
    }
    for height in [350., 268., 202., 152., 96.] {
        p.size.y = height;
        p.draw(vec![]);
        let [x, y, w, h] = p.app.take_inline_bounds(&p.ctx).unwrap();
        assert!(y >= 0 && y + h <= height as i32 && (50..=150).contains(&h));
        let send = p.find("Send");
        assert!(send.x > (x + w) as f32 && send.y < height);
    }
    p.tap("Send");
    assert_eq!(p.rx.try_recv().unwrap()["action"]["text"], "你好\n第二行");
    assert!(p.app.take_inline_bounds(&p.ctx).is_none());
    p.size.y = 640.;
    p.tap("Send");
    assert!(p.rx.try_recv().is_err());
}

#[test]
fn inline_close_and_switch_preserve_drafts_without_crossing_threads() {
    let mut p = Phone::new(vec2(360., 655.));
    p.signed();
    p.tap("Studio PC");
    let one = json!({"thread":"one","rows":[]});
    p.app.change_view(one.clone());
    p.tap("Message Codex");
    p.app.inline_changed(&p.ctx, "原草稿".into(), 50, true);
    assert!(p.app.edit.is_none());
    p.tap("原草稿");
    p.app.inline_changed(&p.ctx, "编辑后".into(), 70, false);
    p.app.change_view(json!({"thread":"two","rows":[]}));
    p.app.inline_changed(&p.ctx, "迟到的输入".into(), 70, true);
    assert!(p.app.inputs[5].is_empty() && p.app.edit.is_none());
    p.app.change_view(one);
    assert_eq!(p.app.inputs[5], "编辑后");
    p.tap("编辑后");
    p.app.account(V::Null);
    p.app.inline_changed(&p.ctx, "过期消息".into(), 70, true);
    assert!(p.app.inputs[5].is_empty() && p.app.drafts.is_empty());
}

#[test]
fn new_mobile_project_draft_sends_a_scoped_folder_id_and_preserves_current_input() {
    for width in [320., 412.] {
        let mut p = Phone::new(vec2(width, 720.));
        p.signed();
        p.tap("Studio PC");
        p.rx.try_recv().unwrap();
        p.app.pin = "one".into();
        let id = "4ae725600af934367949df826f354656";
        p.app.change_view(
            json!({"title":"Main","thread":"one","independent":true,"rows":[],
            "projects":[{"id":"00000000000000000000000000000000","name":"Current repo"},
                        {"id":id,"name":"Notebook","hint":"alex"},
                        {"id":"../escape","name":"Ignore me"}],
            "projectId":"00000000000000000000000000000000"}),
        );
        p.app.inputs[5] = "draft to keep".into();
        assert!(p.app.project_pin("../escape").is_none());
        assert!(
            p.app
                .project_pin("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
                .is_none()
        );
        p.tap("New");
        p.find("Choose a project folder");
        p.find("Current repo");
        p.tap("Notebook");
        let watch = p.rx.try_recv().unwrap();
        let selected = txt(&watch["pin"]);
        assert_eq!(watch["op"], "watch");
        assert_eq!(watch["device"], "pc");
        assert!(
            selected.starts_with("draft-")
                && selected.ends_with(&format!("_p-{id}"))
                && selected.len() <= 96
        );
        assert!(!watch.to_string().contains("Notebook"));
        assert!(p.rx.try_recv().is_err());
        p.app.synced_view(
            &p.ctx,
            json!({"thread":"","independent":true,"rows":[],"projectId":id}),
            true,
        );
        assert!(p.app.inputs[5].is_empty());
        switch_chat(&mut p, "one");
        assert_eq!(p.app.inputs[5], "draft to keep");
    }
}

#[test]
fn only_independent_hosts_offer_chat_switching_and_sync_views_cannot_send() {
    let mut p = Phone::new(vec2(375., 720.));
    p.signed();
    p.tap("Studio PC");
    p.rx.try_recv().unwrap();
    p.app
        .change_view(json!({"title":"Main","thread":"one","rows":[]}));
    p.tap("Main");
    p.find("Message Codex");
    assert!(!dismiss_threads(&p.ctx));
    for (flag, label) in [
        ("loading", "Syncing independent chat…"),
        ("unavailable", "Conversation unavailable"),
    ] {
        let mut state = json!({"title":"Main","thread":"one","independent":true,
            "threads":[{"title":"Choose me","id":"two"}]});
        state[flag] = true.into();
        p.app.change_view(state);
        let center = p.find(label);
        if flag == "loading" {
            assert!(
                (center.x - p.size.x / 2.).abs() < 3.,
                "misaligned loading label at {center:?}"
            );
        }
        let out = p.draw(vec![]);
        assert!(
            !out.shapes
                .iter()
                .any(|s| matches!(&s.shape,Shape::Text(t) if t.galley.text()=="Send"))
        );
        p.tap("Main");
        p.find("Choose me");
        p.tap("Cancel");
        assert!(p.rx.try_recv().is_err());
    }
}

#[test]
fn app_theme_cannot_override_the_mint_actions_dark_text() {
    let mut p = Phone::new(vec2(360., 785.));
    p.find("Sign in");
    let out = p.draw(vec![]);
    let submit = out
        .shapes
        .iter()
        .find_map(|item| match &item.shape {
            Shape::Text(t) if t.galley.text() == "Sign in" => Some(t),
            _ => None,
        })
        .unwrap();
    let color = submit.galley.job.sections[0].format.color;
    assert!(
        color.r() < 50 && color.g() < 50 && color.b() < 50,
        "{color:?}"
    );
}

#[test]
fn expired_connection_and_changed_approval_dismiss_before_confirmation() {
    let mut p = Phone::new(vec2(320., 620.));
    p.signed();
    Arc::make_mut(&mut p.app.data)["links"] = json!([{"id":"desktop","request":"id001","allowed":false,"user":"sam","label":"Studio","level":1}]);
    p.tap("Allow 30 min");
    assert_eq!(p.app.confirm.as_ref().unwrap().1["op"], "permit");
    Arc::make_mut(&mut p.app.data)["links"][0]["request"] = "id002".into();
    p.draw(vec![]);
    assert!(p.app.confirm.is_none() && p.rx.try_recv().is_err());
    Arc::make_mut(&mut p.app.data)["links"] = V::Null;
    p.app.error.clear();
    p.tap("Studio PC");
    assert_eq!(p.rx.try_recv().unwrap()["op"], "watch");
    p.app.change_view(
        json!({"thread":"one","turn":"one","approval":"approval1","request":"perform task"}),
    );
    p.tap("Review");
    assert_eq!(p.app.confirm.as_ref().unwrap().1["action"]["kind"], "allow");
    p.app.view["approval"] = "approval2".into();
    p.draw(vec![]);
    assert!(p.app.confirm.is_none() && p.rx.try_recv().is_err());
}

#[test]
fn mobile_receipts_retire_when_the_host_replies_and_drafts_stay_bounded() {
    let mut p = Phone::new(vec2(285., 615.));
    p.signed();
    p.tap("Studio PC");
    p.app.change_view(json!({"thread":"one","rows":[]}));
    p.app.queued = true;
    p.find("Added to device queue");
    p.app
        .change_view(json!({"thread":"one","rows":[{"text":"Reply"}]}));
    assert!(!p.app.queued);
    let line = p.find("Message Codex");
    p.app.inputs[5] = "new draft\n".repeat(100);
    let draft = p.find(&p.app.inputs[5].clone());
    assert!(draft.y < line.y - 6. && draft.y > line.y - 32.);
    assert!(p.find("Send").y > p.size.y - 55.);
}

#[test]
fn reconnect_has_one_indicator_and_keeps_actionable_errors() {
    let mut p = Phone::new(vec2(320., 620.));
    p.signed();
    p.tap("Studio PC");
    p.app.online = false;
    p.app.error = transport::OFFLINE.into();
    p.find("Reconnecting");
    let out = p.draw(vec![]);
    let notices = out
        .shapes
        .iter()
        .filter(|item| {
            matches!(
                &item.shape, Shape::Text(t) if t.galley.text().to_lowercase().contains("connect")
            )
        })
        .count();
    assert_eq!(notices, 1);
    p.app.error = "Permission denied".into();
    assert_eq!(p.app.mobile_notice(), Some("Permission denied"));
}

#[test]
fn native_clipboard_only_consumes_egui_text_events_once() {
    let mut p = Phone::new(vec2(320., 620.));
    p.signed();
    p.app.copy_requested = true;
    let output = p.ctx.run(RawInput::default(), |ctx| {
        ctx.copy_text("abc\t一\r\n".into());
        ctx.open_url(OpenUrl::new_tab("about:blank"));
        ctx.copy_text("two".into());
        assert_eq!(p.app.take_text_copies(ctx), ["abc\t一\r\n", "two"]);
        assert!(p.app.take_text_copies(ctx).is_empty());
    });
    assert!(matches!(
        output.platform_output.commands.as_slice(),
        [OutputCommand::OpenUrl(_)]
    ));
    assert_eq!(p.app.take_account_copy(), Some("test"));
}

#[test]
fn user_fences_and_incomplete_tail_are_not_rendered_as_copyable_code() {
    let mut p = Phone::new(vec2(295., 740.));
    p.signed();
    p.tap("Studio PC");
    let task = "~~~sh\nuser text\n~~~";
    let tail = "leftover\n~~~\nthis is prose";
    p.app.change_view(json!({"thread":"one","rows":[
        {"user":true,"text":task},
        {"text":tail,"truncated":true}
    ]}));
    p.find(task);
    p.find(tail);
    p.find("Only the end was shared. View the full message on the host.");
    assert!(
        !p.draw(vec![])
            .shapes
            .iter()
            .any(|s| { matches!(&s.shape, Shape::Text(t) if t.galley.text() == "Copy") })
    );
}

#[test]
fn touch_copy_emits_only_the_exact_block_or_literal_request() {
    let command = "echo `keep these`\n~~~x\n  # literal\n~~~";
    let code = "fn test() {\r\n    // 示例\r\n}\r\n";
    for (view, expected) in [
        (
            json!({"thread":"one","rows":[{"text":format!("before\n~~~rust\n{code}~~~\nafter")}]}),
            code,
        ),
        (
            json!({"thread":"one","approval":"review","request":command}),
            command,
        ),
    ] {
        let mut p = Phone::new(vec2(370., 730.));
        p.signed();
        p.tap("Studio PC");
        p.rx.try_recv().unwrap();
        p.app.change_view(view);
        let events = p.tap_commands("Copy");
        assert!(matches!(events.as_slice(), [OutputCommand::CopyText(value)] if value==expected));
        assert!(p.rx.try_recv().is_err() && p.app.confirm.is_none());
        if p.app.view["approval"].is_string() {
            p.tap("Review");
            let events = p.tap_commands("Copy");
            assert!(
                matches!(events.as_slice(), [OutputCommand::CopyText(value)] if value==expected)
            );
            assert!(p.rx.try_recv().is_err() && p.app.confirm.is_some());
            p.tap("Cancel");
            assert!(p.rx.try_recv().is_err() && p.app.confirm.is_none());
        }
    }
}

#[test]
fn compact_shell_copy_hit_target_is_separate_from_the_single_visible_line() {
    let mut p = Phone::new(vec2(284., 600.));
    p.signed();
    p.tap("Studio PC");
    p.rx.try_recv().unwrap();
    p.app
        .change_view(json!({"thread":"one","rows":[{"text":"~~~sh\r\npwd\r\n~~~"}]}));
    let line = p.find("pwd");
    assert!(p.tap_at(line).is_empty());
    let events = p.tap_at(pos2(p.size.x - 43., line.y));
    assert!(matches!(events.as_slice(), [OutputCommand::CopyText(value)] if value=="pwd\r\n"));
    assert!(p.rx.try_recv().is_err() && p.app.edit.is_none());
}

fn attachment_phone() -> Phone {
    let mut p = Phone::new(vec2(300., 690.));
    p.signed();
    p.tap("Studio PC");
    p.rx.try_recv().unwrap();
    p.app.pin = "one".into();
    p.app.change_view(json!({"thread":"one","independent":true,"uploads":true,"stats":{"count":1},"prefs":{},"rows":[]}));
    p
}

fn reply_path(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir()
        .join(format!("pocket-capture-{}-{name}", std::process::id()))
        .join("link-attachments");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(format!("link-{name}"));
    std::fs::write(&file, [0; 4096]).unwrap();
    file
}

fn command(p: &mut Phone) -> V {
    serde_json::from_str(&p.app.take_capture_command().expect("native command")).unwrap()
}

#[test]
fn attachment_picker_closes_ime_and_rejects_callbacks_for_previous_thread() {
    let mut p = attachment_phone();
    p.tap("Message Codex");
    p.app.inline_changed(&p.ctx, "unsent".into(), 60, false);
    p.tap("+");
    assert!(p.app.take_inline_bounds(&p.ctx).is_none());
    p.find("File");
    p.tap("Photo");
    p.find("Video");
    assert!(p.app.back(&p.ctx));
    assert!(p.app.take_capture_command().is_none());
    p.tap("+");
    p.tap("File");
    let request = command(&mut p);
    assert_eq!(request[0], "file");
    p.tap("Send");
    assert!(p.rx.try_recv().is_err());
    p.app
        .change_view(json!({"thread":"two","independent":true,"uploads":true}));
    assert_eq!(command(&mut p), json!(["cancel", request[1]]));
    let file = reply_path("stale.bin");
    let reply = json!([
        request[1],
        "ready",
        file,
        "paper.pdf",
        4096,
        "application/pdf",
        0,
        []
    ]);
    p.app.capture_event(&p.ctx, &reply.to_string(), true);
    assert!(!p.app.capture.active() && !file.exists());
    assert!(p.app.inputs[5].is_empty());
    p.app.change_view(json!({"thread":"one"}));
    assert_eq!(p.app.inputs[5], "unsent");
}

#[test]
fn voice_finish_listen_remove_and_permission_failure_are_local() {
    let mut p = attachment_phone();
    p.press_voice();
    let request = command(&mut p);
    assert_eq!(request[0], "voice");
    p.app.capture_event(
        &p.ctx,
        &json!([request[1], "error", "permission"]).to_string(),
        true,
    );
    assert!(!p.app.capture.active());
    assert!(p.app.error.contains("microphone"));
    assert_eq!(command(&mut p)[0], "cancel");
    p.press_voice();
    let id = command(&mut p)[1].clone();
    p.app
        .capture_event(&p.ctx, &json!([id, "recording"]).to_string(), true);
    p.release_voice(false);
    assert_eq!(command(&mut p), json!(["finish", id]));
    let file = reply_path("sample.wav");
    p.app.capture_event(
        &p.ctx,
        &json!([id, "ready", file, "voice.wav", 4096, "audio/wav", 2, []]).to_string(),
        true,
    );
    p.draw(vec![]);
    assert!(p.app.send_pending.is_some());
    assert!(file.exists());
    assert!(p.find("Sending…").y.is_finite());
}

#[test]
fn non_media_preview_is_visible_and_retry_never_overwrites_another_attachment() {
    let mut p = attachment_phone();
    let file = reply_path("paper.bin");
    p.app.capture.restore(file.clone(), "paper.pdf".to_owned());
    let later = reply_path("later.bin");
    p.app.capture.restore(later.clone(), "later.bin".to_owned());
    assert!(file.exists() && !later.exists());
    for size in [vec2(280., 636.), vec2(562., 226.)] {
        p.size = size;
        let name = p.find("paper.pdf");
        let size = p.find("PDF · 4 KiB");
        assert!(size.y > name.y && name.x < p.find("Remove").x);
        assert!(p.find("Send").y > size.y);
    }
    p.tap("Remove");
    assert!(!file.exists() && p.rx.try_recv().is_err());
}

#[test]
fn thumbnail_preview_is_bounded_and_oversized_files_are_discarded() {
    let mut p = attachment_phone();
    for size in [4096, (48 << 20) + 1] {
        p.tap("+");
        p.tap("Photo");
        p.tap("Take photo");
        let request = command(&mut p);
        let file = reply_path("photo.bin");
        let reply = json!([
            request[1],
            "ready",
            file,
            "shot.jpg",
            size,
            "image/jpeg",
            0,
            vec![-1; 4096]
        ]);
        p.app.capture_event(&p.ctx, &reply.to_string(), true);
        if size == 4096 {
            assert!(p.app.capture.ready());
            let output = p.draw(vec![]);
            assert!(
                output
                    .textures_delta
                    .set
                    .iter()
                    .any(|(_, delta)| delta.image.size() == [64, 64])
            );
            p.tap("Remove");
        } else {
            assert!(p.app.error.contains("48 MiB") && !p.app.capture.active());
        }
        assert!(!file.exists());
        assert_eq!(command(&mut p)[0], "cancel");
    }
}

#[test]
fn revoking_control_stops_recording_and_invalid_names_never_start_uploads() {
    let mut p = attachment_phone();
    p.tap("+");
    p.tap("File");
    let id = command(&mut p)[1].clone();
    let file = reply_path("bad.bin");
    let reply = json!([id, "ready", file, "NUL.txt", 4096, "text/plain", 0, []]);
    p.app.capture_event(&p.ctx, &reply.to_string(), true);
    assert!(p.app.error.contains("Rename") && !file.exists());
    assert_eq!(command(&mut p), json!(["cancel", id]));
    p.press_voice();
    let id = command(&mut p)[1].clone();
    p.app
        .capture_event(&p.ctx, &json!([id, "recording"]).to_string(), true);
    p.find("Recording  0s");
    assert!(p.app.edit.is_none());
    Arc::make_mut(&mut p.app.data)["devices"][0]["level"] = 1.into();
    p.draw(vec![]);
    assert_eq!(command(&mut p), json!(["cancel", id]));
    assert!(!p.app.capture.active() && p.rx.try_recv().is_err());
}

#[test]
fn upload_cancel_keeps_draft_and_prevents_the_last_chunk_from_submitting() {
    for back in [false, true] {
        let mut p = attachment_phone();
        let file = reply_path("cancel-upload.bin");
        p.app.inputs[5] = "attached text".into();
        let (ready, mut commit) = p.app.mock_upload(file.clone());
        p.app.action(&p.ctx, "new", "");
        p.app.action(&p.ctx, "open", "two");
        assert_eq!(p.app.pin, "one");
        assert!(p.rx.try_recv().is_err());
        p.find("37%");
        ready
            .send(Some(json!({"id":"job-1","name":"paper.pdf"})))
            .unwrap();
        if back {
            assert!(p.app.back(&p.ctx));
        } else {
            p.size = vec2(284., 167.);
            p.tap("Cancel");
        }
        p.app.poll_upload(&p.ctx);
        assert!(matches!(
            commit.try_recv(),
            Err(tokio::sync::oneshot::error::TryRecvError::Closed)
        ));
        assert!(p.app.send_pending.is_none() && p.app.capture.ready());
        assert_eq!(p.app.inputs[5], "attached text");
        assert_eq!(p.app.target, "pc");
        assert!(p.rx.try_recv().is_err() && file.exists());
        p.size = vec2(300., 690.);
        switch_chat(&mut p, "two");
        assert!(file.exists() && !p.app.capture.active());
        assert!(p.app.inputs[5].is_empty());
        switch_chat(&mut p, "one");
        assert_eq!(p.app.inputs[5], "attached text");
        p.find("paper.pdf");
        p.tap("Remove");
        assert!(!file.exists());
    }
}

fn submit_to_relay(p: &mut Phone, name: &str) -> std::path::PathBuf {
    let file = reply_path(name);
    p.app.inputs[5] = "attachment text".into();
    let (ready, mut commit) = p.app.mock_upload(file.clone());
    ready
        .send(Some(json!({"id":"job-1","name":"paper.pdf"})))
        .unwrap();
    p.app.poll_upload(&p.ctx);
    assert_eq!(
        p.rx.try_recv().unwrap()["action"]["attachment"]["id"],
        "job-1"
    );
    assert!(commit.try_recv().is_ok() && p.app.upload_percent().is_none());
    assert!(!p.app.cancel_upload() && p.app.delivery_id() == Some("job-1"));
    file
}

fn network_event(p: &mut Phone, event: Event) {
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    p.app.net.as_mut().unwrap().events = rx;
    p.app.published = json!({"mobile":true,"title":"Android"});
    tx.send(event).unwrap();
    p.app.tick(&p.ctx);
}

fn pc_snapshot(pin: &str, view: V) -> Event {
    let mut data = json!({"device":"pc","pin":pin,"revision":7,"devices":[{
        "id":"pc","label":"Studio PC","user":"test","connected":true,"online":true,"level":2
    }]});
    if !view.is_null() {
        data["view"] = view;
    }
    Event::State(data)
}

#[test]
fn loss_during_voice_start_or_recording_always_stops_the_mic() {
    for recording in [false, true] {
        let mut p = attachment_phone();
        p.press_voice();
        let id = command(&mut p)[1].clone();
        if recording {
            p.app
                .capture_event(&p.ctx, &json!([id, "recording"]).to_string(), true);
        }
        network_event(&mut p, Event::SyncLost);
        p.draw(vec![]);
        assert_eq!(command(&mut p), json!(["cancel", id]));
        assert!(!p.app.capture.active());
    }
}

#[test]
fn native_picker_survives_sync_loss_only_for_the_same_authorized_chat() {
    for (case, revoked) in [(0, false), (1, true), (2, false), (3, false)] {
        let mut p = attachment_phone();
        let old = p.app.view.clone();
        p.tap("+");
        p.tap("File");
        let request = command(&mut p);
        let file = reply_path(&format!("picker-reconnect-{case}.bin"));
        let reply = json!([
            request[1],
            "ready",
            file,
            "picked.txt",
            4096,
            "text/plain",
            0,
            []
        ]);
        network_event(&mut p, Event::SyncLost);
        p.draw(vec![]);
        assert!(
            p.app.capture.active(),
            "temporary offline state cancelled the OS picker"
        );
        let Event::State(mut missing) = pc_snapshot("one", V::Null) else {
            unreachable!()
        };
        missing["revision"] = V::Null;
        network_event(&mut p, Event::State(missing));
        p.draw(vec![]);
        assert!(
            p.app.capture.active(),
            "a missing revision lost the selected file"
        );
        if revoked {
            let Event::State(mut data) = pc_snapshot("one", V::Null) else {
                unreachable!()
            };
            data["devices"][0]["level"] = 1.into();
            network_event(&mut p, Event::State(data));
        } else if case == 2 {
            p.app.select_remote(&p.ctx, "two", false);
        } else if case == 3 {
            network_event(&mut p, pc_snapshot("one", old.clone()));
        }
        p.app.capture_event(&p.ctx, &reply.to_string(), true);
        if revoked || case == 2 {
            assert!(!file.exists() && !p.app.capture.active());
            continue;
        }
        p.draw(vec![]);
        assert!(file.exists());
        network_event(&mut p, pc_snapshot("one", old));
        p.find("picked.txt");
        assert!(p.app.capture.ready());
        assert!(
            p.rx.try_recv().is_err(),
            "refresh must not send the staged file"
        );
        p.app.account(V::Null);
        assert!(!file.exists());
    }
}

#[test]
fn resume_and_manual_reconnect_revalidate_without_replaying_the_draft() {
    let mut p = attachment_phone();
    p.app.inputs[5] = "My unsent draft".into();
    let old = p.app.view.clone();
    let wake = json!({"op":"watch","device":"pc","pin":"one","wake":true});
    p.app.refresh(&p.ctx);
    assert!(p.app.binding_pin());
    assert_eq!(p.rx.try_recv().unwrap(), wake);
    p.app.action(&p.ctx, "message", "do not send");
    p.app.action(&p.ctx, "allow", "");
    assert!(p.rx.try_recv().is_err());
    network_event(&mut p, pc_snapshot("one", old.clone()));
    assert!(!p.app.binding_pin());
    p.find("My unsent draft");
    p.app.refresh(&p.ctx);
    assert_eq!(p.rx.try_recv().unwrap(), wake);
    network_event(&mut p, Event::SyncLost);
    p.find("Studio PC  ·  Codex");
    p.find("Reconnecting · Read only");
    p.tap("Retry now");
    assert_eq!(p.rx.try_recv().unwrap(), wake);
    assert!(!p.app.online);
    network_event(&mut p, pc_snapshot("one", old));
    p.find("My unsent draft");
    assert!(p.rx.try_recv().is_err());
}

#[test]
fn initial_authorized_view_is_readable_but_cannot_send_before_private_sync() {
    let mut p = attachment_phone();
    let file = reply_path("pending-view.bin");
    p.app.capture.restore(file.clone(), "manual.pdf".into());
    p.tap("Back");
    assert_eq!(p.rx.try_recv().unwrap()["device"], "");
    p.tap("Studio PC");
    assert_eq!(p.rx.try_recv().unwrap()["device"], "pc");
    let public = json!({"independent":true,"thread":"one","title":"Studio",
        "rows":[{"text":"Already authorized"}],"approval":"A","request":"example",
        "threads":[{"title":"Studio","id":"one"}]});
    network_event(&mut p, pc_snapshot("", public.clone()));
    assert_eq!(p.rx.try_recv().unwrap()["pin"], "one");
    network_event(
        &mut p,
        pc_snapshot("one", json!({"independent":true,"loading":true})),
    );
    p.find("Already authorized");
    p.tap("Message Codex");
    p.app.inline_changed(&p.ctx, "正在输入".into(), 50, false);
    p.tap("Wait");
    p.app.action(&p.ctx, "allow", "");
    p.app.action(&p.ctx, "message", "do not send");
    assert!(p.app.binding_pin() && p.app.confirm.is_none());
    assert!(!p.app.capture.active() && p.rx.try_recv().is_err());
    let mut private = public;
    private["uploads"] = true.into();
    network_event(&mut p, pc_snapshot("one", private));
    assert!(!p.app.binding_pin());
    assert_eq!(p.app.inputs[5], "正在输入");
    assert!(p.app.capture.ready());
    p.app.account(V::Null);
    assert!(!file.exists());
}

#[test]
fn long_suspend_and_missing_revision_keep_the_picker_and_bounded_retry_available() {
    let mut p = attachment_phone();
    p.app.view["threads"] = json!([{"title":"Studio","id":"one"}]);
    p.app.action(&p.ctx, "open", "two");
    assert_eq!(p.rx.try_recv().unwrap()["pin"], "two");
    let Event::State(mut data) = pc_snapshot("two", V::Null) else {
        unreachable!()
    };
    data["revision"] = V::Null;
    p.app.advance_sync_wait(Duration::from_secs(45));
    network_event(&mut p, Event::State(data));
    p.find("Retry sync");
    p.find("Switch chat");
    assert!(
        p.rx.try_recv().is_err(),
        "missed refresh timers cannot burst"
    );
    network_event(
        &mut p,
        pc_snapshot(
            "two",
            json!({"independent":true,"unavailable":true,"timedOut":true}),
        ),
    );
    assert_eq!(p.app.wait_title(false), "等待设备响应超时");
    for size in [vec2(280., 450.), vec2(620., 230.)] {
        p.size = size;
        for (en, labels) in [
            (true, ["Retry sync", "Switch chat"]),
            (false, ["重新同步", "切换会话"]),
        ] {
            let out = p.draw_language(vec![], en);
            let [retry, switch] = labels.map(|label| {
                out.shapes
                    .iter()
                    .find_map(|item| {
                        if let Shape::Text(t) = &item.shape
                            && t.galley.text() == label
                        {
                            let rect = t.visual_bounding_rect();
                            assert!(
                                item.clip_rect.contains_rect(rect),
                                "{label} clipped at {size:?}"
                            );
                            return Some(rect);
                        }
                        None
                    })
                    .unwrap_or_else(|| panic!("missing {label} at {size:?}"))
            });
            assert!(retry.right() < switch.left());
        }
    }
    p.size = vec2(300., 690.);
    p.tap("Switch chat");
    p.tap("Studio");
    assert_eq!(p.rx.try_recv().unwrap()["pin"], "one");
}

#[test]
fn wait_retries_only_reads_with_backoff_then_offers_same_pin_retry_or_switch() {
    let mut p = Phone::new(vec2(284., 520.));
    p.signed();
    p.tap("Studio PC");
    assert_eq!(p.rx.try_recv().unwrap()["device"], "pc");
    let good = json!({"independent":true,"thread":"one","title":"Code","scope":"scope"});
    network_event(&mut p, pc_snapshot("", good.clone()));
    assert_eq!(p.rx.try_recv().unwrap()["pin"], "one");
    network_event(&mut p, pc_snapshot("one", good.clone()));
    p.app.inputs[5] = "keep this draft".into();
    p.app.action(&p.ctx, "open", "two");
    assert_eq!(p.rx.try_recv().unwrap()["pin"], "two");
    let waiting = json!({"independent":true,"loading":true,"threads":[
        {"id":"one","title":"Code"},{"id":"two","title":"Build"}]});
    let refresh = json!({"op":"watch","device":"pc","pin":"two","refresh":true});
    network_event(&mut p, pc_snapshot("two", waiting.clone()));
    p.app.advance_sync_wait(Duration::from_secs(4));
    network_event(&mut p, pc_snapshot("two", good.clone()));
    p.app.action(&p.ctx, "message", "must not send");
    assert!(p.rx.try_recv().is_err());
    p.find("Syncing independent chat…");
    p.app.advance_sync_wait(Duration::from_secs(1));
    network_event(&mut p, pc_snapshot("two", V::Null));
    assert_eq!(p.rx.try_recv().unwrap(), refresh);
    p.app.advance_sync_wait(Duration::from_secs(9));
    network_event(&mut p, pc_snapshot("two", waiting.clone()));
    assert!(p.rx.try_recv().is_err());
    p.app.advance_sync_wait(Duration::from_secs(1));
    network_event(&mut p, pc_snapshot("two", waiting));
    assert_eq!(p.rx.try_recv().unwrap(), refresh);
    p.app.advance_sync_wait(Duration::from_secs(10));
    network_event(&mut p, pc_snapshot("two", V::Null));
    p.find("Switch chat");
    p.find("No reply from the device yet");
    p.tap("Retry sync");
    assert_eq!(p.rx.try_recv().unwrap(), refresh);
    p.tap("Build");
    p.tap("Build");
    assert_eq!(p.rx.try_recv().unwrap(), refresh);
    network_event(
        &mut p,
        pc_snapshot(
            "two",
            json!({"independent":true,"unavailable":true,
        "threads":[{"id":"one","title":"Code"},{"id":"two","title":"Build"}]}),
        ),
    );
    p.app.action(&p.ctx, "open", "two");
    assert_eq!(p.rx.try_recv().unwrap(), refresh);
    network_event(&mut p, Event::SyncLost);
    p.app.advance_sync_wait(Duration::from_secs(20));
    p.app.poll_view(&p.ctx);
    p.find("Reconnecting");
    assert!(p.rx.try_recv().is_err());
    network_event(
        &mut p,
        pc_snapshot(
            "two",
            json!({"independent":true,"unavailable":true,
        "threads":[{"id":"one","title":"Code"}]}),
        ),
    );
    p.tap("Switch chat");
    p.tap("Code");
    assert_eq!(
        p.rx.try_recv().unwrap(),
        json!({"op":"watch","device":"pc","pin":"one"})
    );
    network_event(&mut p, pc_snapshot("one", good));
    assert_eq!(p.app.inputs[5], "keep this draft");
    assert!(p.app.sync_wait.is_none() && p.rx.try_recv().is_err());
}

#[test]
fn downgraded_pin_falls_back_to_public_snapshot_without_leaving() {
    let mut p = attachment_phone();
    p.app.inputs[5] = "kept".into();
    let shared = |revision: V, view: V, pin: &str| {
        Event::State(json!({
            "device":"pc","pin":pin,"revision":revision,"view":view,
            "devices":[{"id":"pc","label":"Studio PC","user":"friend","level":1,"connected":true,"online":true}]
        }))
    };
    network_event(&mut p, shared(V::Null, V::Null, "one"));
    assert_eq!(
        p.rx.try_recv().unwrap(),
        json!({"op":"watch","device":"pc"})
    );
    assert!(p.app.pin.is_empty() && p.app.view.is_null());
    network_event(
        &mut p,
        shared(
            8.into(),
            json!({"thread":"shared","title":"Public view","independent":true}),
            "",
        ),
    );
    p.find("Public view");
    assert!(!p.app.has_control() && p.rx.try_recv().is_err());
}

#[test]
fn provider_import_is_retired_from_the_mobile_device_screen() {
    let mut p = Phone::new(vec2(320., 700.));
    p.signed();
    p.app.online = true;
    Arc::make_mut(&mut p.app.data)["devices"][0]["providerPeer"] = true.into();
    p.draw(vec![]);
    assert!(!p.app.providers.visible());
    assert!(p.rx.try_recv().is_err());
}

#[test]
fn cloud_config_requests_include_the_authenticated_client_id() {
    let mut p = Phone::new(vec2(320., 700.));
    p.signed();
    let ctx = p.ctx.clone();
    assert!(p.app.config_read(&ctx, "providers"));
    let read = p.rx.try_recv().unwrap();
    assert_eq!(read["op"], "configRead");
    assert_eq!(read["section"], "providers");
    assert_eq!(read["client"], p.app.session["id"]);

    assert!(
        p.app
            .config_write(&ctx, "accounts", 3, json!({"version":1,"accounts":[]}))
    );
    let write = p.rx.try_recv().unwrap();
    assert_eq!(write["op"], "configWrite");
    assert_eq!(write["section"], "accounts");
    assert_eq!(write["base"], 3);
    assert_eq!(write["client"], p.app.session["id"]);

    assert!(!p.app.config_read(&ctx, "other"));
    assert!(p.rx.try_recv().is_err());
}

#[test]
fn pinned_choices_leave_an_identical_draft_untouched_after_ack_or_rejection() {
    for (w, ok) in [(320., true), (405., false)] {
        let mut p = attachment_phone();
        p.size = vec2(w, 750.);
        let mut view = running_chat();
        view["rows"] = json!([{"turnId":"turn-1","questionId":"choice-id","answerable":true,
           "questions":[{"title":"Pick","options":["Tea","Coffee"]}],"text":"Pick\n- Tea\n- Coffee"}]);
        p.app.change_view(view.clone());
        p.app.inputs[5] = "My draft".into();
        let y = p.find("Coffee").y;
        let send = p.find("Send").y;
        assert!(y > p.size.y * 0.5 && y < send, "choice {y} send {send}");
        p.tap("Tea");
        assert_eq!(p.app.inputs[5], "My draft");
        let command = p.rx.try_recv().unwrap();
        let a = &command["action"];
        assert_eq!(a["answerTo"], "choice-id");
        assert_eq!(a["picks"], json!([0]));
        assert_eq!(a["text"], "Tea");
        assert!(a["preferences"].is_null() && a["attachment"].is_null());
        p.app.inputs[5] = "Tea".into();
        view["messageAck"] = json!({"id":a["messageId"],"accepted":ok});
        network_event(&mut p, pc_snapshot("one", view.clone()));
        assert_eq!(questions::pending(&p.app.view).is_some(), !ok);
        view.as_object_mut().unwrap().remove("messageAck");
        network_event(&mut p, pc_snapshot("one", view));
        assert_eq!(questions::pending(&p.app.view).is_some(), !ok);
        assert_eq!(p.app.view["rows"][0]["text"], "Pick\n- Tea\n- Coffee");
        assert_eq!(p.app.inputs[5], "Tea");
        assert!(p.app.text_receipt.is_none() && p.rx.try_recv().is_err());
    }
}

fn running_chat() -> V {
    json!({"independent":true,"title":"Busy chat","thread":"one","scope":"scope-1",
        "turn":"turn-1","busy":true,"queuedCount":3,"steerSupported":true,"queueSupported":true,
        "messageAckSupported":true,"uploads":true,"prefs":{"effort":"xhigh"},
        "stats":{"first":3.3,"speed":13.4,"count":1,"usage":13,"window":100,"elapsed":17}})
}

#[test]
fn busy_attachment_keeps_selected_delivery_mode_or_restores_the_unsent_file() {
    for (mode, tag) in [(SendMode::Queue, "queue"), (SendMode::Steer, "steer")] {
        let mut p = attachment_phone();
        p.app.change_view(running_chat());
        let src = reply_path(&format!("busy-{tag}.pdf"));
        let (ready, mut commit) = p.app.mock_upload_mode(src.clone(), mode);
        ready
            .send(Some(json!({"id":"job","name":"report.pdf"})))
            .unwrap();
        p.app.poll_upload(&p.ctx);
        assert!(commit.try_recv().is_ok());
        let command = p.rx.try_recv().unwrap();
        assert_eq!(command["action"][tag], true);
        assert_eq!(command["action"]["thread"], "one");
        assert_eq!(command["action"]["turn"], "turn-1");
        assert!(command["action"]["messageId"].is_null());
        let mut idle = running_chat();
        idle["busy"] = false.into();
        idle["turn"] = "".into();
        network_event(&mut p, pc_snapshot("one", idle.clone()));
        assert_eq!(p.app.delivery_id(), Some("job"));
        idle["uploadAck"] = json!({"id":"job","accepted":true});
        network_event(&mut p, pc_snapshot("one", idle.clone()));
        assert!(p.app.delivery_id().is_none() && !src.exists());
        p.app.change_view(running_chat());
        let src = reply_path(&format!("cancel-{tag}.pdf"));
        let (_ready, mut commit) = p.app.mock_upload_mode(src.clone(), mode);
        network_event(&mut p, pc_snapshot("one", idle));
        assert!(p.app.capture.ready() && p.rx.try_recv().is_err() && src.exists());
        assert!(matches!(
            commit.try_recv(),
            Err(tokio::sync::oneshot::error::TryRecvError::Closed)
        ));
        p.tap("Remove");
        assert!(!src.exists());
    }
}

#[test]
fn live_send_has_one_primary_action_and_only_the_selected_host_can_acknowledge() {
    for (width, click, flag, other) in [
        (284., "Send", "steer", "queue"),
        (412., "Send", "steer", "queue"),
    ] {
        let mut p = attachment_phone();
        p.size = vec2(width, 650.);
        p.app.change_view(running_chat());
        p.app.inputs[5] = "first".into();
        p.find("Queued 3");
        p.find("3.30s");
        p.find("13.4");
        assert_eq!(
            p.app.composer_color(true),
            Some(Color32::from_rgb(196, 143, 255))
        );
        p.tap(click);
        let b = p.rx.try_recv().unwrap();
        let a = &b["action"];
        assert_eq!(b["device"], "pc");
        assert_eq!(b["pin"], "one");
        assert_eq!(a["thread"], "one");
        assert_eq!(a["scope"], "scope-1");
        assert_eq!(a["turn"], "turn-1");
        assert_eq!(a["kind"], "message");
        assert_eq!(a[flag], true);
        assert!(a[other].is_null());
        let id = txt(&a["messageId"]);
        assert!(id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()));
        p.tap("Stop");
        assert!(p.app.confirm.is_none() && p.rx.try_recv().is_err());
        network_event(&mut p, Event::MessageResult(true));
        let mut reply = running_chat();
        reply["busy"] = false.into();
        reply["messageAck"] = json!({"id":"unrelated","accepted":true});
        network_event(&mut p, pc_snapshot("one", reply.clone()));
        assert_eq!(p.app.inputs[5], "first");
        reply["messageAck"]["id"] = id.into();
        network_event(&mut p, pc_snapshot("two", reply.clone()));
        assert!(p.app.send_pending.is_some() && p.rx.try_recv().is_err());
        p.app.inputs[5] = "new edit".into();
        network_event(&mut p, pc_snapshot("one", reply));
        assert!(p.app.send_pending.is_none() && p.app.text_receipt.is_none());
        assert_eq!(p.app.inputs[5], "new edit");
    }
}

#[test]
fn unconfirmed_text_keeps_the_draft_and_does_not_replay() {
    let mut p = attachment_phone();
    p.app.change_view(running_chat());
    p.app.inputs[5] = "keep until receipt".into();
    for rejected in [true, false] {
        p.tap("Send");
        let msg = p.rx.try_recv().unwrap();
        let mut v = running_chat();
        if rejected {
            v["messageAck"] = json!({"id":msg["action"]["messageId"],"accepted":false});
            network_event(&mut p, pc_snapshot("one", v));
            assert_eq!(p.app.error, "Message declined");
        } else {
            p.app.expire_text_receipt();
            p.app.poll_text(&p.ctx);
            v["messageAck"] = json!({"id":msg["action"]["messageId"],"accepted":true});
            network_event(&mut p, pc_snapshot("one", v));
            assert_eq!(p.app.error, "Message unconfirmed");
        }
        assert_eq!(p.app.inputs[5], "keep until receipt");
        assert!(p.app.send_pending.is_none() && p.rx.try_recv().is_err());
    }
}

#[test]
fn assigning_a_thread_keeps_the_follow_up_editor_bound_to_the_same_chat() {
    let mut p = attachment_phone();
    p.app.pin = "draft-next".into();
    p.app
        .change_view(json!({"thread":"","scope":"draft","independent":true}));
    p.tap("Message Codex");
    p.app.inline_changed(&p.ctx, "正在输".into(), 50, false);
    network_event(&mut p, pc_snapshot("draft-next", running_chat()));
    assert_eq!(p.rx.try_recv().unwrap()["pin"], "one");
    p.draw(vec![]);
    assert!(p.app.take_inline_bounds(&p.ctx).is_some());
    p.app.inline_changed(&p.ctx, "正在输入".into(), 50, false);
    network_event(&mut p, pc_snapshot("one", running_chat()));
    assert_eq!(p.app.inputs[5], "正在输入");
    assert!(p.rx.try_recv().is_err());
}

#[test]
fn draft_receipt_precedes_repin_and_controls_wait_for_the_confirmed_thread() {
    let mut p = attachment_phone();
    p.app.pin = "draft-1".into();
    p.app.change_view(
        json!({"thread":"","scope":"new","independent":true,"messageAckSupported":true}),
    );
    p.app.inputs[5] = "initial".into();
    p.tap("Send");
    let message = p.rx.try_recv().unwrap();
    let mut view = running_chat();
    network_event(&mut p, pc_snapshot("draft-1", view.clone()));
    assert_eq!(p.app.pin, "draft-1");
    assert!(p.rx.try_recv().is_err());
    view["messageAck"] = json!({"id":message["action"]["messageId"],"accepted":true});
    network_event(&mut p, pc_snapshot("draft-1", view));
    assert_eq!(p.rx.try_recv().unwrap()["pin"], "one");
    assert!(p.app.inputs[5].is_empty());
    p.app.inputs[5] = "next".into();
    network_event(
        &mut p,
        pc_snapshot("one", json!({"independent":true,"loading":true})),
    );
    p.find("Busy chat");
    p.tap("Wait");
    p.app.action(&p.ctx, "settings", "");
    p.app.action(&p.ctx, "stop", "");
    assert!(p.app.confirm.is_none() && p.rx.try_recv().is_err());
    assert!(p.app.binding_pin());
    network_event(&mut p, pc_snapshot("one", running_chat()));
    assert!(!p.app.binding_pin());
    assert_eq!(p.app.inputs[5], "next");
    p.tap("Send");
    let next = p.rx.try_recv().unwrap();
    assert_eq!(next["pin"], "one");
    assert_eq!(next["action"]["steer"], true);
    assert_ne!(next["action"]["messageId"], message["action"]["messageId"]);
    network_event(
        &mut p,
        Event::TextRejected(txt(&message["action"]["messageId"]).into()),
    );
    assert!(p.app.send_pending.is_some());
}

#[test]
fn submitted_file_waits_for_exact_desktop_receipt_while_navigation_requires_consent() {
    let mut p = attachment_phone();
    let file = submit_to_relay(&mut p, "submitted.bin");
    p.find("Waiting for PC");
    p.tap("Wait");
    assert!(p.rx.try_recv().is_err());
    assert!(p.app.back(&p.ctx));
    p.tap("Keep waiting");
    assert!(p.app.confirm.is_none() && p.app.delivery_id().is_some());
    p.app.action(&p.ctx, "open", "two");
    assert_eq!(p.app.pin, "one");
    assert_eq!(p.app.confirm.as_ref().unwrap().1["op"], "leave_upload");
    p.app
        .change_view(json!({"thread":"one","independent":true,"uploads":true,
        "turn":"another","busy":true,"rows":[{"text":"not this file"}],
        "uploadAck":{"id":"another","accepted":true}}));
    network_event(&mut p, Event::MessageResult(true));
    assert!(p.app.delivery_id().is_some() && !p.app.queued);
    assert!(p.app.confirm.is_some() && file.exists() && p.rx.try_recv().is_err());
    p.app
        .change_view(json!({"thread":"one","independent":true,"uploads":true,
        "uploadAck":{"id":"job-1","accepted":true}}));
    assert!(p.app.confirm.is_none() && p.app.delivery_id().is_none());
    assert!(!file.exists() && p.app.inputs[5].is_empty() && p.app.send_pending.is_none());
    switch_chat(&mut p, "two");
    switch_chat(&mut p, "one");
    assert!(!p.app.capture.active());
}

#[test]
fn early_desktop_ack_releases_draft_pin_and_late_upload_failure_cannot_consume_new_text() {
    let mut p = attachment_phone();
    p.app.pin = "draft-example".into();
    p.app
        .change_view(json!({"thread":"","independent":true,"uploads":true}));
    let file = submit_to_relay(&mut p, "draft-ack.bin");
    let mut v = json!({"thread":"new-id","independent":true,"uploads":true});
    p.app.synced_view(&p.ctx, v.clone(), true);
    assert_eq!(p.app.pin, "draft-example");
    assert!(file.exists() && p.rx.try_recv().is_err());
    v["uploadAck"] = json!({"id":"job-1","accepted":true});
    p.app.synced_view(&p.ctx, v, true);
    assert_eq!(p.rx.try_recv().unwrap()["pin"], "new-id");
    assert!(p.app.delivery_id().is_none() && !file.exists());
    p.app.inputs[5] = "next".into();
    p.app.action(&p.ctx, "message", "next");
    p.app.action(&p.ctx, "settings", "");
    assert!(p.rx.try_recv().is_err());
    network_event(
        &mut p,
        pc_snapshot(
            "new-id",
            json!({"independent":true,"thread":"new-id","uploads":true}),
        ),
    );
    p.app.action(&p.ctx, "message", "next");
    assert_eq!(p.rx.try_recv().unwrap()["action"]["text"], "next");
    network_event(
        &mut p,
        Event::UploadRejected {
            id: "job-1".into(),
            definite: true,
        },
    );
    assert_eq!(p.app.inputs[5], "next");
    assert!(p.app.send_pending.is_some() && p.app.error.is_empty());
    assert!(p.rx.try_recv().is_err());
}

#[test]
fn explicit_leave_timeout_rejection_or_disconnect_cannot_replay_a_submitted_file() {
    for case in ["leave", "switch", "timeout", "offline", "reject", "relay"] {
        let mut p = attachment_phone();
        let file = submit_to_relay(&mut p, "end-delivery.bin");
        match case {
            "leave" => {
                assert!(p.app.back(&p.ctx));
                p.tap("Leave anyway");
                assert_eq!(p.rx.try_recv().unwrap()["device"], "");
                assert!(p.app.target.is_empty());
            }
            "switch" => {
                p.app.action(&p.ctx, "open", "two");
                p.tap("Leave anyway");
                assert_eq!(p.rx.try_recv().unwrap()["pin"], "two");
            }
            "timeout" => {
                p.app.expire_delivery();
                p.app.poll_upload(&p.ctx);
            }
            "offline" => network_event(&mut p, Event::SyncLost),
            "reject" => p
                .app
                .change_view(json!({"thread":"one","independent":true,"uploads":true,
                "uploadAck":{"id":"job-1","accepted":false}})),
            _ => network_event(
                &mut p,
                Event::UploadRejected {
                    id: "job-1".into(),
                    definite: true,
                },
            ),
        }
        assert!(p.app.delivery_id().is_none() && !p.app.queued && p.app.send_pending.is_none());
        assert!(p.rx.try_recv().is_err() && !p.app.error.is_empty());
        if matches!(case, "reject" | "relay") {
            assert!(file.exists() && p.app.capture.ready());
            assert_eq!(p.app.inputs[5], "attachment text");
        } else {
            assert!(!file.exists() && !p.app.capture.active());
        }
    }
}

#[test]
fn revoked_control_or_changed_scope_stops_upload_and_dismisses_approval() {
    for key in ["level", "scope", "uploads", "online"] {
        let mut p = attachment_phone();
        let file = reply_path("revoked.bin");
        let (ready, mut commit) = p.app.mock_upload(file);
        ready
            .send(Some(json!({"id":"job-1","name":"paper.pdf"})))
            .unwrap();
        match key {
            "level" => {
                p.app.action(&p.ctx, "allow", "");
                assert!(p.app.confirm.is_some());
                Arc::make_mut(&mut p.app.data)["devices"][0]["level"] = 1.into();
            }
            "online" => p.app.online = false,
            "scope" => p.app.view["scope"] = "changed".into(),
            _ => p.app.view["uploads"] = false.into(),
        }
        p.app.poll_upload(&p.ctx);
        p.draw(vec![]);
        assert!(commit.try_recv().is_err() && p.app.upload_percent().is_none());
        assert!(p.app.confirm.is_none() && p.app.send_pending.is_none());
        assert!(p.rx.try_recv().is_err());
    }
}

fn switch_chat(p: &mut Phone, thread: &str) {
    p.app.action(&p.ctx, "open", thread);
    let request = p.rx.try_recv().unwrap();
    assert_eq!(request["op"], "watch");
    assert_eq!(request["pin"], thread);
    assert_eq!(p.app.view["loading"], true);
    assert!(!p.app.capture.active());
    p.app.synced_view(
        &p.ctx,
        json!({"thread":thread,"independent":true,"uploads":true}),
        true,
    );
}

#[test]
fn attachment_drafts_isolate_devices_and_clear_on_revocation_or_sign_out() {
    let mut p = attachment_phone();
    let a = reply_path("keep-on-pc.bin");
    let b = reply_path("keep-on-laptop.bin");
    p.app.capture.restore(a.clone(), "A.pdf".into());
    p.app.change_view(V::Null);
    p.app.target = "laptop".into();
    p.app.change_view(json!({"thread":"one","uploads":true}));
    assert!(!p.app.capture.active());
    p.app.capture.restore(b.clone(), "B.pdf".into());
    p.app.update_roster(json!({"devices":[
        {"id":"pc","connected":true,"level":1},
        {"id":"laptop","connected":true,"level":2}
    ]}));
    assert!(!a.exists() && b.exists() && p.app.capture.ready());
    p.app.change_view(V::Null);
    p.app.account(V::Null);
    assert!(!b.exists() && !p.app.capture.active());
}

#[test]
fn draft_files_are_lru_bounded_by_count_and_combined_size() {
    for large in [false, true] {
        let mut p = attachment_phone();
        let limit = if large { 2 } else { 3 };
        let files: Vec<_> = (0..=limit)
            .map(|i| {
                let file = reply_path(&format!("draft-{large}-{i}.bin"));
                if large {
                    std::fs::OpenOptions::new()
                        .write(true)
                        .open(&file)
                        .unwrap()
                        .set_len(48 << 20)
                        .unwrap();
                }
                p.app.capture.restore(file.clone(), format!("{i}.bin"));
                switch_chat(&mut p, &format!("thread-{i}"));
                file
            })
            .collect();
        assert!(!files[0].exists());
        assert!(files[1..].iter().all(|f| f.exists()));
        switch_chat(&mut p, "one");
        assert!(!p.app.capture.active());
        switch_chat(&mut p, "thread-0");
        p.find("1.bin");
        drop(p);
        assert!(files.iter().all(|f| !f.exists()));
    }
}

#[test]
fn recording_or_inflight_attachment_never_becomes_a_parked_draft() {
    let mut p = attachment_phone();
    p.press_voice();
    let id = command(&mut p)[1].clone();
    p.app
        .capture_event(&p.ctx, &json!([id, "recording"]).to_string(), true);
    switch_chat(&mut p, "two");
    assert_eq!(command(&mut p), json!(["cancel", id]));
    switch_chat(&mut p, "one");
    assert!(!p.app.capture.active());
    let file = reply_path("during-switch.bin");
    let (_ready, mut commit) = p.app.mock_upload(file.clone());
    p.app.change_view(json!({"loading":true}));
    p.app.change_view(json!({"thread":"one","uploads":true}));
    assert!(!p.app.capture.active() && !file.exists());
    assert!(matches!(
        commit.try_recv(),
        Err(tokio::sync::oneshot::error::TryRecvError::Closed)
    ));
}

#[test]
fn upward_release_aborts_voice_and_ignores_late_callback() {
    let mut p = attachment_phone();
    p.app.inputs[5] = "draft".into();
    p.press_voice();
    let id = command(&mut p)[1].clone();
    p.app
        .capture_event(&p.ctx, &json!([id, "recording"]).to_string(), true);
    p.release_voice(true);
    assert_eq!(command(&mut p), json!(["cancel", id]));
    assert!(!p.app.capture.active());
    assert_eq!(p.app.inputs[5], "draft");
    let file = reply_path("cancelled.wav");
    p.app.capture_event(
        &p.ctx,
        &json!([id, "ready", file, "voice.wav", 4096, "audio/wav", 2, []]).to_string(),
        true,
    );
    assert!(!file.exists());
    assert!(p.rx.try_recv().is_err());
}

#[test]
fn mobile_send_shows_one_immediate_echo_until_host_ack() {
    let mut p = attachment_phone();
    let mut v = running_chat();
    v["rows"] = json!([{"user":true,"text":"repeat"}]);
    p.app.change_view(v.clone());
    p.app.inputs[5] = "repeat".into();
    p.tap("Send");
    let b = p.rx.try_recv().unwrap();
    let count = |p: &mut Phone| {
        p.draw(vec![])
            .shapes
            .iter()
            .filter(|s| matches!(&s.shape,Shape::Text(t) if t.galley.text()=="repeat"))
            .count()
    };
    assert_eq!(count(&mut p), 2);
    v["rows"]
        .as_array_mut()
        .unwrap()
        .push(json!({"user":true,"text":"repeat"}));
    p.app.change_view(v.clone());
    assert_eq!(count(&mut p), 2);
    v["messageAck"] = json!({"id":b["action"]["messageId"],"accepted":true});
    p.app.change_view(v);
    assert_eq!(count(&mut p), 2);
    assert!(p.app.inputs[5].is_empty() && p.rx.try_recv().is_err());
}

#[test]
fn fork_pending_keeps_the_composer_still_and_idle_ignores_stale_work_timers() {
    for width in [298., 360., 435.] {
        let mut p = attachment_phone();
        p.size = vec2(width, 680.);
        let view = json!({"thread":"one","turn":"","scope":"scope-a","independent":true,
            "busy":false,"forkSupported":true,"uploads":true,"adjustable":true,
            "rows":[{"text":"Example","user":true,"turnId":"t"}],
            "prefs":{"model":"mini","effort":"medium","plan":false},
            "choices":[{"id":"mini","levels":["medium"]}],
            "stats":{"elapsed":135,"phase":"Thinking","count":1}});
        p.app.change_view(view.clone());
        assert!(p.app.view["stats"]["elapsed"].is_null());
        assert!(p.app.view["stats"]["phase"].is_null());
        p.app.inputs[5] = "draft".into();
        let draft = p.find("draft");
        let model = p.find("mini");
        let body = p.find("Example");
        p.tap("Fork");
        let event = p.rx.try_recv().unwrap();
        assert_eq!(event["action"]["kind"], "fork");
        assert_eq!(p.find("draft"), draft);
        assert_eq!(p.find("mini"), model);
        assert_eq!(p.find("Example"), body);
        p.tap("Wait");
        p.tap("Fork");
        assert!(p.rx.try_recv().is_err());
        let mut reply = view.clone();
        reply["forkAck"] = json!({"id":event["action"]["forkId"],"accepted":false});
        network_event(&mut p, pc_snapshot("one", reply));
        assert_eq!(p.app.inputs[5], "draft");
        assert_eq!(p.app.pin, "one");
        assert!(p.app.branch.is_none());
    }
}

#[test]
fn edit_previous_remote_prompt_in_a_fork_does_not_steal_the_original_draft() {
    let mut p = attachment_phone();
    p.size = vec2(371., 720.);
    let mut view = json!({"thread":"one","title":"Original","independent":true,"turn":"","scope":"s",
        "rows":[{"user":true,"text":"previous message","turnId":"last"},{"text":"reply","turnId":"last"}],
        "forkSupported":true,"rewindTurnId":"last","uploads":true});
    p.app.change_view(view.clone());
    assert_eq!(p.app.rewind_text(), Some(("last", "previous message")));
    p.app.inputs[5] = "unsent".into();
    p.tap("Original");
    p.tap("Edit last prompt in a fork");
    let event = p.rx.try_recv().unwrap();
    let request = &event["action"];
    assert_eq!(request["kind"], "fork");
    assert_eq!(request["beforeTurnId"], "last");
    assert!(request["afterTurnId"].is_null() && request["text"].is_null());
    view["forkAck"] = json!({"id":"wrong","accepted":true,"thread":"new"});
    network_event(&mut p, pc_snapshot("one", view.clone()));
    assert_eq!(p.app.inputs[5], "unsent");
    assert_eq!(p.app.pin, "one");
    view["forkAck"]["id"] = request["forkId"].clone();
    network_event(&mut p, pc_snapshot("one", view.clone()));
    assert_eq!(p.app.pin, "new");
    assert_eq!(p.rx.try_recv().unwrap()["op"], "watch");
    network_event(
        &mut p,
        pc_snapshot(
            "new",
            json!({"thread":"new","scope":"new-s","independent":true,"rows":[]}),
        ),
    );
    assert_eq!(p.app.inputs[5], "previous message");
    assert!(p.rx.try_recv().is_err());
    p.app.select_remote(&p.ctx, "one", false);
    view["rows"][0]["truncated"] = true.into();
    network_event(&mut p, pc_snapshot("one", view));
    assert_eq!(p.app.inputs[5], "unsent");
    assert!(p.app.rewind_text().is_none());
}

#[test]
fn sent_voice_replay_is_local_bounded_and_stops_on_revocation() {
    let mut p = attachment_phone();
    let key = p.app.destination.clone().unwrap();
    let name = "voice-1s-note4.wav";
    let mut files = Vec::new();
    for i in 0..5 {
        let mut f = reply_path(&format!("shelf{i}.wav"));
        files.push(f.clone());
        p.app
            .capture
            .keep_upload(key.clone(), &mut f, &format!("voice-1s-note{i}.wav"));
        assert!(f.as_os_str().is_empty());
    }
    assert!(!files[0].exists());
    assert!(files[4].exists());
    let mut wrong = key.clone();
    wrong.thread = "other".to_owned();
    p.app.capture.replay(&wrong, name);
    p.app.capture.replay(&key, "/sdcard/voice-1s-note4.wav");
    assert!(p.app.take_capture_command().is_none());
    let label = format!("{}-{name}", "f".repeat(32));
    p.app.capture.replay(&key, &label);
    let play = command(&mut p);
    assert_eq!(play[0], "play");
    assert_eq!(play[2], files[4].to_string_lossy().as_ref());
    assert_eq!(p.app.capture.replay_state(&key, name), Some(true));
    p.app.capture.replay(&key, name);
    assert_eq!(command(&mut p), json!(["stop", play[1]]));
    p.app.capture.replay(&key, name);
    let next = command(&mut p);
    p.app
        .capture_event(&p.ctx, &json!([play[1], "stopped"]).to_string(), true);
    assert_eq!(p.app.capture.replay_state(&key, name), Some(true));
    p.app
        .update_roster(json!({"devices":[{"id":"pc","connected":true,"level":1}]}));
    assert_eq!(command(&mut p), json!(["stop", next[1]]));
    assert_eq!(p.app.capture.replay_state(&key, name), None);
    assert!(files.iter().all(|f| !f.exists()));
}

#[test]
fn sending_from_scrollback_follows_the_echo_and_growing_reply() {
    let visible = |p: &mut Phone, label: &str| {
        p.draw(vec![]).shapes.iter().any(|s| {
            matches!(&s.shape, Shape::Text(t) if t.galley.text()==label && s.clip_rect.contains(t.visual_bounding_rect().center()))
        })
    };
    for (motion, busy) in [(0., true), (0.16, true), (0., false), (0.16, false)] {
        let mut p = attachment_phone();
        p.ctx.style_mut(|s| s.animation_time = motion);
        p.size = vec2(393., 783.);
        let mut v = running_chat();
        if !busy {
            v["busy"] = json!(false);
            v["turn"] = json!("");
        }
        v["rows"] = V::Array(
            (0..80)
                .map(|i| json!({"user":i%2==0,"text":format!("Row {i}")}))
                .collect(),
        );
        p.app.change_view(v.clone());
        p.app.inputs[5] = "my new message".into();
        for _ in 0..8 {
            p.draw(vec![]);
        }
        assert!(visible(&mut p, "Row 79"));
        let scroll_back = |p: &mut Phone| {
            p.draw(vec![
                egui::Event::PointerMoved(pos2(110., 260.)),
                egui::Event::MouseWheel {
                    unit: MouseWheelUnit::Point,
                    delta: vec2(0., 1250.),
                    modifiers: Modifiers::NONE,
                },
            ]);
            for _ in 0..45 {
                p.draw(vec![]);
            }
        };
        scroll_back(&mut p);
        assert!(!visible(&mut p, "Row 79"));
        p.tap("Send");
        let command = p.rx.try_recv().unwrap();
        for _ in 0..3 {
            p.draw(vec![]);
        }
        assert!(
            visible(&mut p, "Sending…"),
            "echo not visible after scroll, motion={motion}"
        );
        v["messageAck"] = json!({"id":command["action"]["messageId"],"accepted":true});
        v["rows"]
            .as_array_mut()
            .unwrap()
            .push(json!({"user":true,"text":"my new message"}));
        p.app.change_view(v.clone());
        for _ in 0..2 {
            p.draw(vec![]);
        }
        v["rows"]
            .as_array_mut()
            .unwrap()
            .push(json!({"user":false,"text":"Growing\n\nLong response\n\nNew tail"}));
        p.app.change_view(v.clone());
        for _ in 0..14 {
            p.draw(vec![]);
        }
        assert!(
            visible(&mut p, "New tail"),
            "latest reply hidden, motion={motion}"
        );
        scroll_back(&mut p);
        v["rows"]
            .as_array_mut()
            .unwrap()
            .push(json!({"user":false,"text":"Do not steal focus"}));
        p.app.change_view(v);
        for _ in 0..4 {
            p.draw(vec![]);
        }
        assert!(!visible(&mut p, "Do not steal focus"));
    }
}

#[test]
fn activity_handoff_resubscribes_without_reusing_control_or_uploading() {
    let mut source = attachment_phone();
    let file = reply_path("retained-activity.txt");
    source.app.inputs[1] = "private-auth-field".into();
    source.app.inputs[5] = "尚未发送".into();
    source.app.confirm = Some(("approve".into(), json!({"op":"allow"})));
    source
        .app
        .capture
        .restore(file.clone(), "example.txt".into());
    let kept = RetainedDrafts::take(&mut source.app, None);
    drop(source);
    assert!(file.exists());

    let mut replacement = Phone::new(vec2(324., 642.));
    replacement.signed();
    let l = &mut replacement.app;
    assert!(kept.restore(&replacement.ctx, l).is_none());
    assert!(l.inputs[1].is_empty() && l.inputs[5].is_empty());
    assert!(l.confirm.is_none() && !l.capture.active() && l.waiting_for_view());
    let request = replacement.rx.try_recv().unwrap();
    assert_eq!(
        request,
        json!({"op":"watch","device":"pc","pin":"one","wake":true})
    );
    l.synced_view(
        &replacement.ctx,
        json!({"thread":"one","independent":true,"uploads":true}),
        true,
    );
    assert_eq!(l.inputs[5], "尚未发送");
    assert_eq!(l.capture.display_name(), Some("example.txt"));
    assert!(replacement.rx.try_recv().is_err());
    drop(replacement);
    assert!(!file.exists());
}

#[test]
fn activity_handoff_drops_revoked_files_and_changed_sessions() {
    for changed in [false, true] {
        let mut source = attachment_phone();
        let file = reply_path("retained-revoked.bin");
        source.app.inputs[5] = "old draft".into();
        source
            .app
            .capture
            .restore(file.clone(), "sample.bin".into());
        let kept = RetainedDrafts::take(&mut source.app, None);
        let mut next = Phone::new(vec2(320., 690.));
        next.signed();
        if changed {
            next.app.session["token"] = json!("new-login");
        }
        kept.restore(&next.ctx, &mut next.app);
        if changed {
            assert!(next.rx.try_recv().is_err() && next.app.drafts.is_empty());
            assert!(next.app.target.is_empty());
        } else {
            next.app
                .update_roster(json!({"devices":[{"id":"pc","level":1,"connected":true}]}));
        }
        assert!(!file.exists() && !next.app.capture.active());
    }
}

#[test]
fn activity_handoff_never_replays_a_pending_message_or_microphone() {
    for edited in [false, true] {
        let mut source = attachment_phone();
        source.press_voice();
        let id = command(&mut source)[1].clone();
        source
            .app
            .capture_event(&source.ctx, &json!([id, "recording"]).to_string(), true);
        source.app.inputs[5] = if edited { "different" } else { "submitted" }.into();
        source.app.send_pending =
            Some((source.app.destination.clone().unwrap(), "submitted".into()));
        let kept = RetainedDrafts::take(&mut source.app, None);
        let mut next = Phone::new(vec2(365., 720.));
        next.signed();
        kept.restore(&next.ctx, &mut next.app);
        assert_eq!(next.rx.try_recv().unwrap()["op"], "watch");
        next.app
            .change_view(json!({"thread":"one","independent":true,"uploads":true}));
        assert_eq!(next.app.inputs[5], if edited { "different" } else { "" });
        assert!(next.app.take_capture_command().is_none());
        assert!(!next.app.capture.active() && !next.app.capture.voice);
        assert!(next.app.send_pending.is_none() && next.rx.try_recv().is_err());
    }
}

#[test]
fn first_render_does_not_cancel_handoff_before_the_roster_arrives() {
    let mut source = attachment_phone();
    let mut next = Phone::new(vec2(371., 728.));
    next.app.session = source.app.session.clone();
    let kept = RetainedDrafts::take(&mut source.app, None);
    kept.restore(&next.ctx, &mut next.app);
    assert_eq!(next.rx.try_recv().unwrap()["pin"], "one");
    for _ in 0..4 {
        next.draw(vec![]);
        assert_eq!(next.app.target, "pc");
        assert_eq!(next.app.pin, "one");
        assert!(!next.app.online && next.app.view.is_null());
        assert!(next.rx.try_recv().is_err());
    }
    next.app.update_roster(json!({"devices":[]}));
    next.draw(vec![]);
    assert!(next.app.target.is_empty());
}

#[test]
fn early_delivery_keeps_identical_rows_until_the_host_transcript_catches_up() {
    let mut p = attachment_phone();
    let mut view = running_chat();
    view["rows"] = json!([{"user":true,"text":"again"}]);
    p.app.change_view(view.clone());
    for count in 1..=2 {
        p.app.inputs[5] = "again".into();
        p.tap("Send");
        let b = p.rx.try_recv().unwrap();
        assert!(b["action"]["preferences"].is_null() && b["action"]["steer"] == true);
        for pin in ["two", "one"] {
            let Event::State(mut state) = pc_snapshot(pin, V::Null) else {
                unreachable!()
            };
            state["delivery"] =
                json!({"messageAck":{"id":b["action"]["messageId"],"accepted":true}});
            network_event(&mut p, Event::State(state));
            assert_eq!(p.app.pending_here(), pin == "two");
        }
        assert!(p.app.inputs[5].is_empty());
        assert_eq!(p.app.confirmed_echoes.len(), count);
        p.draw(vec![]);
        p.tap("Stop");
        assert!(p.app.confirm.is_none() && p.rx.try_recv().is_err());
    }
    for count in [1, 0] {
        view["rows"]
            .as_array_mut()
            .unwrap()
            .push(json!({"user":true,"text":"again"}));
        network_event(&mut p, pc_snapshot("one", view.clone()));
        assert_eq!(p.app.confirmed_echoes.len(), count);
    }
}

#[test]
fn remote_update_menu_requires_confirmation_and_dispatches_install() {
    let mut p = Phone::new(vec2(360., 760.));
    p.signed();
    p.tap("Studio PC");
    p.rx.try_recv().unwrap();
    p.app.pin = "one".into();
    p.app.change_view(json!({
        "title": "Main",
        "thread": "one",
        "independent": true,
        "threads": [{"title": "Main", "id": "one"}],
        "rows": [],
        "hostUpdate": {
            "current": "0.9.9",
            "state": "available",
            "target": "0.9.10",
            "size": 9_800_000
        }
    }));
    p.tap("Main");
    p.tap("Update PC to v0.9.10");
    assert!(p.rx.try_recv().is_err(), "install must confirm first");
    p.find("Update this computer remotely?");
    p.tap("Update");
    let msg = p.rx.try_recv().unwrap();
    assert_eq!(msg["op"], "send");
    assert_eq!(msg["action"]["kind"], "update");
    assert_eq!(msg["action"]["command"], "install");
}
