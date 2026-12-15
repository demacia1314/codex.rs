//! Run the child with a private environment so parallel tests and the machine's
//! actual proxy settings are never changed. No DNS or external service.
use super::*;
use std::net::SocketAddr;
use tokio::net::TcpListener;

type Hops = Arc<Mutex<Vec<&'static str>>>;

async fn endpoint(listener: TcpListener, via: &'static str, tls: Hops) {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let mut connections = tokio::task::JoinSet::new();
    while let Ok((peer, address)) = listener.accept().await {
        while connections.try_join_next().is_some() {}
        let log = tls.clone();
        connections.spawn(async move {
            // A direct request must start a TLS handshake at the origin.
            // The local fixtures deliberately never complete that handshake.
            let mut first = [0];
            if let Ok(1) = peer.peek(&mut first).await
                && first[0] == 0x16
            {
                log.lock().unwrap().push(if via=="origin" {via} else {"wrong TLS host"});
                return;
            }
            let mut lines = BufReader::new(peer).lines();
            while let Ok(Some(first)) = lines.next_line().await {
                let mut authorization = false;
                while let Ok(Some(line)) = lines.next_line().await {
                    authorization |= line.to_ascii_lowercase().starts_with("authorization:");
                    if line.is_empty() {
                        break;
                    }
                }
                if first.starts_with("CONNECT ") {
                    let expected = !authorization && via!="origin" && first.starts_with("CONNECT route.invalid:");
                    log.lock().unwrap().push(if expected {via} else {"unexpected CONNECT"});
                    let _ = lines.get_mut().get_mut()
                        .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
                    return;
                }
                let marker = match (via, first.as_str()) {
                    ("origin", request) if request.starts_with("GET /check ") => "origin",
                    ("proxy" | "second", request)
                        if request.starts_with("GET http://route.invalid:") =>
                    {
                        via
                    }
                    _ => "unexpected",
                };
                let body = format!(
                    "HTTP/1.1 200 OK\r\nX-Peer: {address}\r\nContent-Length: {}\r\n\r\n{marker}",
                    marker.len()
                );
                if lines
                    .get_mut()
                    .get_mut()
                    .write_all(body.as_bytes())
                    .await
                    .is_err()
                {
                    break;
                }
            }
        });
    }
}

#[tokio::test]
async fn route_changes_use_no_stale_proxy_and_never_proxy_loopback() {
    exercise(false).await;
}

#[cfg(windows)]
#[tokio::test]
async fn pooled_windows_requests_follow_live_system_proxy_changes() {
    exercise(true).await;
}

async fn check_tls(pools: &Clients, url: &str) {
    let url = url.replacen("http:", "https:", 1);
    let result = pools
        .for_url(&url)
        .unwrap()
        .get(&url)
        .bearer_auth("fixture")
        .send()
        .await;
    assert!(result.is_err());
}

async fn exercise(registry: bool) {
    const CHILD: &str = "CODEX_LINK_TEST_ROUTE";
    const SYSTEM: &str = "CODEX_LINK_TEST_SYSTEM";
    if let Ok(port) = std::env::var(CHILD) {
        let port: u16 = port.parse().unwrap();
        fn configure(b: ClientBuilder) -> ClientBuilder {
            b.resolve("route.invalid", SocketAddr::from(([127, 0, 0, 1], 0)))
                .timeout(std::time::Duration::from_secs(3))
        }
        let pools = Clients::new(configure).unwrap();
        let url = format!("http://route.invalid:{port}/check");
        let local = format!("http://127.0.0.1:{port}/check");
        assert!(route().is_system());
        #[cfg(windows)]
        if registry {
            changes(&std::env::var(SYSTEM).unwrap(), pools, &url).await;
            return;
        }
        for enabled in [true, false, true, false] {
            set_route(Route::system(enabled));
            let expected = if enabled { "proxy" } else { "origin" };
            for client in [
                pools.for_url(&url).unwrap(),
                configure(builder()).build().unwrap(),
            ] {
                let response = client.get(&url).send().await.unwrap();
                assert_eq!(response.text().await.unwrap(), expected);
            }
            check_tls(&pools, &url).await;
            check_tls(&pools, &local).await;
            let response = pools
                .for_url(&local)
                .unwrap()
                .get(&local)
                .send()
                .await
                .unwrap();
            assert_eq!(response.text().await.unwrap(), "origin");
        }
        let first = std::env::var("HTTP_PROXY").unwrap();
        let second = std::env::var(SYSTEM).unwrap();
        for (target, expected) in [(&second, "second"), (&first, "proxy"), (&second, "second")] {
            set_route(Route::custom(target).unwrap());
            for client in [
                pools.for_url(&url).unwrap(),
                configure(builder()).build().unwrap(),
            ] {
                assert_eq!(
                    client.get(&url).send().await.unwrap().text().await.unwrap(),
                    expected
                );
                assert_eq!(
                    client
                        .get(&local)
                        .send()
                        .await
                        .unwrap()
                        .text()
                        .await
                        .unwrap(),
                    "origin"
                );
            }
            check_tls(&pools, &url).await;
            check_tls(&pools, &local).await;
        }
        set_route(Route::Direct);
        assert_eq!(
            pools
                .for_url(&url)
                .unwrap()
                .get(&url)
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap(),
            "origin"
        );
        return;
    }
    let origin = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let second = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let backup = second.local_addr().unwrap();
    let port = origin.local_addr().unwrap().port();
    let address = format!("http://{}", proxy.local_addr().unwrap());
    let tls = Hops::default();
    let servers = [
        tokio::spawn(endpoint(origin, "origin", tls.clone())),
        tokio::spawn(endpoint(proxy, "proxy", tls.clone())),
        tokio::spawn(endpoint(second, "second", tls.clone())),
    ];
    let name = std::thread::current().name().unwrap().to_owned();
    let output = tokio::task::spawn_blocking(move || {
        let mut child = std::process::Command::new(std::env::current_exe().unwrap());
        for key in [
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "ALL_PROXY",
            "http_proxy",
            "https_proxy",
            "all_proxy",
        ] {
            if registry {
                child.env_remove(key);
            } else {
                child.env(key, &address);
            }
        }
        if registry {
            child.env_remove("NO_PROXY").env_remove("no_proxy").env(
                SYSTEM,
                format!("{},{}", address.trim_start_matches("http://"), backup),
            );
        } else {
            child
                .env(SYSTEM, backup.to_string())
                .env("NO_PROXY", "bypass.invalid")
                .env("no_proxy", "bypass.invalid");
        }
        child
            .env_remove("REQUEST_METHOD")
            .env(CHILD, port.to_string())
            .args(["--exact", &name, "--nocapture"])
            .output()
            .unwrap()
    })
    .await
    .unwrap();
    for task in servers {
        task.abort();
    }
    let log = String::from_utf8_lossy(&output.stdout);
    if std::env::var_os("CODEX_LINK_ROUTE_TIMING").is_some() {
        print!("{log}");
    }
    assert!(
        output.status.success() && log.contains("1 passed"),
        "{log} {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let expected = if registry {
        vec![
            "origin", "proxy", "second", "origin", "proxy", "origin", "origin", "proxy", "origin",
        ]
    } else {
        vec![
            "proxy", "origin", "origin", "origin", "proxy", "origin", "origin", "origin", "second",
            "origin", "proxy", "origin", "second", "origin",
        ]
    };
    assert_eq!(*tls.lock().unwrap(), expected, "wrong HTTPS route");
}

