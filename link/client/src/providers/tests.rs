use super::*;
use tokio::sync::mpsc;
fn fixture(id: &str) -> (Link, mpsc::Receiver<V>) {
    let mut l = Link::new(
        json!({"user":"fixture","id":id,"token":"fake"}),
        id == "phone",
    );
    let (tx, rx) = mpsc::channel(16);
    let (_sender, events) = std::sync::mpsc::channel();
    l.net = Some(Transport { tx, events });
    l.online = true;
    l.data = Arc::new(devices());
    (l, rx)
}
fn devices() -> V {
    json!({"devices":[
        {"user":"fixture","id":"phone","providerPeer":true,"online":true,"label":"Phone"},
        {"user":"fixture","id":"pc","providerPeer":true,"online":true,"label":"Desktop"},
        {"user":"someone","id":"not-pc","providerPeer":true,"online":true,"label":"Desktop"}
    ]})
}
#[test]
fn provider_import_requires_both_local_confirmations_and_only_one_write() {
    let ctx = Context::default();
    let roster = devices();
    let peers = array(&roster["devices"]);
    for replace in [true, false] {
        let (mut a, mut ra) = fixture("pc");
        let (mut b, mut rb) = fixture("phone");
        b.providers.start();
        assert_eq!(b.providers.picker, Some((String::new(), true)));
        b.begin_import(&ctx, "pc".into(), replace);
        let req = rb.try_recv().unwrap();
        a.provider_packet(&ctx, "not-pc", &req, peers);
        assert!(ra.try_recv().is_err());
        a.provider_packet(&ctx, "phone", &req, peers);
        let offer = ra.try_recv().unwrap();
        a.provider_packet(&ctx, "phone", &req, peers);
        b.provider_packet(&ctx, "pc", &offer, peers);
        assert!(
            a.take_provider_job().is_none()
                && b.take_provider_job().is_none()
                && ra.try_recv().is_err()
        );
        a.provider_consent();
        let export = a.take_provider_job().unwrap();
        assert!(export.document.is_none());
        let doc=json!({"version":1,"providers":[{"base":"https://example.org/v1","keys":["dummy-secret"]}]}).to_string();
        a.provider_result(&ctx, &export.transfer, Ok((doc.clone(), 1)));
        let sealed = ra.try_recv().unwrap();
        assert!(!sealed.to_string().contains("dummy-secret"));
        b.provider_packet(&ctx, "not-pc", &sealed, peers);
        b.provider_consent();
        assert!(b.take_provider_job().is_none());
        b.provider_packet(&ctx, "pc", &sealed, peers);
        assert!(b.take_provider_job().is_none());
        b.provider_consent();
        b.provider_packet(&ctx, "pc", &sealed, peers);
        b.provider_consent();
        let import = b.take_provider_job().unwrap();
        assert_eq!(import.replace, replace);
        assert_eq!(&*import.document.unwrap(), &doc);
        assert!(b.take_provider_job().is_none());
        b.provider_result(&ctx, &import.transfer, Ok((String::new(), 1)));
        a.provider_packet(&ctx, "phone", &rb.try_recv().unwrap(), peers);
        assert!(matches!(a.providers.notice, Some(Ok(0))));
        assert!(matches!(b.providers.notice, Some(Ok(1))));
    }
}
#[test]
fn revocation_and_cancel_erase_the_exchange_without_a_provider_job() {
    let ctx = Context::default();
    let (mut device, mut rx) = fixture("phone");
    device.begin_import(&ctx, "pc".into(), true);
    let req = rx.try_recv().unwrap();
    device.data = Arc::new(json!({"devices":[]}));
    device.check_provider_time(&ctx);
    assert!(device.providers.session.is_none());
    device.provider_packet(&ctx, "pc", &req, array(&devices()["devices"]));
    assert!(device.take_provider_job().is_none());
    device.account(V::Null);
    assert!(!device.providers.active());
}

