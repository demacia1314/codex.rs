use super::super::tests::{ready, view};
use super::*;

fn running() -> (OnDevice, Link) {
    let (state, mut link) = ready();
    link.view["project"] = json!("folder");
    link.view["busy"] = json!(true);
    link.view["turn"] = json!("original");
    link.view["rows"] = json!([{"turnId":"original","user":true,"text":"same"}]);
    (state, link)
}

fn finish(state: &mut OnDevice, link: &mut Link, pass: bool) {
    let id = link.view["turn"].clone();
    let mut update = json!({"type":"view","view":link.view});
    update["view"]["busy"] = json!(false);
    update["view"]["turn"] = json!("");
    state.event(link, &update.to_string(), true);
    assert!(state.take_command().is_none());
    let terminal = json!({"type":"turnEnded","thread":link.pin,"turn":id,"advance":pass});
    state.event(link, &terminal.to_string(), true);
}

fn receipt(state: &mut OnDevice, link: &mut Link, cmd: &V, turn: &str) {
    let mut ok = view(
        &link.pin,
        json!([{"text":cmd["text"],"user":true,"turnId":turn}]),
    );
    ok["view"]["project"] = link.view["project"].clone();
    ok["view"]["busy"] = json!(true);
    ok["view"]["turn"] = json!(turn);
    ok["accepted"] = json!(true);
    ok["queueTicket"] = cmd["queueTicket"].clone();
    state.event(link, &ok.to_string(), true);
}

#[test]
fn repeated_text_is_scoped_to_one_receipt_and_never_owns_the_next_draft() {
    let (mut state, mut link) = running();
    for effort in ["low", "high"] {
        link.view["prefs"]["effort"] = json!(effort);
        link.inputs[5] = "same".into();
        state.enqueue(&mut link, None);
        assert!(link.inputs[5].is_empty());
    }
    link.inputs[5] = "same".into();
    link.view["prefs"]["effort"] = json!("medium");
    let mut previous = 0;
    for (i, (effort, after)) in [("low", "original"), ("high", "first")]
        .into_iter()
        .enumerate()
    {
        state.event(
            &mut link,
            r#"{"type":"turnEnded","thread":"a","turn":"stale","advance":true}"#,
            true,
        );
        state.event(
            &mut link,
            r#"{"type":"turnEnded","thread":"x","turn":"original","advance":true}"#,
            true,
        );
        finish(&mut state, &mut link, true);
        let cmd: V = serde_json::from_str(&state.take_command().unwrap()).unwrap();
        assert_eq!(cmd["op"], "send");
        assert_eq!(cmd["thread"], "a");
        assert_eq!(cmd["text"], "same");
        assert_eq!(cmd["route"], "r");
        assert_eq!(cmd["effort"], effort);
        assert_eq!(cmd["afterTurn"], after);
        let ticket = cmd["queueTicket"].as_u64().unwrap();
        assert!(ticket > previous);
        let dup = json!({"type":"turnEnded","thread":"a","turn":after,"advance":true});
        state.event(&mut link, &dup.to_string(), true);
        assert!(state.take_command().is_none() && state.pending());
        let mut fake = cmd.clone();
        fake["queueTicket"] = json!(previous);
        receipt(&mut state, &mut link, &fake, "late");
        assert!(state.pending());
        assert_eq!(state.next_turns.count(&link), 2 - i);
        receipt(&mut state, &mut link, &cmd, ["first", "second"][i]);
        assert!(!state.pending());
        assert_eq!(state.next_turns.count(&link), 1 - i);
        assert_eq!(link.view["prefs"]["effort"], "medium");
        assert_eq!(link.inputs[5], "same");
        previous = ticket;
    }
    finish(&mut state, &mut link, true);
    assert!(state.take_command().is_none());
}