// Only the dedicated child process sees this temporary registry root. Write
// via the explicit test handle, never via the real Internet Settings key.
#[cfg(windows)]
async fn changes(address: &str, pools: Clients, url: &str) {
    use windows_registry::{CURRENT_USER, Key};
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RegOverridePredefKey};

    struct TestRoot(String, Key);
    impl Drop for TestRoot {
        fn drop(&mut self) {
            // SAFETY: undo the process-local override while its handle is still alive.
            if unsafe { RegOverridePredefKey(HKEY_CURRENT_USER, std::ptr::null_mut()) } == 0 {
                let _ = CURRENT_USER.remove_tree(&self.0);
            }
        }
    }

    let mut nonce = [0_u8; 16];
    getrandom::getrandom(&mut nonce).unwrap();
    let path = format!(
        r"Software\CodexRsRouteTest-{:032x}",
        u128::from_ne_bytes(nonce)
    );
    let key = CURRENT_USER
        .options()
        .create()
        .read()
        .write()
        .volatile()
        .open(&path)
        .unwrap();
    let root = TestRoot(path, key);
    let network = root
        .1
        .options()
        .create()
        .read()
        .write()
        .volatile()
        .open(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings")
        .unwrap();
    let (main, second) = address.split_once(',').unwrap();
    // SAFETY: this child runs just one test and TestRoot owns the handle.
    assert_eq!(
        unsafe { RegOverridePredefKey(HKEY_CURRENT_USER, root.1.as_raw()) },
        0
    );
    for (enabled, installed, bypass, expected) in [
        (true, 0, "", "origin"),
        (true, 1, "", "proxy"),
        (true, 1, "", "second"),
        (true, 1, "other.invalid;route.invalid", "origin"),
        (true, 1, "other.invalid", "proxy"),
        (true, 0, "", "origin"),
        (false, 1, "", "origin"),
        (true, 1, "", "proxy"),
        (false, 1, "", "origin"),
    ] {
        network
            .set_string(
                "ProxyServer",
                if expected == "second" { second } else { main },
            )
            .unwrap();
        network.set_string("ProxyOverride", bypass).unwrap();
        network.set_u32("ProxyEnable", installed).unwrap();
        set_route(Route::system(enabled));
        check_tls(&pools, url).await;
        let first = pools.for_url(url).unwrap().get(url).send().await.unwrap();
        let connection = first.headers()["x-peer"].clone();
        assert_eq!(
            first.text().await.unwrap(),
            expected,
            "system={enabled} proxy={installed} bypass={bypass}"
        );
        let response = pools.for_url(url).unwrap().get(url).send().await.unwrap();
        assert_eq!(
            response.headers()["x-peer"],
            connection,
            "unchanged route should reuse TCP"
        );
        assert_eq!(
            response.text().await.unwrap(),
            expected,
            "system={enabled} proxy={installed} bypass={bypass}"
        );
    }
    if std::env::var_os("CODEX_LINK_ROUTE_TIMING").is_some() {
        for enabled in [false, true, false, true] {
            set_route(Route::system(enabled));
            std::hint::black_box(pools.for_url(url).unwrap());
            let mut ns = Vec::with_capacity(20_000);
            for _ in 0..20_000 {
                let start = std::time::Instant::now();
                std::hint::black_box(pools.for_url(url).unwrap());
                ns.push(start.elapsed().as_nanos());
            }
            ns.sort_unstable();
            println!(
                "system={enabled} N=20000 route ns median={} p95={} p99={} max={}",
                ns[10_000], ns[19_000], ns[19_800], ns[19_999]
            );
        }
    }
}
