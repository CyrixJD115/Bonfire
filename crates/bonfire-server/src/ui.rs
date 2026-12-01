//! The Svelte UI, embedded into the binary (`ui/build`), with SPA fallback.

use axum::http::{StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use rust_embed::Embed;

#[derive(Embed)]
#[folder = "$CARGO_MANIFEST_DIR/../../ui/build"]
#[allow_missing = true]
struct Assets;

pub async fn serve(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    if path.starts_with("api/") {
        return (StatusCode::NOT_FOUND, axum::Json(serde_json::json!({"error": "no such endpoint"}))).into_response();
    }
    let candidates = [path.to_string(), format!("{path}.html"), format!("{}/index.html", path.trim_end_matches('/'))];
    for c in candidates.iter().filter(|c| !c.is_empty()) {
        if let Some(file) = Assets::get(c) {
            return asset(c, file);
        }
    }
    match Assets::get("index.html") {
        Some(file) => asset("index.html", file),
        None => (StatusCode::NOT_FOUND, "UI not built").into_response(),
    }
}

fn asset(path: &str, file: rust_embed::EmbeddedFile) -> Response {
    let cache = if path.contains("/immutable/") { "public, max-age=31536000, immutable" } else { "no-cache" };
    (
        [(header::CONTENT_TYPE, file.metadata.mimetype().to_string()), (header::CACHE_CONTROL, cache.to_string())],
        file.data,
    )
        .into_response()
}
