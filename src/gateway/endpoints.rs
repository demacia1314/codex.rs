//! Chat Completions providers can expose either a root endpoint or /v1.
//! An explicit path always wins. Learn the bare-origin layout before sending
//! large requests: an HTTP/1 server can close early without reading the body,
//! leaving a reset instead of the 404 that would allow a safe path fallback.
use reqwest::{Client, RequestBuilder, Response, StatusCode, Url, header};
use std::{collections::VecDeque, sync::Mutex, time::Duration};

struct Entry {
    provider: String,
    origin: String,
    versioned: bool,
    confirmed: bool,
}

#[derive(Default)]
pub(super) struct Paths(Mutex<VecDeque<Entry>>);

impl Paths {
    fn lookup(&self, provider: &str, origin: &str) -> Option<bool> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .find(|e| e.provider == provider && e.origin == origin)
            .map(|e| e.versioned)
    }

    fn save(&self, provider: &str, origin: &str, versioned: bool, confirmed: bool) {
        let mut entries = self.0.lock().unwrap();
        if let Some(index) = entries
            .iter()
            .position(|e| e.provider == provider && e.origin == origin)
        {
            // A successful chat request beats an independent models endpoint.
            if !confirmed && entries[index].confirmed {
                return;
            }
            entries.remove(index);
        }
        if entries.len() >= 128 {
            entries.pop_front();
        }
        entries.push_back(Entry {
            provider: provider.to_owned(),
            origin: origin.to_owned(),
            versioned,
            confirmed,
        });
    }

    pub(super) fn models(&self, provider: &str, url: &Url) {
        self.save(
            provider,
            &url.origin().ascii_serialization(),
            url.path() == "/v1/models",
            false,
        );
    }

    // No bearer token, payload, query, or redirect. No side effecting probe.
    // Only switch if the root is absent and /v1 advertises a valid route.
    async fn probe(client: &Client, root: &Url, versioned: &Url) -> reqwest::Result<bool> {
        let result = client.head(root.clone()).send().await?;
        if result.status() != StatusCode::NOT_FOUND {
            return Ok(false);
        }
        let result = client.head(versioned.clone()).send().await?;
        Ok(result.status().is_success()
            || result.status() == StatusCode::METHOD_NOT_ALLOWED
                && result
                    .headers()
                    .get_all(header::ALLOW)
                    .iter()
                    .filter_map(|v| v.to_str().ok())
                    .any(|s| s.split(',').any(|m| m.trim().eq_ignore_ascii_case("POST"))))
    }

    pub(super) async fn send(
        &self,
        provider: &str,
        client: &Client,
        request: RequestBuilder,
        chat: bool,
    ) -> reqwest::Result<Response> {
        let root = request.build()?;
        if !chat || !matches!(root.url().path(), "/chat/completions" | "/models") {
            return client.execute(root).await;
        }
        let Some(mut v1) = root.try_clone() else {
            return client.execute(root).await;
        };
        v1.url_mut().set_path(&format!("/v1{}", root.url().path()));
        let origin = root.url().origin().ascii_serialization();
        let post = root.url().path() == "/chat/completions";
        let prefer_v1 = if let Some(v1) = self.lookup(provider, &origin) {
            v1
        } else if post
            && root
                .body()
                .and_then(|b| b.as_bytes())
                .is_some_and(|b| b.len() >= 32 * 1024)
        {
            matches!(
                tokio::time::timeout(
                    Duration::from_millis(1000),
                    Self::probe(client, root.url(), v1.url())
                )
                .await,
                Ok(Ok(true))
            )
        } else {
            false
        };
        let (first, alternate) = if prefer_v1 { (v1, root) } else { (root, v1) };
        let mut result = client.execute(first).await?;
        // Only a missing endpoint allows a second, same-origin attempt. Never
        // replay on ambiguous disconnects, timeouts, authentication or limits.
        if matches!(
            result.status(),
            StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED
        ) {
            drop(result);
            result = client.execute(alternate).await?;
        }
        if post && result.status().is_success() {
            self.save(
                provider,
                &origin,
                result.url().path() == "/v1/chat/completions",
                true,
            );
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Router, body::Bytes, http::Method, routing::post};
    use std::sync::Arc;

    #[tokio::test]
    async fn bare_origin_probes_without_credentials_and_sends_one_large_body() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let observed = log.clone();
        let app = Router::new()
            .route(
                "/v1/chat/completions",
                post(|data: Bytes| async move { data.len().to_string() }),
            )
            .layer(axum::middleware::from_fn(
                move |request: axum::extract::Request, next: axum::middleware::Next| {
                    let seen = observed.clone();
                    async move {
                        seen.lock().unwrap().push((
                            request.method().clone(),
                            request.uri().clone(),
                            request.headers().clone(),
                        ));
                        next.run(request).await
                    }
                },
            ));
        let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let client = Client::builder().no_proxy().build().unwrap();
        let paths = Paths::default();
        for size in [1024 * 1024, 512 * 1024, 41069, 1] {
            let request = client
                .post(format!("{base}/chat/completions"))
                .bearer_auth("test")
                .body(vec![1; size]);
            let r = paths.send("p", &client, request, true).await.unwrap();
            assert_eq!(r.text().await.unwrap(), size.to_string());
        }
        task.abort();
        let log = log.lock().unwrap();
        assert_eq!(log.len(), 6);
        for (method, uri, headers) in &log[..2] {
            assert_eq!(method, Method::HEAD, "{uri}");
            assert!(!headers.contains_key(header::AUTHORIZATION));
        }
        for (method, uri, headers) in &log[2..] {
            assert_eq!(method, Method::POST);
            assert_eq!(uri.path(), "/v1/chat/completions");
            assert_eq!(headers[header::AUTHORIZATION], "Bearer test");
        }
    }

    #[tokio::test]
    async fn discovered_path_is_scoped_and_a_valid_post_outweighs_models() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let app = Router::new()
            .route("/chat/completions", post(|_: Bytes| async { "root" }))
            .route("/v1/chat/completions", post(|_: Bytes| async { "v1" }))
            .route(
                "/api/custom/chat/completions",
                post(|_: Bytes| async { "custom" }),
            );
        let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let paths = Paths::default();
        let client = Client::builder().no_proxy().build().unwrap();
        paths.models("p", &format!("{base}/v1/models").parse().unwrap());
        for (id, prefix, expected) in [
            ("p", "", "v1"),
            ("q", "", "root"),
            ("p", "/api/custom", "custom"),
            ("p", "", "v1"),
        ] {
            let req = client
                .post(format!("{base}{prefix}/chat/completions"))
                .body("payload");
            let r = paths.send(id, &client, req, true).await.unwrap();
            assert_eq!(r.text().await.unwrap(), expected);
            paths.models("p", &format!("{base}/models").parse().unwrap());
        }
        assert_eq!(paths.lookup("p", "https://elsewhere.test"), None);
        task.abort();
    }

    #[tokio::test]
    async fn uncertain_and_rejected_submissions_never_try_an_alternate_path() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let paths = Paths::default();
        let client = Client::builder().no_proxy().build().unwrap();
        for code in [401, 403, 408, 429, 500, 502, 503, 0] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let base = format!("http://{}", listener.local_addr().unwrap());
            let count = Arc::new(AtomicUsize::new(0));
            let seen = count.clone();
            let server = tokio::spawn(async move {
                while let Ok((mut socket, _)) = listener.accept().await {
                    let mut packet = Vec::new();
                    let mut buf = [0; 1024];
                    while !packet.ends_with(b"\r\n\r\npayload") {
                        let Ok(n) = socket.read(&mut buf).await else {
                            break;
                        };
                        if n == 0 {
                            break;
                        }
                        packet.extend_from_slice(&buf[..n]);
                    }
                    if packet.ends_with(b"\r\n\r\npayload") {
                        seen.fetch_add(1, Ordering::SeqCst);
                    }
                    // For zero, disconnect only after the POST body arrived.
                    if code != 0 {
                        let reply = format!(
                            "HTTP/1.1 {code} Rejected\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        );
                        let _ = socket.write_all(reply.as_bytes()).await;
                    }
                }
            });
            paths.models("p", &format!("{base}/v1/models").parse().unwrap());
            let request = client
                .post(format!("{base}/chat/completions"))
                .body("payload")
                .timeout(Duration::from_secs(2));
            let result = paths.send("p", &client, request, true).await;
            if code == 0 {
                assert!(result.is_err());
            } else {
                assert_eq!(result.unwrap().status().as_u16(), code);
            }
            server.abort();
            assert_eq!(count.load(Ordering::SeqCst), 1, "status {code}");
        }
    }
}