#[test]
fn failures_stops_route_changes_and_manual_review_do_not_authorize_replay() {
    for what in [
        "failed",
        "stop",
        "account",
        "route",
        "revoke",
        "background",
        "review",
        "project",
        "owner",
        "turn",
    ] {
        let (mut state, mut link) = running();
        link.inputs[5] = "keep".into();
        state.enqueue(&mut link, None);
        link.inputs[5] = "new".into();
        match what {
            "stop" => {
                state.dispatch(&mut link, json!({"op":"stop","turn":"original"}));
                state.take_command().unwrap();
            }
            "account" => state.event(&mut link, r#"{"type":"accountChanged","thread":"a"}"#, true),
            "route" => state.event(&mut link, r#"{"type":"coreRoute","phase":"waiting"}"#, true),
            "revoke" => state.event(
                &mut link,
                r#"{"type":"state","thread":"a","key":false}"#,
                true,
            ),
            "review" => state.next_turns.visible = true,
            "background" => state.event(&mut link, r#"{"type":"pause"}"#, true),
            "project" => link.view["project"] = json!("foreign"),
            "owner" => link.view["owner"] = json!("another"),
            "turn" => link.view["turn"] = json!("unrelated"),
            _ => {}
        }
        finish(&mut state, &mut link, what != "failed");
        assert!(state.take_command().is_none(), "{what}");
        assert!(state.next_turns.active());
        if ["project", "owner"].contains(&what) {
            assert_eq!(state.next_turns.count(&link), 0);
            state.next_turns.reclaim(&mut link, 0, true);
            assert_eq!(link.inputs[5], "new");
            link.view["project"] = json!("folder");
            link.view["owner"] = json!("");
        }
        state.next_turns.reclaim(&mut link, 0, true);
        assert_eq!(link.inputs[5], "keep\nnew");
        assert!(!state.next_turns.active());
    }
}

fn mock_file(link: &mut Link, name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir()
        .join(format!("pocket-next-turn-{}", std::process::id()))
        .join("link-attachments");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("link-{name}"));
    std::fs::write(&path, [1_u8; 300]).unwrap();
    link.capture.restore(path.clone(), name.into());
    path
}

#[test]
fn queued_file_rewinds_its_own_file_without_consuming_a_fresh_attachment() {
    let (mut state, mut link) = running();
    let first = mock_file(&mut link, "queued.txt");
    state.enqueue(&mut link, None);
    assert!(!link.capture.active());
    let other = mock_file(&mut link, "fresh.txt");
    link.inputs[5] = "fresh".into();
    finish(&mut state, &mut link, true);
    let op: V = serde_json::from_str(&state.take_command().unwrap()).unwrap();
    assert_eq!(op["token"], json!(first));
    assert_eq!(op["text"], "");
    state.event(
        &mut link,
        r#"{"type":"preparing","thread":"a","id":"job1"}"#,
        true,
    );
    assert_eq!(
        state.echo.as_ref().unwrap().preparing.as_deref(),
        Some("job1")
    );
    receipt(&mut state, &mut link, &op, "fileturn");
    assert!(first.exists() && other.exists());
    assert_eq!(link.capture.ready_token(), other.to_str());
    assert_eq!(link.inputs[5], "fresh");
    assert!(!state.next_turns.active());
    link.capture.clear();
    assert!(!other.exists());
    assert!(
        link.capture
            .rewind(link.destination.as_ref().unwrap(), "fileturn")
    );
    assert_eq!(link.capture.ready_token(), first.to_str());
    link.capture.clear();
    assert!(!first.exists());
}

#[test]
fn transcription_is_one_specific_file_for_one_service_and_one_busy_turn() {
    let (mut state, mut link) = running();
    state.profile["speech"] = json!("sample");
    state.profile["speechId"] = json!("s");
    let wav = mock_file(&mut link, "voice.wav");
    state.ask_voice(&mut link, true);
    let ok = state.ask.take().unwrap().action;
    assert_eq!(ok["op"], "submit");
    assert_eq!(ok["turn"], "original");
    for field in [
        "turn",
        "token",
        "speechId",
        "generation",
        "route",
        "text",
        "prefs",
    ] {
        let mut other = ok.clone();
        other[field] = json!("mismatch");
        state.dispatch(&mut link, other);
        assert!(link.capture.ready() && !state.next_turns.active());
    }
    assert!(state.take_command().is_none());
    state.dispatch(&mut link, ok);
    assert!(!state.next_turns.active() && link.capture.ready());
    let sent: V = serde_json::from_str(&state.take_command().unwrap()).unwrap();
    assert_eq!(sent["op"], "steer");
    assert_eq!(sent["turn"], "original");
    assert_eq!(sent["voiceService"], "s");
    assert_eq!(sent["token"].as_str(), wav.to_str());
    state.event(&mut link, r#"{"type":"error","message":"ended"}"#, true);
    finish(&mut state, &mut link, true);
    assert!(state.take_command().is_none());
    assert_eq!(link.capture.ready_token(), wav.to_str());
    link.capture.clear();
    assert!(!wav.exists());
}

#[test]
fn an_attachment_can_follow_the_running_turn_without_creating_a_second_turn() {
    let (mut state, mut link) = running();
    let file = mock_file(&mut link, "followup.txt");
    state.submit(&mut link);
    let sent: V = serde_json::from_str(&state.take_command().unwrap()).unwrap();
    assert_eq!(sent["op"], "steer");
    assert_eq!(sent["turn"], "original");
    assert_eq!(sent["token"].as_str(), file.to_str());
    state.submit(&mut link);
    assert!(state.take_command().is_none());
    receipt(&mut state, &mut link, &sent, "original");
    assert!(!state.pending() && !link.capture.ready() && file.exists());
    finish(&mut state, &mut link, true);
    assert!(state.take_command().is_none());
    assert!(
        link.capture
            .rewind(link.destination.as_ref().unwrap(), "original")
    );
    assert_eq!(link.capture.ready_token(), file.to_str());
    link.capture.clear();
    assert!(!file.exists());
}

#[test]
fn cancelled_preparation_releases_no_new_item_and_never_retries_itself() {
    let (mut state, mut link) = running();
    let f = mock_file(&mut link, "cancelled.txt");
    state.enqueue(&mut link, None);
    finish(&mut state, &mut link, true);
    assert!(state.take_command().is_some());
    state.event(
        &mut link,
        r#"{"type":"preparing","thread":"a","id":"upload"}"#,
        true,
    );
    state.dispatch(&mut link, json!({"op":"stop","attachment":"upload"}));
    assert!(state.take_command().is_some());
    state.event(&mut link, r#"{"type":"error","message":"cancelled"}"#, true);
    state.event(
        &mut link,
        r#"{"type":"turnEnded","thread":"a","turn":"original","advance":true}"#,
        true,
    );
    assert!(state.take_command().is_none() && !state.pending());
    assert_eq!(state.next_turns.count(&link), 1);
    assert!(state.next_turns.after.is_none() && state.next_turns.sending.is_none());
    state.next_turns.reclaim(&mut link, 0, true);
    assert_eq!(link.capture.ready_token(), f.to_str());
    link.capture.clear();
}

#[test]
fn capacity_limits_leave_the_composer_intact_and_deleted_files_cannot_send() {
    let (mut state, mut link) = running();
    let f = mock_file(&mut link, "expired.txt");
    state.enqueue(&mut link, None);
    std::fs::remove_file(&f).unwrap();
    for i in 1..=MAX_MESSAGES {
        link.inputs[5] = i.to_string();
        state.enqueue(&mut link, None);
    }
    assert_eq!(state.next_turns.count(&link), MAX_MESSAGES);
    assert_eq!(link.inputs[5], MAX_MESSAGES.to_string());
    finish(&mut state, &mut link, true);
    assert!(state.take_command().is_none() && state.next_turns.after.is_none());
    assert!(link.error.contains("expired"));
    state.next_turns.reclaim(&mut link, 0, true);
    assert_eq!(link.inputs[5], MAX_MESSAGES.to_string());
    assert!(!link.capture.active());
}

#[test]
fn requests_from_the_queue_leave_the_next_android_editor_attached() {
    for (w, h) in [(308., 380.), (385., 693.), (680., 181.), (648., 96.)] {
        let (mut state, mut link) = running();
        link.inputs[5] = "in queue".into();
        state.enqueue(&mut link, None);
        link.inputs[5] = "draft".into();
        link.edit = Some(Editor {
            id: 5,
            name: "Message".into(),
            value: link.inputs[5].clone(),
            secret: false,
            destination: link.destination.clone(),
        });
        let ctx = Context::default();
        ctx.style_mut(|s| s.animation_time = 0.);
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(w, h));
        let render = |state: &mut OnDevice, link: &mut Link| {
            let _ = ctx.run(
                RawInput {
                    screen_rect: Some(rect),
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default()
                        .frame(Frame::NONE)
                        .show(ctx, |ui| state.show(link, ui, true));
                },
            );
            let [x, y, width, height] = link.take_inline_bounds(&ctx).expect("IME anchor");
            assert!(
                x > 0
                    && y > 0
                    && width >= 90
                    && height >= 50
                    && x + width <= w as i32
                    && y + height <= h as i32
            );
            [x, y, width, height]
        };
        let before = render(&mut state, &mut link);
        finish(&mut state, &mut link, true);
        let cmd: V = serde_json::from_str(&state.take_command().unwrap()).unwrap();
        assert_eq!(before, render(&mut state, &mut link));
        link.inline_changed(&ctx, "draft during".into(), 50, false);
        assert_eq!(before, render(&mut state, &mut link));
        receipt(&mut state, &mut link, &cmd, "next");
        render(&mut state, &mut link);
        link.inline_changed(&ctx, "draft during after".into(), 50, false);
        assert_eq!(link.inputs[5], "draft during after");
        assert_eq!(cmd["text"], "in queue");
    }
}

#[test]
fn actions_remain_visible_and_clear_of_the_editor_in_both_orientations() {
    let ctx = Context::default();
    ctx.style_mut(|s| s.animation_time = 0.);
    for (w, h) in [
        (288., 476.),
        (320., 296.),
        (390., 366.),
        (640., 96.),
        (500., 102.),
        (500., 115.),
        (800., 160.),
        (740., 218.),
    ] {
        for en in [true, false] {
            let (mut state, mut link) = running();
            link.inputs[5] = "later".into();
            state.enqueue(&mut link, None);
            link.inputs[5] = "draft".into();
            link.edit = Some(Editor {
                id: 5,
                name: "Message".into(),
                value: link.inputs[5].clone(),
                secret: false,
                destination: link.destination.clone(),
            });
            let screen = Rect::from_min_size(Pos2::ZERO, vec2(w, h));
            let output = ctx.run(
                RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default()
                        .frame(Frame::NONE)
                        .show(ctx, |ui| state.show(&mut link, ui, en));
                },
            );
            let [x, y, width, height] = link.take_inline_bounds(&ctx).unwrap();
            let editor =
                Rect::from_min_size(pos2(x as f32, y as f32), vec2(width as f32, height as f32));
            for old in [
                tr(en, "排队", "Queue"),
                tr(en, "引导", "Steer"),
                tr(en, "停止", "Stop"),
            ] {
                assert!(
                    !output
                        .shapes
                        .iter()
                        .any(|s| matches!(&s.shape,Shape::Text(t) if t.galley.text()==old))
                );
            }
            {
                let label = tr(en, "发送", "Send");
                let r = output
                    .shapes
                    .iter()
                    .find_map(|s| match &s.shape {
                        Shape::Text(t) if t.galley.text() == label => {
                            Some(t.visual_bounding_rect())
                        }
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("{label} at {w}x{h}"));
                assert!(
                    screen.contains_rect(r) && !r.intersects(editor),
                    "{label} {w}x{h} {r:?} {editor:?}"
                );
            }
        }
    }
}
