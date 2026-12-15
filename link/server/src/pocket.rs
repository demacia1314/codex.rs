use axum::{
    extract::Path,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};

// Watch tokens are random u64 values, outside JavaScript's safe integer range.
pub fn cursor(value: &serde_json::Value) -> Option<u64> {
    value.as_u64().or_else(|| value.as_str()?.parse().ok())
}
pub async fn index() -> Response {
    asset(Path("index.html".into())).await
}
pub async fn asset(Path(name): Path<String>) -> Response {
    macro_rules! file {
        ($f:literal, $mime:literal) => {
            ($mime, &include_bytes!(concat!("../../pocket/", $f))[..])
        };
    }
    let (mime, bytes) = match name.as_str() {
        "index.html" => file!("index.html", "text/html; charset=utf-8"),
        "theme.js" => file!("theme.js", "text/javascript; charset=utf-8"),
        "home.js" => file!("home.js", "text/javascript; charset=utf-8"),
        "app.js" => file!("app.js", "text/javascript; charset=utf-8"),
        "app.css" => file!("app.css", "text/css; charset=utf-8"),
        "pixels.svg" => file!("pixels.svg", "image/svg+xml"),
        "typeface.js" => file!("typeface.js", "text/javascript; charset=utf-8"),
        "font.js" => file!("font.js", "text/javascript; charset=utf-8"),
        "voice.js" => file!("voice.js", "text/javascript; charset=utf-8"),
        "sw.js" => file!("sw.js", "text/javascript; charset=utf-8"),
        "manifest.webmanifest" => file!("manifest.webmanifest", "application/manifest+json"),
        "touch.png" => file!("touch.png", "image/png"),
        "icon.png" => file!("icon.png", "image/png"),
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    ([(header::CONTENT_TYPE,mime), (header::X_CONTENT_TYPE_OPTIONS,"nosniff"),
      (header::REFERRER_POLICY,"no-referrer"),
      (header::CONTENT_SECURITY_POLICY,"default-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'; img-src 'self' blob:; media-src 'self' blob:; style-src 'self' 'unsafe-inline'")],bytes).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn shell_is_explicit_and_watch_token_is_lossless() {
        assert_eq!(
            cursor(&serde_json::json!("18446744073709551615")),
            Some(u64::MAX)
        );
        assert_eq!(cursor(&serde_json::json!(u64::MAX)), Some(u64::MAX));
        assert_eq!(
            asset(Path("../admin".into())).await.status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(index().await.status(), StatusCode::OK);
    }
}
