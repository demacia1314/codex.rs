use super::*;

fn history() -> Vec<V> {
    (0..200).map(|i| {
        let mut row = json!({"turnId":format!("t{}",i/2),"user":i%2==0});
        let text = match i%10 {
            1 => format!("### Result {i}\n\nMixed **text** with [link](https://example.com/{i}) and ~short~ words."),
            3 => format!("Another result {i}\n\n~~~rust\nfn main() {{ println!(\"Hello {i}\"); }}\n~~~"),
            5 => format!("|A|B|\n|---|---|\n|row|{i}|\n|other|**value**|\n\n$a_1 + a_2$"),
            7 => format!("## 测试 {i}\n\n> A quoted paragraph with inline text.\n\n- First\n- Second\n"),
            9 => {
                row["kind"] = json!("diff");
                format!("-old text\n+different {i}")
            }
            _ => format!("消息 {i} — {}", "Text with punctuation, 你好。".repeat(i%4+1)),
        };
        row["text"]=json!(text);
        if i%52 == 0 {
            row["files"]=json!(["voice-3s-test.wav","photo.jpg"]);
        }
        row
    }).collect()
}

struct Pass {
    size: Vec2,
    calls: usize,
    labels: Vec<(String, Pos2)>,
    elapsed: Duration,
}

fn frame(
    ctx: &Context,
    mut cache: Option<&mut Cache>,
    rows: &[V],
    size: Vec2,
    y: f32,
    en: bool,
    moving: Option<&str>,
) -> Pass {
    let mut calls = 0;
    let mut extent = Vec2::ZERO;
    let start = Instant::now();
    let output = ctx.run(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            ..Default::default()
        },
        |ctx| {
            CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                let scroll = ScrollArea::vertical()
                    .vertical_scroll_offset(y)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let mut draw = |ui: &mut Ui, _: usize, row: &V| {
                            calls += 1;
                            if row["user"] == true && Some(txt(&row["turnId"])) == moving {
                                ui.add_space(8.);
                            }
                            remote::message(ui, en, row, true, &mut ReplyDraft::default(), None);
                        };
                        if let Some(data) = cache.as_deref_mut() {
                            data.show(ui, rows, en, moving, draw);
                        } else {
                            for (i, row) in rows.iter().enumerate() {
                                ui.push_id(("row", i, txt(&row["turnId"])), |ui| draw(ui, i, row));
                            }
                        }
                    });
                extent = scroll.content_size;
            });
        },
    );
    let elapsed = start.elapsed();
    let labels = output
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            Shape::Text(t) if s.clip_rect.intersects(t.visual_bounding_rect()) => {
                Some((t.galley.text().to_owned(), t.pos))
            }
            _ => None,
        })
        .collect();
    Pass {
        size: extent,
        calls,
        labels,
        elapsed,
    }
}

#[test]
fn terminal_rows_are_localized_compact_and_do_not_show_host_diagnostics() {
    let rows = [
        json!({"kind":"failed","text":"host error"}),
        json!({"kind":"interrupted","turnId":"bad-id"}),
        json!({"kind":"missing","questions":[{"title":"private"}]}),
    ];
    let ctx = Context::default();
    let mut cache = Cache::default();
    for (en, expected) in [
        (
            true,
            [
                "Turn failed",
                "Turn interrupted",
                "Turn ended without a final reply",
            ],
        ),
        (
            false,
            ["本轮执行失败", "本轮已中断", "本轮已结束，未收到最终回复"],
        ),
    ] {
        let result = frame(
            &ctx,
            Some(&mut cache),
            &rows,
            vec2(312., 480.),
            0.,
            en,
            None,
        );
        assert_eq!(
            result
                .labels
                .iter()
                .map(|(s, _)| s.as_str())
                .collect::<Vec<_>>(),
            expected
        );
        assert!(result.size.y < 140.);
    }
}

#[test]
fn failed_turn_reason_switches_language_in_place_without_rendering_private_details() {
    let rows = [
        json!({"kind":"failed","reason":"AUTH","text":"private"}),
        json!({"kind":"failed","reason":"PARTIAL","message":"private"}),
        json!({"kind":"failed","reason":"private","text":"private"}),
    ];
    let ctx = Context::default();
    let mut cache = Cache::default();
    for (en, first, partial) in [
        (
            true,
            "Check your sign-in or API key.",
            "Reply incomplete. Received content was kept.",
        ),
        (
            false,
            "服务未授权，请检查登录状态或密钥",
            "回复未完成，已保留收到的内容",
        ),
    ] {
        let real = frame(
            &ctx,
            Some(&mut cache),
            &rows,
            vec2(260., 520.),
            0.,
            en,
            None,
        );
        assert_eq!(real.labels.len(), 3);
        assert_eq!(real.labels[0].0, format!("[AUTH] {first}"));
        assert_eq!(real.labels[1].0, format!("[PARTIAL] {partial}"));
        assert_eq!(
            real.labels[2].0,
            if en {
                "Turn failed"
            } else {
                "本轮执行失败"
            }
        );
        assert!(real.labels.iter().all(|(_, pos)| pos.x >= 30.));
        assert!(real.size.x <= 260.5);
    }
}

