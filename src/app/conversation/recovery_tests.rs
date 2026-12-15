use super::*;
use crate::engine::Engine;
use serde_json::json;

fn input(screen: Vec2, click: Option<(Pos2, bool)>) -> RawInput {
    let mut raw = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, screen)),
        ..Default::default()
    };
    if let Some((pos, pressed)) = click {
        raw.events = vec![
            Event::PointerMoved(pos),
            Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            },
        ];
    }
    raw
}

#[tokio::test]
async fn changing_the_action_or_turn_between_press_and_release_cannot_stop_work() {
    use ComposerAction::*;
    let (engine, _wire) = Engine::test_channel();
    let mut chat = Chat::with_engine(engine, &Settings::default());
    chat.ready = true;
    chat.active.id = "chat".into();
    chat.draft = "test".into();
    let ctx = Context::default();
    fonts(&ctx);
    let frame = |chat: &Chat, action, click| {
        let mut response = None;
        let _ = ctx.run(input(vec2(240., 90.), click), |ctx| {
            CentralPanel::default().show(ctx, |ui| {
                ui.horizontal(|ui| response = Some(composer_action(ui, chat, action)));
            });
        });
        response.unwrap()
    };
    let pos = frame(&chat, Send, None).rect.center();
    let press = Some((pos, true));
    let release = Some((pos, false));
    assert!(frame(&chat, Send, press).is_pointer_button_down_on());
    chat.busy = true;
    chat.turn = "one".into();
    assert!(!frame(&chat, Stop, release).clicked());
    assert!(frame(&chat, Stop, press).is_pointer_button_down_on());
    chat.turn = "two".into();
    assert!(!frame(&chat, Stop, release).clicked());
    frame(&chat, Steer, None);
    assert!(frame(&chat, Steer, press).is_pointer_button_down_on());
    assert!(!frame(&chat, Stop, release).clicked());
    assert!(frame(&chat, Stop, press).is_pointer_button_down_on());
    assert!(frame(&chat, Stop, release).clicked());
    chat.busy = false;
    chat.turn.clear();
    frame(&chat, Send, None);
    frame(&chat, Send, press);
    assert!(frame(&chat, Send, release).clicked());
}

#[tokio::test]
async fn transcript_recovery_fits_and_is_visible_only_after_an_unfinished_turn() {
    for (width, status) in [
        (348., "interrupted"),
        (1140., "interrupted"),
        (348., "failed"),
        (348., "completed"),
    ] {
        let ctx = Context::default();
        fonts(&ctx);
        let (engine, mut wire) = Engine::test_channel();
        let mut chat = Chat::with_engine(engine, &Settings::default());
        chat.ready = true;
        chat.navigate(Thread {
            id: "history".into(),
            ..Default::default()
        });
        let read = wire.try_recv().unwrap();
        let mut items = vec![
            json!({"id":"user","type":"userMessage","content":[{"type":"text","text":"Check the build."}]}),
            json!({"id":"p","type":"agentMessage","phase":"commentary","text":"Checking the build."}),
            json!({"id":"sh","type":"commandExecution","status":"completed","command":"powershell.exe -Command build","exitCode":0}),
        ];
        if status == "completed" {
            items.push(json!({"id":"done","type":"agentMessage","text":"Build passed.","phase":"final_answer"}));
        }
        let mut turn = json!({"id":"t","status":status,"items":items,"durationMs":19860});
        if status == "failed" {
            turn["error"] =
                json!({"message":"Example failure with additional context. ".repeat(20)});
        }
        chat.dispatch_packet(
            &ctx,
            json!({"id":read["id"],"result":{"thread":{"id":"history","turns":[turn]}}}),
        );
        assert_eq!(chat.active.id, "history");
        let mut heights = Heights::default();
        let mut cache = CommonMarkCache::default();
        let mut button = None;
        let mut bounds = Rect::NOTHING;
        let mut viewport = Rect::NOTHING;
        for _ in 0..5 {
            let _ = ctx.run(input(vec2(width, 245.), None), |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    ScrollArea::vertical()
                        .stick_to_bottom(true)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            viewport = ui.clip_rect();
                            centered(ui, |ui| {
                                let _ = transcript(
                                    ui,
                                    &mut chat.entries,
                                    &mut cache,
                                    false,
                                    &Find::default(),
                                    &mut heights,
                                    (&mut Default::default(), &mut Default::default()),
                                );
                                button = continuation_button(ui, &chat).map(|r| r.rect);
                                bounds = ui.min_rect();
                            });
                        });
                });
            });
        }
        assert!(
            bounds.right() <= viewport.right() + 1.,
            "{status} {bounds:?} in {viewport:?}"
        );
        if status == "completed" {
            assert!(button.is_none());
            assert!(!chat.entries.iter().any(|e| e.end.is_some()));
        } else {
            let r = button.unwrap();
            assert!(
                viewport.expand(1.).contains_rect(r),
                "{status} {r:?} in {viewport:?}"
            );
        }
    }
}

