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
            s.visuals.override_text_color = Some(TEXT);
            s.animation_time = 0.;
        });
        let mut app = Link::new(V::Null, true);
        let (tx, rx) = tokio::sync::mpsc::channel(16);
        let (_, events) = std::sync::mpsc::sync_channel(1);
        app.net = Some(Transport { tx, events });
        Self { app, ctx, size, rx }
    }
    fn signed(&mut self) {
        self.app
            .account(json!({"user":"test","token":"fixture","id":"mobile","label":"Android"}));
        self.app.update_roster(json!({"devices":[{"label":"Studio PC","id":"pc","user":"test","connected":true,"online":true,"level":2}],
            "friends":[{"user":"alice","accepted":true,"online":true,"level":0}]}));
    }
    fn draw(&mut self, events: Vec<egui::Event>) -> FullOutput {
        self.ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
                events,
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default()
                    .frame(Frame::NONE)
                    .show(ctx, |ui| self.app.show(ui, true));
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
    p.tap("Register with an invite");
    assert!(p.app.register);
    p.tap("Choose a username");
    assert_eq!(p.app.edit.as_ref().unwrap().field_id(), 0);
    p.app.commit_edit(Some("test_phone".into()));
    p.tap("Create account");
    assert!(!p.app.error.is_empty() && p.rx.try_recv().is_err());
    p.app.inputs[1] = "sample".into();
    p.app.inputs[2] = "F456".into();
    p.tap("Create account");
    assert_eq!(p.rx.try_recv().unwrap()["op"], "register");
    p.tap("Connecting");
    assert!(p.rx.try_recv().is_err());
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
    p.app.change_view(json!({"title":"Task","thread":"one","threads":[{"title":"Other","id":"two"}],"rows":[{"text":"Test ".repeat(800)}]}));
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
    p.tap("Stop");
    p.tap("Cancel");
    assert!(p.rx.try_recv().is_err());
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