#[test]
fn cached_rows_match_full_layout_across_changes() {
    let (fast, full) = (Context::default(), Context::default());
    let mut cache = Cache::default();
    let mut rows = history();
    for (size, en, pixels) in [
        (vec2(393., 617.), false, 1.),
        (vec2(393., 617.), true, 1.),
        (vec2(320., 430.), true, 2.625),
        (vec2(712., 247.), true, 2.625),
    ] {
        for ctx in [&fast, &full] {
            ctx.set_pixels_per_point(pixels);
            // egui adjusts the old viewport for the first pass after zoom.
            // The following frame receives the new device size.
            let _ = ctx.run(RawInput::default(), |_| {});
        }
        let a = frame(&fast, Some(&mut cache), &rows, size, 0., en, None);
        let b = frame(&full, None, &rows, size, 0., en, None);
        assert!(
            a.calls >= rows.len(),
            "font/viewport change measured {} rows",
            a.calls
        );
        assert_eq!(a.size, b.size);
        assert_eq!(a.labels, b.labels);
        for (step, f) in [0., 0.17, 0.46, 0.66, 0.97, 1., 0.5, 0.]
            .into_iter()
            .enumerate()
        {
            let y = ((b.size.y - size.y) * f).max(0.);
            let moving = (step == 1).then_some("t1");
            if step == 3 {
                rows[3]["text"] = json!(format!("new {size:?} {en} {}", "word ".repeat(192)));
                rows[90]["text"] = json!("updated stream");
                rows[90]["truncated"] = json!(true);
            }
            if step == 4 {
                rows[3]["text"] = json!("short");
                rows[90]["files"] = json!(["document.txt"]);
            }
            let a = frame(&fast, Some(&mut cache), &rows, size, y, en, moving);
            let b = frame(&full, None, &rows, size, y, en, moving);
            assert!(
                a.calls < 30,
                "{step} at {size:?} {en} laid out {} rows",
                a.calls
            );
            assert_eq!(a.size, b.size, "scroll extent step {step} at {size:?}");
            assert_eq!(a.labels, b.labels, "viewport step {step} at {size:?}");
        }
    }
    for ctx in [&fast, &full] {
        let mut defs = FontDefinitions::default();
        let font = defs.font_data.values().next().unwrap().clone();
        defs.font_data.insert("pocket-cjk".into(), font);
        defs.families
            .get_mut(&FontFamily::Proportional)
            .unwrap()
            .insert(0, "pocket-cjk".into());
        ctx.set_fonts(defs);
    }
    let size = vec2(712., 247.);
    let a = frame(&fast, Some(&mut cache), &rows, size, 2000., true, None);
    let b = frame(&full, None, &rows, size, 2000., true, None);
    assert!(
        a.calls >= rows.len(),
        "font/viewport change measured {} rows",
        a.calls
    );
    assert_eq!(a.labels, b.labels);
    assert_eq!(a.size, b.size);
    rows.truncate(61);
    let a = frame(&fast, Some(&mut cache), &rows, size, 1000., true, None);
    let b = frame(&full, None, &rows, size, 1000., true, None);
    assert_eq!(a.labels, b.labels);
    assert_eq!(a.size, b.size);
    assert_eq!(cache.measured.len(), rows.len());
}

#[test]
#[ignore = "timing run, use a release build"]
fn timings_for_a_scrolling_history() {
    let rows = history();
    let size = vec2(393., 617.);
    let (fast, full) = (Context::default(), Context::default());
    let mut cache = Cache::default();
    let mut all = [Vec::new(), Vec::new()];
    let mut calls = 0;
    for i in 0..210 {
        let y = ((i * 137) % 18000) as f32;
        let a = frame(&fast, Some(&mut cache), &rows, size, y, true, None);
        let b = frame(&full, None, &rows, size, y, true, None);
        assert_eq!(a.size, b.size);
        assert_eq!(a.labels, b.labels);
        if i >= 10 {
            calls += a.calls;
            all[0].push(a.elapsed.as_micros());
            all[1].push(b.elapsed.as_micros());
        }
    }
    for (name, mut d) in ["visible", "full"].into_iter().zip(all) {
        d.sort_unstable();
        println!(
            "{name} egui cpu (200 samples) p50={}us p95={}us max={}us",
            d[99], d[189], d[199]
        );
    }
    println!("visible layout calls {calls}/40000");
}
