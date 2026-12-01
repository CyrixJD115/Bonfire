//! Bonfire's HTTP server: the `/api/v1` REST API, a live WebSocket, hub endpoints for other
//! devices, and the embedded Svelte UI. Used by `bonfire serve`, the desktop app and Docker.

mod api;
mod api_v3;
mod auth;
pub mod error;
mod hub;
mod ui;

use std::net::SocketAddr;
use std::sync::Arc;

use axum::Router;
use bonfire_core::Bonfire;

pub use auth::{AuthState, hash_password, new_token, sha256_hex};

/// Shared state of the HTTP layer.
#[derive(Clone)]
pub struct AppState {
    pub engine: Arc<Bonfire>,
    pub auth: Arc<AuthState>,
}

/// Build the router (API + WebSocket + hub + UI).
pub fn router(state: AppState) -> Router {
    Router::new()
        .nest("/api/v1", api::routes().merge(api_v3::routes()).merge(hub::routes()))
        .fallback(ui::serve)
        .layer(tower_http::compression::CompressionLayer::new())
        .layer(tower_http::set_header::SetResponseHeaderLayer::if_not_present(
            axum::http::header::X_CONTENT_TYPE_OPTIONS,
            axum::http::HeaderValue::from_static("nosniff"),
        ))
        .layer(tower_http::set_header::SetResponseHeaderLayer::if_not_present(
            axum::http::header::REFERRER_POLICY,
            axum::http::HeaderValue::from_static("same-origin"),
        ))
        .with_state(state)
}

/// Bind and serve until the task is dropped. Returns the bound address (port 0 picks one).
pub async fn bind(
    engine: Arc<Bonfire>,
    addr: SocketAddr,
) -> std::io::Result<(SocketAddr, tokio::task::JoinHandle<()>)> {
    let auth = Arc::new(AuthState::new(&engine));
    // Only a server reachable from the network can be claimed remotely.
    if let Some(code) = auth.setup_code().filter(|_| !addr.ip().is_loopback()) {
        tracing::warn!(
            "No admin account yet. Open the web UI from this machine, or use setup code {code} to finish setup remotely."
        );
        println!("Bonfire setup code (for remote first-run setup): {code}");
    }
    let app = router(AppState { engine, auth }).into_make_service_with_connect_info::<SocketAddr>();
    let listener = tokio::net::TcpListener::bind(addr).await?;
    let local = listener.local_addr()?;
    let handle = tokio::spawn(async move {
        if let Err(e) = axum::serve(listener, app).await {
            tracing::error!("server stopped: {e}");
        }
    });
    Ok((local, handle))
}
