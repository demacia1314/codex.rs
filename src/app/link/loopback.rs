//! The browser, relay, desktop application and bundled Core all participate.
//! Only the provider endpoint, account and device storage belong to the fixture.
use super::*;
use crate::config::{Mapping, Provider};
use std::env;

#[tokio::test]
#[ignore = "run through link/server/tests/pocket_live.py with isolated data"]
async fn loopback_phone_to_core() {
    tokio::task::LocalSet::new().run_until(run()).await;
}

async fn run() {
    let env = |key| env::var(key).unwrap();
    let home = std::path::PathBuf::from(env("LOCALAPPDATA"));
    assert!(
        home.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("isolated-pocket-")
    );
    let port = env("LINK_QA_MODEL_PORT").parse::<u16>().unwrap();
    let account: V = serde_json::from_str(&env("LINK_QA_DESKTOP")).unwrap();
    let cwd = home.join("project");
    std::fs::create_dir(&cwd).unwrap();
    let extra = home.join("notes");
    std::fs::create_dir(&extra).unwrap();
    let cwd = cwd.display().to_string();
    let ctx = Context::default();
    let settings = Settings {
        projects: vec![cwd.clone(), extra.display().to_string()],
        providers: vec![Provider {
            name: "fixture".into(),
            base: format!("http://127.0.0.1:{port}/v1"),
            models: vec![Mapping::parse("native-test=mock-v1")],
            keys: vec!["disposable".into()],
            ..Default::default()
        }],
        pool: true,
        model: "native-test".into(),
        ..Default::default()
    };
    settings.validate().unwrap();
    let gateway = Gateway::new(settings.clone()).unwrap();
    let mut app = App::new(&ctx, settings, gateway);
    app.devices = codex_link::Link::loopback_fixture(account);
    let mut frame = tokio::time::interval(Duration::from_millis(12));
    frame.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let start = Instant::now();
    let mut submitted = false;
    let mut parked: Option<String> = None;
    let mut complete = false;
    let mut count = 0;
    loop {
        frame.tick().await;
        assert!(start.elapsed().as_secs() < 75, "{}", app.chat.error);
        app.chat.poll(&ctx);
        if app.chat.ready && !submitted {
            app.chat.draft = "hold this turn".into();
            app.chat.send();
            submitted = true;
            app.chat.draft = "local notes".into();
        }
        if !submitted {
            continue;
        }
        app.link_tick(&ctx);
        if complete {
            if home.join("checked").is_file() {
                let watcher = app.devices.watchers().first().unwrap();
                let pin = watcher["pin"].as_str().unwrap();
                assert!(pin.starts_with("draft-") && pin.contains("_p-"));
                let selected =
                    app.chat
                        .with_link_document(watcher["id"].as_str().unwrap(), pin, false, |c| {
                            c.active.cwd.clone()
                        });
                assert_eq!(selected.as_deref(), extra.to_str());
                assert_eq!(app.chat.active.cwd, cwd);
                break;
            }
            continue;
        }
        let messages = |c: &Chat| {
            c.entries
                .iter()
                .filter(|e| e.user && e.body == "mobile follow-up")
                .count()
        };
        let (seen, busy) = if let Some(id) = &parked {
            assert_eq!(app.chat.draft, "another draft");
            assert_eq!(messages(&app.chat), 0);
            let device = app
                .devices
                .watchers()
                .first()
                .and_then(|w| w["id"].as_str());
            let Some(report) = device.and_then(|d| {
                app.chat.with_link_document(d, id, false, |c| {
                    assert_eq!(c.draft, "local notes");
                    (messages(c), c.busy)
                })
            }) else {
                continue;
            };
            report
        } else {
            assert_eq!(app.chat.draft, "local notes");
            (messages(&app.chat), app.chat.busy)
        };
        if seen != count {
            assert!(busy && seen == count + 1 && seen <= 3);
            println!("Core echo {seen}, parked={}", parked.is_some());
            count = seen;
        }
        if seen == 1
            && parked.is_none()
            && !app.chat.waiting("turn/steer")
            && env("LINK_QA_PARK") == "1"
        {
            parked = Some(app.chat.active.id.clone());
            app.chat.reset(cwd.clone());
            app.chat.draft = "another draft".into();
        }
        if !busy && seen > 0 {
            assert_eq!(
                seen,
                3,
                "error={}, last={:?}",
                app.chat.error,
                app.chat.entries.last().map(|r| &r.body)
            );
            complete = true;
        }
    }
    assert_eq!(count, 3);
}