#[tokio::test]
async fn draft_shortcuts_preserve_newlines_and_queue_the_entire_input_frame() {
    let ctx = Context::default();
    let settings = Settings::default();
    let mut app = App::new(
        &ctx,
        settings.clone(),
        Gateway::new(settings.clone()).unwrap(),
    );
    let (engine, mut wire) = Engine::test_channel();
    app.chat = Chat::with_engine(engine, &settings);
    app.chat.ready = true;
    app.chat.active.cwd = "C:/test".into();
    app.chat.active.id = "chat".into();
    let key = |key, modifiers| Event::Key {
        key,
        modifiers,
        physical_key: None,
        pressed: true,
        repeat: false,
    };
    let render = |app: &mut App, events: Vec<Event>| {
        let mut raw = input(vec2(920., 740.), None);
        for event in events {
            if let Event::Key { key, modifiers, .. } = event {
                raw.events.push(event);
                raw.events.push(Event::Key {
                    key,
                    modifiers,
                    physical_key: None,
                    pressed: false,
                    repeat: false,
                });
            } else {
                raw.events.push(event);
            }
        }
        let _ = ctx.run(raw, |ctx| app.conversation(ctx));
    };
    for text in ["你好", "", "/goal"] {
        app.chat.draft = text.into();
        app.focus_draft = true;
        render(&mut app, vec![]);
        render(&mut app, vec![key(Key::Enter, Modifiers::SHIFT)]);
        assert_eq!(app.chat.draft, format!("{text}\n"));
        assert!(app.slash.dialog.is_empty());
    }
    app.chat.busy = true;
    app.chat.turn = "running".into();
    app.chat.draft = "A".into();
    app.focus_draft = true;
    render(&mut app, vec![]);
    render(&mut app, vec![key(Key::Tab, Modifiers::SHIFT)]);
    assert!(app.chat.submitted.is_empty());
    app.focus_draft = true;
    render(&mut app, vec![]);
    render(
        &mut app,
        vec![Event::Text("B".into()), key(Key::Tab, Modifiers::NONE)],
    );
    let queued = std::iter::from_fn(|| wire.try_recv().ok())
        .filter(|event| event["method"] == "thread/queue/add")
        .collect::<Vec<_>>();
    assert_eq!(
        queued.len(),
        1,
        "draft={:?}, submitted={:?}, focus={:?}",
        app.chat.draft,
        app.chat.submitted,
        ctx.memory(|m| m.focused())
    );
    assert_eq!(queued[0]["params"]["input"][0]["text"], "AB");
    assert_eq!(app.chat.submitted, "AB");
}

#[tokio::test]
async fn final_agent_snapshot_waits_for_the_running_read_to_finish() {
    let ctx = Context::default();
    let settings = Settings::default();
    let mut app = App::new(
        &ctx,
        settings.clone(),
        Gateway::new(settings.clone()).unwrap(),
    );
    let (engine, mut wire) = Engine::test_channel();
    app.chat = Chat::with_engine(engine, &settings);
    app.chat.ready = true;
    app.chat.active.id = "parent".into();
    app.chat
        .observe_agent("child", "agent", "", "started", true);
    app.show_agents();
    app.chat.read_agent("child");
    let render = |app: &mut App| {
        let _ = ctx.run(input(vec2(540., 740.), None), |ctx| {
            CentralPanel::default().show(ctx, |ui| app.agent_sidebar(ui));
        });
    };
    let reply = |id: serde_json::Value, text: &str| json!({"id":id,"result":{"thread":{"id":"child","turns":[{"id":"t","items":[{"id":"m","type":"agentMessage","text":text}]}]}}});
    render(&mut app);
    let first = wire.try_recv().unwrap();
    app.chat.observe_agent("child", "", "", "completed", false);
    render(&mut app);
    assert!(wire.try_recv().is_err());
    app.chat
        .dispatch_packet(&ctx, reply(first["id"].clone(), "earlier"));
    render(&mut app);
    let second = wire.try_recv().unwrap();
    app.chat
        .dispatch_packet(&ctx, reply(second["id"].clone(), "last"));
    render(&mut app);
    assert_eq!(app.chat.agent_messages[0].body, "last");
    assert!(wire.try_recv().is_err());
}