#[tokio::test]
#[ignore = "run with the temporary loopback server via server/tests/pocket_providers.py"]
async fn two_native_peers_exchange_providers_over_loopback() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let client = |mobile: bool| {
                let prefix = if mobile { "PHONE" } else { "HOST" };
                let id = std::env::var(format!("LINK_QA_{prefix}_ID")).unwrap();
                let token = std::env::var(format!("LINK_QA_{prefix}_TOKEN")).unwrap();
                let mut peer = Link::new(json!({"token":token,"user":"alex","id":id}), mobile);
                peer.net = Some(crate::transport::latency::peer(
                    token,
                    Duration::from_millis(32),
                ));
                peer
            };
            let mut pc = client(false);
            let mut phone = client(true);
            let ctx = Context::default();
            let mut tick = tokio::time::interval(Duration::from_millis(16));
            let drive = |a: &mut Link, b: &mut Link| {
                for node in [a, b] {
                    assert!(node.tick(&ctx).is_empty());
                    assert!(node.error.is_empty(), "unexpected link error");
                    assert!(!node.data.to_string().contains("never-in-snapshot"));
                }
            };
            let start = Instant::now();
            while ![&pc, &phone].iter().all(|node| {
                node.online
                    && array(&node.data["devices"])
                        .iter()
                        .any(|d| peer(&node.session, d))
            }) {
                tick.tick().await;
                drive(&mut pc, &mut phone);
                assert!(
                    start.elapsed() < Duration::from_secs(20),
                    "peer discovery timed out"
                );
            }
            let doc =
                json!({"version":1,"providers":[{"name":"Mock","base":"https://example.org/v1",
            "keys":["never-in-snapshot"],"models":[],"chat_api":true,"enabled":true}]})
                .to_string();
            for replace in [true, false] {
                let (a, b) = if replace {
                    (&mut pc, &mut phone)
                } else {
                    (&mut phone, &mut pc)
                };
                b.begin_import(&ctx, txt(&a.session["id"]).into(), replace);
                let mut writes = 0;
                let start = Instant::now();
                loop {
                    tick.tick().await;
                    drive(a, b);
                    assert!(
                        start.elapsed() < Duration::from_secs(8),
                        "provider exchange timed out"
                    );
                    assert!(
                        !matches!(a.providers.notice, Some(Err(_)))
                            && !matches!(b.providers.notice, Some(Err(_)))
                    );
                    if let (Some(Stage::Consent(export)), Some(Stage::Waiting(import))) = (
                        a.providers.session.as_ref().map(|s| &s.stage),
                        b.providers.session.as_ref().map(|s| &s.stage),
                    ) {
                        assert_eq!(export.code, import.code);
                        a.provider_consent();
                        let job = a.take_provider_job().unwrap();
                        assert!(job.document.is_none());
                        a.provider_result(&ctx, &job.transfer, Ok((doc.clone(), 1)));
                    }
                    if b.provider_pending() {
                        b.provider_consent();
                        let job = b.take_provider_job().unwrap();
                        assert_eq!(job.replace, replace);
                        assert!(job.document.as_deref().is_some_and(|d| d == &doc));
                        writes += 1;
                        b.provider_result(&ctx, &job.transfer, Ok((String::new(), 1)));
                    }
                    if matches!(a.providers.notice, Some(Ok(0)))
                        && matches!(b.providers.notice, Some(Ok(1)))
                    {
                        break;
                    }
                }
                assert_eq!(writes, 1);
                println!(
                    "provider exchange replace={replace} took {} ms",
                    start.elapsed().as_millis()
                );
                a.dismiss_provider(&ctx);
                b.dismiss_provider(&ctx);
            }
        })
        .await;
}

#[test]
fn unconfirmed_apply_has_a_deadline_and_late_results_are_not_reused() {
    let ctx = Context::default();
    let (mut link, _) = fixture("phone");
    link.providers.session = Some(Session {
        id: "expired".into(),
        peer: "pc".into(),
        stage: Stage::Applying,
        replace: true,
        until: Instant::now() - Duration::from_millis(1),
    });
    link.check_provider_time(&ctx);
    assert!(matches!(
        link.providers.notice,
        Some(Err(ProviderProblem::Unconfirmed))
    ));
    link.provider_result(&ctx, "expired", Ok((String::new(), 2)));
    assert!(matches!(
        link.providers.notice,
        Some(Err(ProviderProblem::Unconfirmed))
    ));
}
