use super::*;

pub(super) fn view(thread: &str, rows: V) -> V {
    json!({"type":"view","view":{"thread":thread,"rows":rows,"busy":false,
        "title":"a chat","stats":{},"threads":[{"title":"a chat","id":"a"}],
        "choices":[{"id":"sample","levels":["low","medium","high"],"saved":"medium"}],
        "prefs":{"model":"sample","effort":"medium","plan":false},"forkSupported":true}})
}

pub(super) fn ready() -> (OnDevice, Link) {
    let (mut state, mut link) = OnDevice::start();
    assert_eq!(state.take_command().as_deref(), Some(r#"{"op":"start"}"#));
    let m = view("a", json!([]));
    state.event(&mut link, &m.to_string(), true);
    state.event(
        &mut link,
        r#"{"type":"state","thread":"a","route":"r","key":true}"#,
        true,
    );
    (state, link)
}

#[test]
fn project_picker_accepts_only_the_current_folder_list_and_never_sends_the_draft() {
    let (mut state, mut link) = ready();
    link.view["project"] = json!("local");
    link.inputs[5] = "unfinished".into();
    state.choose_project(&mut link);
    assert!(state.page == Page::NewProject);
    let request: V = serde_json::from_str(&state.take_command().unwrap()).unwrap();
    assert_eq!(request, json!({"op":"folders","thread":"a"}));
    for (thread, project) in [("b", "local"), ("a", "other")] {
        state.event(
            &mut link,
            &json!({"type":"folders","workspace":project,"thread":thread,"projects":["wrong"]})
                .to_string(),
            true,
        );
        assert!(state.work.is_null());
    }
    state.event(
        &mut link,
        r#"{"type":"folders","workspace":"local","thread":"a","projects":["work","local"]}"#,
        true,
    );
    assert_eq!(state.work["projects"][0], "work");
    state.back(&mut link, &Context::default(), true);
    assert!(state.page == Page::Chat);
    assert_eq!(link.inputs[5], "unfinished");
    assert!(state.take_command().is_none());
    state.open(&mut link, Page::Folders);
    state.event(
        &mut link,
        r#"{"type":"files","workspace":"local","thread":"a","projects":["work","local"]}"#,
        true,
    );
    assert!(state.page == Page::Folders);
}

#[test]
fn restarting_core_restores_a_matching_local_draft_once_without_rerunning_actions() {
    let (mut state, mut link) = ready();
    let dir = std::env::temp_dir()
        .join(format!("pocket-retry-{}", std::process::id()))
        .join("link-attachments");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("link-note.txt");
    std::fs::write(&file, b"fixture").unwrap();
    link.capture.restore(file.clone(), "note.txt".into());
    link.inputs[5] = "keep".into();
    link.view["project"] = json!("local");
    link.view["prefs"]["effort"] = json!("high");
    state.route = CoreRoute::Failed;
    state.open(&mut link, Page::Menu);
    state.confirm("test", "never replay", json!({"op":"new"}));
    state.queue(&link, json!({"op":"new"}));
    for _ in 0..2 {
        state.event(
            &mut link,
            r#"{"type":"error","message":"exit","fatal":true}"#,
            true,
        );
        assert!(state.fatal && state.page == Page::Chat && state.ask.is_none());
        assert!(state.take_command().is_none());
        state.event(&mut link, &view("late", json!([])).to_string(), true);
        assert_ne!(link.pin, "late");
        state.dispatch(&mut link, json!({"op":"start"}));
        assert_eq!(state.take_command().as_deref(), Some(r#"{"op":"start"}"#));
        assert!(link.pin.is_empty() && link.error.is_empty() && link.inputs[5].is_empty());
        assert!(state.route == CoreRoute::Ready && !state.fatal && !state.available(&link));
        assert!(state.profile.is_null());
        state.event(&mut link, r#"{"type":"boot","phase":"models"}"#, true);
        assert!(state.boot == Boot::Models);
    }
    let mut opened = view("b", json!([]));
    opened["view"]["project"] = json!("local");
    state.event(&mut link, &opened.to_string(), true);
    assert!(state.available(&link));
    assert_eq!(link.inputs[5], "keep");
    assert_eq!(link.view["prefs"]["effort"], "high");
    assert_eq!(link.capture.ready_token(), file.to_str());
    assert!(state.take_command().is_none());
    link.capture.clear();
    assert!(!file.exists());
}

#[test]
fn retries_keep_account_and_foreign_project_drafts_out_of_an_api_chat() {
    for (owner, project) in [("acct", "local"), ("", "other")] {
        let (mut state, mut link) = ready();
        link.view["owner"] = json!(owner);
        link.view["project"] = json!(project);
        link.inputs[5] = "private".into();
        state.bridge_failed(&mut link, true);
        state.dispatch(&mut link, json!({"op":"start"}));
        let mut next = view("new", json!([]));
        next["view"]["project"] = json!("local");
        state.event(&mut link, &next.to_string(), true);
        assert!(link.inputs[5].is_empty() && !link.capture.active());
        assert_eq!(link.drafts.front().unwrap().1, "private");
        assert_eq!(state.blanks.front().unwrap().2, owner);
    }
}

#[test]
fn local_turn_keeps_auto_distinct_from_none_and_includes_the_service_choice() {
    for (level, speed) in [("", "fast"), ("none", "default"), ("high", "ultra")] {
        let (mut state, mut link) = ready();
        link.inputs[5] = "one".into();
        link.view["prefs"]["effort"] = json!(level);
        link.view["prefs"]["tier"] = json!(speed);
        link.view["prefs"]["plan"] = json!(true);
        state.submit(&mut link);
        let command: V = serde_json::from_str(&state.take_command().unwrap()).unwrap();
        assert_eq!(command["effort"], level);
        assert_eq!(command["tier"], speed);
        assert_eq!(command["plan"], true);
    }
}

#[test]
fn receipt_owns_the_draft_and_only_the_active_turn_can_stream() {
    let (mut state, mut link) = ready();
    link.inputs[5] = "draft".into();
    state.submit(&mut link);
    state.submit(&mut link);
    assert!(state.pending());
    let command: V = serde_json::from_str(&state.take_command().unwrap()).unwrap();
    assert!(state.take_command().is_none());
    assert_eq!(command["thread"], "a");
    assert_eq!(command["route"], "r");
    assert!(link.net.is_none() && !link.logged_in());
    state.event(&mut link, &view("b", json!([])).to_string(), true);
    assert_eq!(link.pin, "a");
    assert_eq!(link.inputs[5], "draft");
    state.event(&mut link, r#"{"type":"error","message":"rejected"}"#, true);
    assert!(!state.pending());
    assert_eq!(link.inputs[5], "draft");
    state.submit(&mut link);
    let mut m = view("a", json!([{"user":true,"text":"draft","turnId":"fresh"}]));
    m["accepted"] = json!(true);
    m["view"]["busy"] = json!(true);
    state.event(&mut link, &m.to_string(), true);
    assert!(link.inputs[5].is_empty() && !state.pending());
    let blank = json!({"type":"stream","thread":"a","row":{"text":"  ","turnId":"fresh"},"at":1});
    state.event(&mut link, &blank.to_string(), true);
    assert!(state.first.is_none());
    link.view["rows"].as_array_mut().unwrap().truncate(1);
    for (thread, turn, i, valid) in [
        ("b", "fresh", 1, false),
        ("a", "old", 1, false),
        ("a", "fresh", 0, false),
        ("a", "fresh", 3, false),
        ("a", "fresh", 1, true),
    ] {
        let s = json!({"type":"stream","thread":thread,"row":{"text":"reply","turnId":turn},"at":i, "first":0.625});
        state.event(&mut link, &s.to_string(), true);
        assert_eq!(state.first, valid.then_some(Duration::from_millis(625)));
        assert_eq!(array(&link.view["rows"]).len(), if valid { 2 } else { 1 });
    }
    assert_eq!(link.view["stats"]["first"], 0.625);
    assert_eq!(link.view["rows"][0]["text"], "draft");
    assert_eq!(link.view["rows"][1]["text"], "reply");
}

#[test]
fn rewind_recovers_one_matching_file_and_keeps_new_text_and_preferences() {
    let (mut state, mut link) = ready();
    let dir = std::env::temp_dir()
        .join(format!("pocket-rewind-{}", std::process::id()))
        .join("link-attachments");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("link-rewind.txt");
    std::fs::write(&file, b"fixture").unwrap();
    link.capture.restore(file.clone(), "example.txt".into());
    link.inputs[5] = "first".into();
    link.view["prefs"]["effort"] = json!("high");
    state.submit(&mut link);
    let mut m = view("a", json!([{"user":true,"text":"first","turnId":"t"}]));
    m["accepted"] = json!(true);
    state.accept_view(&mut link, m, true);
    assert!(!link.capture.active());
    link.inputs[5] = "second draft".into();
    state.dispatch(&mut link, json!({"op":"rewind"}));
    let mut rewind = view("fork", json!([]));
    rewind["rewound"] = json!(true);
    rewind["restore"] = json!("first");
    rewind["before"] = json!("t");
    state.accept_view(&mut link, rewind, true);
    assert_eq!(link.inputs[5], "first\nsecond draft");
    assert_eq!(link.capture.display_name(), Some("example.txt"));
    assert_eq!(link.view["prefs"]["effort"], "high");
    state.dispatch(&mut link, json!({"op":"fork"}));
    state.accept_view(&mut link, view("child", json!([])), true);
    assert!(link.inputs[5].is_empty() && !link.capture.active());
    assert!(link.capture.parked("on-device", "fork"));
    drop(link);
    assert!(!file.exists());
}

#[test]
fn backgrounding_or_changing_provider_disarms_foreground_job() {
    let (mut state, mut link) = ready();
    let job = r#"{"type":"interval","minutes":5,"thread":"a","text":"test"}"#;
    state.event(&mut link, job, true);
    assert!(state.recurring.is_some());
    state.event(&mut link, r#"{"type":"pause"}"#, true);
    assert!(state.recurring.is_none());
    state.event(&mut link, job, true);
    state.event(
        &mut link,
        r#"{"type":"state","thread":"a","key":true,"route":"new"}"#,
        true,
    );
    assert!(state.recurring.is_none());
    assert!(state.outbox.is_empty());
}

#[test]
fn native_layout_renders_both_palettes_on_compact_and_tall_screens() {
    let (mut state, mut link) = ready();
    let ctx = Context::default();
    link.inputs[5] = "hello".into();
    for (w, h) in [
        (288., 460.),
        (335., 800.),
        (420., 820.),
        (784., 247.),
        (640., 126.),
    ] {
        for en in [true, false] {
            for dark in [true, false] {
                ctx.set_visuals(if dark {
                    Visuals::dark()
                } else {
                    Visuals::light()
                });
                ctx.style_mut(|s| s.animation_time = 0.);
                let rect = Rect::from_min_size(Pos2::ZERO, vec2(w, h));
                let output = ctx.run(
                    RawInput {
                        screen_rect: Some(rect),
                        ..Default::default()
                    },
                    |ctx| {
                        CentralPanel::default()
                            .frame(Frame::NONE)
                            .show(ctx, |ui| state.show(&mut link, ui, en));
                    },
                );
                let labels = output
                    .shapes
                    .iter()
                    .filter_map(|s| {
                        if let Shape::Text(t) = &s.shape {
                            let r = t.visual_bounding_rect();
                            assert!(r.is_finite(), "{:?} at {w}x{h}", t.galley.text());
                            if s.clip_rect.contains(r.center()) {
                                Some(t.galley.text())
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    })
                    .collect::<Vec<_>>();
                for target in ["hello", tr(en, "发送", "Send")] {
                    assert_eq!(
                        labels.iter().filter(|s| **s == target).count(),
                        1,
                        "{w}x{h} {labels:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn interval_does_not_steal_a_draft_or_fire_twice_on_repaint() {
    let (mut state, mut link) = ready();
    let ctx = Context::default();
    let tick = |state: &mut OnDevice, link: &mut Link, focused: bool| {
        let _ = ctx.run(
            RawInput {
                focused,
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().show(ctx, |ui| state.recurring_tick(link, ui));
            },
        );
    };
    let interval = r#"{"type":"interval","minutes":5,"thread":"a","text":"status"}"#;
    state.event(&mut link, &interval.replace("\"a\"", "\"b\""), true);
    assert!(state.recurring.is_none());
    state.event(&mut link, interval, true);
    assert_eq!(
        state.recurring.as_ref().unwrap().delay,
        Duration::from_secs(300)
    );
    tick(&mut state, &mut link, true);
    assert!(state.outbox.is_empty());
    link.inputs[5] = "pending".into();
    state.recurring.as_mut().unwrap().due = Instant::now();
    tick(&mut state, &mut link, true);
    assert!(state.outbox.is_empty());
    assert_eq!(link.inputs[5], "pending");
    link.inputs[5].clear();
    state.recurring.as_mut().unwrap().due = Instant::now() - Duration::from_secs(5);
    tick(&mut state, &mut link, true);
    assert!(
        state.outbox.is_empty(),
        "missed ticks cannot be replayed on resume"
    );
    state.recurring.as_mut().unwrap().due = Instant::now();
    tick(&mut state, &mut link, true);
    tick(&mut state, &mut link, true);
    let command: V = serde_json::from_str(&state.take_command().unwrap()).unwrap();
    assert_eq!(command["text"], "status");
    assert_eq!(command["thread"], "a");
    assert_eq!(command["route"], "r");
    assert!(state.outbox.is_empty());
    state.recurring.as_mut().unwrap().due = Instant::now();
    tick(&mut state, &mut link, false);
    assert!(state.recurring.is_none());
    assert!(state.outbox.is_empty());
}

#[test]
fn stale_history_cannot_restore_another_project_or_replace_a_draft() {
    let (mut state, mut link) = ready();
    link.inputs[5] = "unsent".into();
    let index = |state: &mut OnDevice,
                 link: &mut Link,
                 project: &str,
                 revision: usize,
                 loading: bool| {
        let data = json!({"type":if loading {"listPending"} else {"list"},"project":project,"revision":revision,
            "threads":[{"id":"item","title":"Found"}],"archived":true,"query":"quality","page":2,"next":true});
        state.event(link, &data.to_string(), true);
    };
    index(&mut state, &mut link, "p1", 0, true);
    index(&mut state, &mut link, "p1", 1, false);
    assert_eq!(state.directory["project"], "p1");
    index(&mut state, &mut link, "p2", 2, true);
    index(&mut state, &mut link, "p1", 1, false);
    index(&mut state, &mut link, "p1", 4, false);
    assert_eq!(state.directory["project"], "p2");
    assert_eq!(state.directory["loading"], true);
    index(&mut state, &mut link, "p2", 3, false);
    link.view["project"] = json!("p2");
    state.open(&mut link, Page::History);
    let ctx = Context::default();
    ctx.style_mut(|s| s.animation_time = 0.);
    let mut observed = Vec::new();
    for size in [vec2(300., 600.), vec2(393., 730.), vec2(800., 393.)] {
        let output = ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default()
                    .frame(Frame::NONE)
                    .show(ctx, |ui| state.show(&mut link, ui, true));
            },
        );
        observed.clear();
        for shape in &output.shapes {
            if let Shape::Text(t) = &shape.shape {
                assert!(t.visual_bounding_rect().is_finite());
                if shape.clip_rect.contains(t.visual_bounding_rect().center()) {
                    observed.push(t.galley.text().to_owned());
                }
            }
        }
        for label in ["quality", "Recent", "Next", "Restore", "Found"] {
            assert!(
                observed.iter().any(|v| v == label),
                "{label} at {size:?}: {observed:?}"
            );
        }
    }
    assert!(state.take_command().is_none());
    assert_eq!(link.inputs[5], "unsent");
    assert_eq!(link.pin, "a");
}

#[test]
fn a_never_sent_draft_is_recovered_only_in_a_fresh_chat_in_its_project() {
    let (mut state, mut link) = ready();
    let page = |thread: &str, project: &str| {
        let mut v = view(thread, json!([]));
        v["view"]["project"] = json!(project);
        v.to_string()
    };
    state.event(&mut link, &page("a", "one"), true);
    link.inputs[5] = "first untouched".into();
    link.view["prefs"]["effort"] = json!("high");
    state.event(&mut link, &page("b", "two"), true);
    assert_eq!(state.blanks.len(), 1);
    state.dispatch(&mut link, json!({"op":"recover","id":"a"}));
    assert!(state.take_command().is_none());
    state.event(&mut link, &page("c", "one"), true);
    link.inputs[5] = "newer text".into();
    state.dispatch(&mut link, json!({"op":"recover","id":"a"}));
    let command = serde_json::from_str::<V>(&state.take_command().unwrap()).unwrap();
    assert_eq!(command, json!({"op":"new","thread":"c"}));
    state.event(&mut link, &page("d", "one"), true);
    assert_eq!(state.blanks.len(), 1);
    assert_eq!(state.blanks[0].1, "c");
    assert_eq!(link.inputs[5], "first untouched");
    assert_eq!(link.view["prefs"]["effort"], "high");
    assert_eq!(link.drafts.front().unwrap().1, "newer text");
    assert!(state.take_command().is_none());
    state.dispatch(&mut link, json!({"op":"recover","id":"c"}));
    let _ = state.take_command().unwrap();
    state.event(
        &mut link,
        r#"{"type":"error","message":"interrupted"}"#,
        true,
    );
    state.event(&mut link, &page("e", "one"), true);
    assert!(link.inputs[5].is_empty());
    assert!(
        link.drafts
            .iter()
            .any(|(k, s)| k.thread == "c" && s == "newer text")
    );
}

#[test]
fn quick_steer_does_not_consume_matching_input_or_attachment() {
    let (mut state, mut link) = ready();
    let mut busy = view(
        "a",
        json!([{"user":true,"turnId":"t","text":"ask"},
        {"turnId":"t","questionId":"q","answerable":true,"text":"Pick\n- A\n- B","questions":[{"title":"Pick","options":["A","B"]}]}]),
    );
    busy["view"]["busy"] = true.into();
    busy["view"]["turn"] = "t".into();
    state.accept_view(&mut link, busy.clone(), true);
    link.inputs[5] = "B".into();
    let pick = |id: &str| remote::Answer {
        id: id.into(),
        text: "B".into(),
        picks: vec![1],
    };
    state.submit_answer(&mut link, pick("old"));
    assert!(state.take_command().is_none());
    state.submit_answer(&mut link, pick("q"));
    state.submit_answer(&mut link, pick("q"));
    let request: V = serde_json::from_str(&state.take_command().unwrap()).unwrap();
    assert_eq!(
        request,
        json!({"op":"steer","text":"B","thread":"a","route":"r","turn":"t","answerTo":"q","picks":[1]})
    );
    assert!(state.take_command().is_none());
    busy["accepted"] = true.into();
    busy["view"]["rows"] = json!([{"user":true,"turnId":"t","text":"B"}]);
    state.accept_view(&mut link, busy, true);
    assert!(!state.pending());
    assert_eq!(link.inputs[5], "B");
}
#[test]
fn reserved_id_needs_a_matching_started_event_before_live_input() {
    let (mut state, mut link) = ready();
    let mut busy = view("a", json!([{"user":true,"turnId":"t","text":"ask"}]));
    busy["view"]["busy"] = true.into();
    busy["view"]["turn"] = "t".into();
    busy["view"]["steerSupported"] = false.into();
    state.accept_view(&mut link, busy, true);
    link.inputs[5] = "keep typing".into();
    for (thread, turn) in [("b", "t"), ("a", "stale"), ("a", "t")] {
        assert!(!state.can_steer(&link));
        state.event(
            &mut link,
            &json!({"type":"turnReady","thread":thread,"turn":turn}).to_string(),
            true,
        );
    }
    assert!(state.can_steer(&link));
    assert_eq!(link.inputs[5], "keep typing");
    assert!(state.take_command().is_none());
}

#[test]
fn active_turn_reply_is_bound_to_route_turn_and_text_and_can_finish_before_ack() {
    let (mut state, mut link) = ready();
    let mut busy = view("a", json!([{"user":true,"turnId":"t","text":"ask"}]));
    busy["view"]["busy"] = true.into();
    busy["view"]["turn"] = "t".into();
    state.accept_view(&mut link, busy.clone(), true);
    for (at, text) in [(1, "View?\n- Small\n- Large"), (2, "Checking")] {
        state.event(
            &mut link,
            &json!({"type":"stream","thread":"a","at":at,"row":{"turnId":"t","text":text}})
                .to_string(),
            true,
        );
        assert_eq!(link.view["rows"][at]["text"], text);
    }
    let started = Instant::now();
    state.start = Some(started);
    link.inputs[5] = "Large".into();
    assert!(state.can_steer(&link));
    state.submit(&mut link);
    state.submit(&mut link);
    let request: V = serde_json::from_str(&state.take_command().unwrap()).unwrap();
    assert_eq!(
        request,
        json!({"op":"steer","text":"Large","thread":"a","route":"r","turn":"t"})
    );
    assert!(state.take_command().is_none());
    assert!(state.pending());
    let mut ack = busy.clone();
    ack["accepted"] = true.into();
    for (id, s) in [("other", "Large"), ("t", "wrong")] {
        ack["view"]["rows"] = json!([{"user":true,"turnId":id,"text":s}]);
        state.accept_view(&mut link, ack.clone(), true);
        assert_eq!(link.inputs[5], "Large");
        assert!(state.pending());
    }
    state.event(
        &mut link,
        r#"{"type":"error","message":"Task ended"}"#,
        true,
    );
    assert!(!state.pending());
    assert_eq!(link.inputs[5], "Large");
    assert_eq!(state.start, Some(started));
    state.accept_view(&mut link, view("a", json!([])), true);
    assert!(!state.can_steer(&link));
    assert_eq!(link.inputs[5], "Large");
    state.accept_view(&mut link, busy, true);
    state.submit(&mut link);
    ack["view"]["rows"] = json!([{"user":true,"turnId":"t","text":"Large"}]);
    state.accept_view(&mut link, ack, true);
    assert!(!state.pending());
    assert!(link.inputs[5].is_empty());
}

#[test]
fn activity_handoff_only_recovers_local_blanks_in_their_own_project() {
    for same in [true, false] {
        let (mut state, mut visible) = ready();
        visible.view["project"] = json!("one");
        visible.inputs[5] = "private local draft".into();
        state.recurring = Some(Recurring {
            thread: "a".into(),
            text: "never replay".into(),
            delay: Duration::from_secs(300),
            due: Instant::now(),
        });
        let mut dual = (Link::new(V::Null, true), state);
        let kept = RetainedDrafts::take(&mut visible, Some(&mut dual));
        let mut restored = Link::new(V::Null, true);
        let (remote, mut state) = kept.restore(&Context::default(), &mut restored).unwrap();
        assert!(remote.inputs[5].is_empty() && remote.drafts.is_empty());
        assert!(state.recurring.is_none() && state.ask.is_none());
        assert_eq!(state.take_command().as_deref(), Some(r#"{"op":"start"}"#));
        let mut opened = view("b", json!([]));
        opened["view"]["project"] = json!(if same { "one" } else { "other" });
        state.event(&mut restored, &opened.to_string(), true);
        assert_eq!(
            restored.inputs[5],
            if same { "private local draft" } else { "" }
        );
        assert!(state.take_command().is_none() && !restored.logged_in());
    }
}

#[test]
fn proxy_handoff_preserves_only_the_matching_blank_conversation() {
    let (mut state, mut link) = ready();
    link.view["project"] = json!("app");
    link.view["prefs"]["effort"] = json!("high");
    link.inputs[5] = "unsent".into();
    let change = r#"{"type":"rekey","from":"a","thread":"b","project":"app"}"#;
    state.event(&mut link, change, true);
    assert_eq!(link.pin, "a");
    for phase in ["waiting", "failed", "changing"] {
        state.event(
            &mut link,
            &json!({"type":"coreRoute","phase":phase}).to_string(),
            true,
        );
        state.submit(&mut link);
        assert!(state.take_command().is_none());
    }
    state.event(&mut link, &change.replace("app", "other"), true);
    assert_eq!(link.pin, "a");
    link.view["rows"] = json!([{"text":"already used"}]);
    state.event(&mut link, change, true);
    assert_eq!(link.pin, "a");
    link.view["rows"] = json!([]);
    state.event(&mut link, change, true);
    assert_eq!(link.pin, "b");
    assert_eq!(link.destination.as_ref().unwrap().thread, "b");
    assert_eq!(link.view["prefs"]["effort"], "high");
    assert_eq!(link.inputs[5], "unsent");
    state.event(&mut link, r#"{"type":"coreRoute","phase":""}"#, true);
    assert!(state.take_command().is_none());
    state.submit(&mut link);
    let command: V = serde_json::from_str(&state.take_command().unwrap()).unwrap();
    assert_eq!(command["thread"], "b");
    assert_eq!(command["text"], "unsent");
    assert_eq!(command["route"], "r");
}

#[test]
fn blank_account_drafts_stay_with_their_owner_through_recreation() {
    let (mut state, mut link) = ready();
    let page = |thread: &str, owner: &str| {
        let mut event = view(thread, json!([]));
        event["view"]["project"] = json!("one");
        event["view"]["owner"] = json!(owner);
        event.to_string()
    };
    state.event(&mut link, &page("a", "alias-1"), true);
    link.inputs[5] = "first-account-only".into();
    let mut replacement = Link::new(V::Null, true);
    let retained =
        super::super::recreation::RetainedDrafts::take(&mut link, Some(&mut (replacement, state)));
    // Launch returns to the API provider, with the account session gone.
    replacement = Link::new(V::Null, true);
    let (_, mut state) = retained
        .restore(&Context::default(), &mut replacement)
        .unwrap();
    let mut link = replacement;
    assert!(state.take_command().is_some());
    state.event(&mut link, &page("b", ""), true);
    assert_eq!(link.inputs[5], "");
    assert!(state.take_command().is_none());
    state.event(
        &mut link,
        r#"{"type":"state","thread":"b","account":"alias-2","key":true}"#,
        true,
    );
    state.dispatch(&mut link, json!({"op":"recover","id":"a"}));
    assert!(state.take_command().is_none());
    assert_eq!(link.inputs[5], "");
    state.event(
        &mut link,
        r#"{"type":"state","thread":"b","account":"alias-1","key":true}"#,
        true,
    );
    state.dispatch(&mut link, json!({"op":"recover","id":"a"}));
    let action: V = serde_json::from_str(&state.take_command().unwrap()).unwrap();
    assert_eq!(
        action,
        json!({"op":"newAccount","thread":"b","account":"alias-1"})
    );
    state.event(&mut link, &page("c", "alias-2"), true);
    assert_eq!(link.inputs[5], "");
    state.event(
        &mut link,
        r#"{"type":"state","thread":"c","account":"alias-1","key":true}"#,
        true,
    );
    state.dispatch(&mut link, json!({"op":"recover","id":"a"}));
    assert!(state.take_command().is_some());
    state.event(&mut link, &page("d", "alias-1"), true);
    assert_eq!(link.inputs[5], "first-account-only");
    assert!(state.take_command().is_none());
}

#[test]
fn account_changes_invalidate_plugin_actions_and_never_start_a_turn() {
    let (mut state, mut link) = ready();
    state.profile["phone"] = json!(true);
    state.dispatch(&mut link, json!({"op":"signIn"}));
    assert!(state.take_command().is_none());
    state.profile["phone"] = json!(false);
    state.catalog = json!({"actions":["stale"]});
    state.detail = json!({"plugin":"private"});
    state.directory = json!({"threads":[{"id":"old"}]});
    state.page = Page::Plugin;
    link.inputs[5] = "API draft".into();
    state.event(
        &mut link,
        r#"{"type":"accountChanged","thread":"wrong"}"#,
        true,
    );
    assert!(!state.catalog.is_null());
    state.event(&mut link, r#"{"type":"accountChanged","thread":"a"}"#, true);
    assert!(state.catalog.is_null() && state.detail.is_null() && state.directory.is_null());
    assert!(state.page == Page::Extensions);
    state.event(
        &mut link,
        r#"{"type":"state","thread":"a","key":true,"authPending":true}"#,
        true,
    );
    state.submit(&mut link);
    assert!(state.take_command().is_none());
    assert_eq!(link.inputs[5], "API draft");
}

#[test]
fn voice_confirmation_binds_recording_and_service_without_routing_chat_to_transcriber() {
    let (mut state, mut link) = ready();
    let dir = std::env::temp_dir()
        .join(format!("pocket-voice-grant-{}", std::process::id()))
        .join("link-attachments");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("link-voice.wav");
    std::fs::write(&file, [0_u8; 240]).unwrap();
    link.capture.restore(file.clone(), "Voice.wav".into());
    assert!(link.capture.recorded());
    link.view["owner"] = json!("account");
    link.inputs[5] = "keep me".into();
    state.submit(&mut link);
    assert!(state.take_command().is_none());
    state.ask_voice(&mut link, true);
    let op: V = serde_json::from_str(&state.take_command().unwrap()).unwrap();
    assert_eq!(op, json!({"op":"speech","route":"r","thread":"a"}));
    assert!(state.ask.is_none() && !state.pending());
    state.event(&mut link,r#"{"type":"state","thread":"a","account":"account","route":"r","key":true,"speech":"example.org/v1","speechId":"speech-1"}"#,true);
    state.ask_voice(&mut link, true);
    let grant = state.ask.take().unwrap();
    assert!(grant.body.contains("example.org/v1") && grant.body.contains("ChatGPT"));
    for key in [
        "speechId",
        "thread",
        "generation",
        "token",
        "text",
        "prefs",
        "route",
    ] {
        let mut stale = grant.action.clone();
        stale[key] = json!("other");
        state.dispatch(&mut link, stale);
        assert!(!state.pending() && state.take_command().is_none(), "{key}");
        assert!(link.capture.ready());
    }
    state.dispatch(&mut link, grant.action.clone());
    state.dispatch(&mut link, grant.action);
    let send: V = serde_json::from_str(&state.take_command().unwrap()).unwrap();
    assert_eq!(send["op"], "send");
    assert_eq!(send["route"], "r");
    assert_eq!(send["voiceService"], "speech-1");
    assert_eq!(send["text"], "keep me");
    assert!(send.get("speech").is_none() && state.take_command().is_none());
    state.event(
        &mut link,
        r#"{"type":"preparing","id":"stale","thread":"b"}"#,
        true,
    );
    assert!(state.echo.as_ref().unwrap().preparing.is_none());
    state.event(
        &mut link,
        r#"{"type":"preparing","id":"job","thread":"a"}"#,
        true,
    );
    assert_eq!(
        state.echo.as_ref().unwrap().preparing.as_deref(),
        Some("job")
    );
    state.event(&mut link, r#"{"type":"error","message":"cancelled"}"#, true);
    assert!(link.capture.ready() && !state.pending());
    assert_eq!(link.inputs[5], "keep me");
    state.ask_voice(&mut link, true);
    assert!(state.ask.is_some());
    state.event(&mut link,r#"{"type":"state","thread":"a","account":"account","route":"r","key":true,"speech":"example.org/v1","speechId":"speech-2"}"#,true);
    assert!(state.ask.is_none());
    state.ask_voice(&mut link, true);
    assert!(state.ask.is_some());
    state.event(&mut link, r#"{"type":"coreRoute","phase":"waiting"}"#, true);
    assert!(state.ask.is_none() && state.take_command().is_none());
    link.capture.clear();
    assert!(!file.exists());
    std::fs::remove_dir(&dir).unwrap();
    std::fs::remove_dir(dir.parent().unwrap()).unwrap();
}

#[test]
fn fixed_service_model_ignores_stale_picker_state_and_never_leaks_to_a_new_provider() {
    let (mut state, mut link) = ready();
    link.inputs[5] = "keep this draft".into();
    link.view["prefs"]["plan"] = json!(true);
    link.view["prefs"]["tier"] = json!("fast");
    let mut fixed = view("a", json!([]));
    fixed["view"]["choices"] = json!([{"id":"local/echo","levels":[]}]);
    fixed["view"]["fixedModel"] = json!("local/echo");
    fixed["view"]["prefs"] = json!({"model":"local/echo","effort":"","tier":"","plan":false});
    state.event(&mut link, &fixed.to_string(), true);
    assert_eq!(link.view["prefs"]["model"], "local/echo");
    assert_eq!(link.view["prefs"]["effort"], "");
    assert_eq!(link.view["prefs"]["tier"], "");
    assert_eq!(link.view["prefs"]["plan"], true);
    state.event(&mut link, &view("a", json!([])).to_string(), true);
    assert_eq!(link.view["prefs"]["model"], "sample");
    assert_eq!(link.view["prefs"]["effort"], "medium");
    assert_eq!(link.inputs[5], "keep this draft");
    state.event(&mut link, &fixed.to_string(), true);
    state.event(&mut link, &view("b", json!([])).to_string(), true);
    state.event(&mut link, &view("a", json!([])).to_string(), true);
    assert_eq!(link.view["prefs"]["model"], "sample");
}
