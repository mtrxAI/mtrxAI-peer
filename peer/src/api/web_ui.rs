//! Serves the dashboard.
//!
//! The Angular app (source in `ui/web`, build output committed in `ui/v3`) is served at `/`, with
//! its files under `/ui/`. The previous single-file dashboard stays reachable at `/classic` while
//! the new one is validated.

use axum::extract::Path;
use axum::http::{header, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use include_dir::{include_dir, Dir};

static WEB_UI: Dir<'static> = include_dir!("$CARGO_MANIFEST_DIR/ui/v3");
const CLASSIC_HTML: &str = include_str!("../../ui/v2/index.html");

pub async fn index_page() -> Response {
    match WEB_UI.get_file("index.html") {
        // index.html names the hashed bundles, so it must never be cached.
        Some(f) => ([(header::CACHE_CONTROL, "no-cache")], Html(f.contents())).into_response(),
        None => Html(CLASSIC_HTML).into_response(),
    }
}

pub async fn classic_page() -> Html<&'static str> {
    Html(CLASSIC_HTML)
}

pub async fn asset(Path(path): Path<String>) -> Response {
    let path = path.trim_start_matches('/');
    let Some(file) = WEB_UI.get_file(path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let ext = path.rsplit('.').next().unwrap_or_default();
    // Bundles carry a content hash in their name (main-XXXX.js), so they can be cached for good.
    let cache = if path.contains('-') && matches!(ext, "js" | "css" | "woff" | "woff2") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    (
        [
            (header::CONTENT_TYPE, content_type(ext)),
            (header::CACHE_CONTROL, cache),
        ],
        file.contents(),
    )
        .into_response()
}

fn content_type(ext: &str) -> &'static str {
    match ext {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundle_is_embedded() {
        let index = WEB_UI
            .get_file("index.html")
            .expect("ui/v3/index.html is built and committed");
        let html = index.contents_utf8().unwrap();
        assert!(
            html.contains("<base href=\"/ui/\">"),
            "Angular baseHref must stay /ui/"
        );
        assert!(html.contains("<app-root>"));
    }
}
