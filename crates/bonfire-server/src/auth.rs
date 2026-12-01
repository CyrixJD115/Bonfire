//! Authentication and request hardening (ADR-007).
//!
//! * Every request acts as a **user** (multi-user hub: one Bonfire for a household, each person
//!   with their own games, devices, backups and quota). Roles: `admin` (manages the machine,
//!   settings and users) and `member` (their own library only).
//! * Requests from this machine are trusted as the owner (the first admin) unless
//!   `server.require_auth_local` — but only when the `Host` header is a loopback name (DNS
//!   rebinding) and no proxy header is present (a reverse proxy on the same host).
//! * Everyone else needs a session (login) or an API token.
//! * Device tokens (issued at hub pairing) only reach the hub endpoints, as their user.
//! * Mutating requests need the `x-bonfire` header (cross-site forms cannot send it: CSRF).
//! * The first admin account can be created remotely only with the one-time setup code
//!   printed at startup.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use axum::extract::{ConnectInfo, FromRef, FromRequestParts};
use axum::http::request::Parts;
use axum::http::{HeaderMap, Method};
use bonfire_core::Bonfire;
use sha2::{Digest, Sha256};

use crate::AppState;
use crate::error::ApiError;

pub const SESSION_COOKIE: &str = "bonfire_session";
pub const SESSION_DAYS: i64 = 30;

pub struct AuthState {
    setup_code: Mutex<Option<String>>,
    failures: Mutex<HashMap<IpAddr, (u32, Instant)>>,
}

impl AuthState {
    pub fn new(engine: &Bonfire) -> AuthState {
        let code = (!engine.db.admin_has_password().unwrap_or(true))
            .then(|| uuid::Uuid::new_v4().simple().to_string()[..8].to_uppercase());
        AuthState { setup_code: Mutex::new(code), failures: Mutex::new(HashMap::new()) }
    }

    pub fn setup_code(&self) -> Option<String> {
        self.setup_code.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    pub fn clear_setup_code(&self) {
        *self.setup_code.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }

    /// Refuse when an address failed to log in 8 times in 10 minutes.
    pub fn check_rate(&self, ip: IpAddr) -> Result<(), ApiError> {
        let f = self.failures.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((n, t)) = f.get(&ip)
            && *n >= 8
            && t.elapsed() < Duration::from_secs(600)
        {
            return Err(ApiError::new(axum::http::StatusCode::TOO_MANY_REQUESTS, "too many attempts; try again later"));
        }
        Ok(())
    }

    pub fn record_failure(&self, ip: IpAddr) {
        let mut f = self.failures.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let e = f.entry(ip).or_insert((0, Instant::now()));
        if e.1.elapsed() > Duration::from_secs(600) {
            *e = (0, Instant::now());
        }
        e.0 += 1;
    }

    pub fn clear_failures(&self, ip: IpAddr) {
        self.failures.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&ip);
    }
}

pub fn hash_password(pw: &str) -> Result<String, ApiError> {
    argon2::Argon2::default()
        .hash_password(pw.as_bytes())
        .map(|h| h.to_string())
        .map_err(|e| ApiError::new(axum::http::StatusCode::INTERNAL_SERVER_ERROR, format!("hashing failed: {e}")))
}

pub fn verify_password(pw: &str, hash: &str) -> bool {
    argon2::Argon2::default().verify_password(pw.as_bytes(), hash).is_ok()
}

pub fn sha256_hex(s: &str) -> String {
    hex::encode(Sha256::digest(s.as_bytes()))
}

/// A new random token (`bft_…`) and its prefix.
pub fn new_token() -> (String, String) {
    let raw = format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple());
    let token = format!("bft_{raw}");
    let prefix = token[..12].to_string();
    (token, prefix)
}

fn cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    headers.get_all(axum::http::header::COOKIE).iter().filter_map(|v| v.to_str().ok()).find_map(|c| {
        c.split(';').find_map(|kv| {
            let (k, v) = kv.trim().split_once('=')?;
            (k == name).then(|| v.to_string())
        })
    })
}

fn bearer(headers: &HeaderMap) -> Option<String> {
    headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(|t| t.trim().to_string())
}

/// The request comes from this machine, to a loopback host name, not through a proxy.
pub fn is_local(parts: &Parts) -> bool {
    let peer_local = parts.extensions.get::<ConnectInfo<SocketAddr>>().is_some_and(|ci| ci.0.ip().is_loopback());
    if !peer_local {
        return false;
    }
    let h = &parts.headers;
    if h.contains_key("x-forwarded-for") || h.contains_key("forwarded") || h.contains_key("x-real-ip") {
        return false;
    }
    // Exactly one Host header, naming this machine.
    if h.get_all(axum::http::header::HOST).iter().count() > 1 {
        return false;
    }
    let host = h.get(axum::http::header::HOST).and_then(|v| v.to_str().ok()).unwrap_or("");
    let name =
        host.rsplit_once(':').map_or(host, |(n, port)| if port.chars().all(|c| c.is_ascii_digit()) { n } else { host });
    matches!(name, "localhost" | "127.0.0.1" | "[::1]" | "tauri.localhost" | "")
}

pub fn peer_ip(parts: &Parts) -> IpAddr {
    parts.extensions.get::<ConnectInfo<SocketAddr>>().map_or(IpAddr::from([0, 0, 0, 0]), |ci| ci.0.ip())
}

/// Mutating requests must carry `x-bonfire` (or a bearer token).
fn check_csrf(parts: &Parts) -> Result<(), ApiError> {
    if matches!(parts.method, Method::GET | Method::HEAD | Method::OPTIONS) {
        return Ok(());
    }
    if parts.headers.contains_key("x-bonfire") || bearer(&parts.headers).is_some() {
        return Ok(());
    }
    Err(ApiError::forbidden("missing x-bonfire header"))
}

/// The signed-in user: this machine (as the owner), a session, or an API token.
#[derive(Debug, Clone, Copy)]
pub struct Me {
    pub id: i64,
    pub admin: bool,
    /// `local`, `session` or `token`.
    pub via: &'static str,
}

impl Me {
    /// May this user see or change something owned by `user_id`?
    pub fn can(&self, user_id: i64) -> bool {
        self.admin || self.id == user_id
    }

    /// Only the owner may act on this machine's files (restore into, browse, add folders).
    pub fn require_admin(&self) -> Result<(), ApiError> {
        if self.admin { Ok(()) } else { Err(ApiError::forbidden("only an admin can do this")) }
    }
}

/// Resolve the caller, or `None`.
pub fn identify(parts: &Parts, state: &AppState) -> Result<Option<Me>, ApiError> {
    let e = &state.engine;
    if is_local(parts) && !e.config().server.require_auth_local {
        return Ok(Some(Me { id: e.owner, admin: true, via: "local" }));
    }
    if let Some(sid) = cookie(&parts.headers, SESSION_COOKIE)
        && let Some((id, role)) = e.db.session_user(&sid)?
    {
        return Ok(Some(Me { id, admin: role == "admin", via: "session" }));
    }
    if let Some(tok) = bearer(&parts.headers)
        && let Some((_, device, id, role)) = e.db.token_by_hash(&sha256_hex(&tok))?
        && device.is_none()
    {
        return Ok(Some(Me { id, admin: role == "admin", via: "token" }));
    }
    Ok(None)
}

impl<S> FromRequestParts<S> for Me
where
    AppState: FromRef<S>,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let state = AppState::from_ref(state);
        check_csrf(parts)?;
        identify(parts, &state)?.ok_or_else(|| ApiError::unauthorized("login required"))
    }
}

/// An admin (machine settings, scans, users).
pub struct Admin(pub Me);

impl<S> FromRequestParts<S> for Admin
where
    AppState: FromRef<S>,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let me = Me::from_request_parts(parts, state).await?;
        me.require_admin()?;
        Ok(Admin(me))
    }
}

/// A paired device (bearer device token) and the user it belongs to.
pub struct DeviceAuth {
    pub device_id: String,
    pub user_id: i64,
}

impl<S> FromRequestParts<S> for DeviceAuth
where
    AppState: FromRef<S>,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let state = AppState::from_ref(state);
        if !state.engine.config().server.hub_enabled {
            return Err(ApiError::forbidden("this Bonfire is not accepting devices (hub mode is off)"));
        }
        let tok = bearer(&parts.headers).ok_or_else(|| ApiError::unauthorized("device token required"))?;
        match state.engine.db.token_by_hash(&sha256_hex(&tok))? {
            Some((_, Some(device_id), user_id, _)) => Ok(DeviceAuth { device_id, user_id }),
            _ => Err(ApiError::unauthorized("unknown or revoked device token")),
        }
    }
}

pub fn session_cookie_from(parts: &Parts) -> Option<String> {
    cookie(&parts.headers, SESSION_COOKIE)
}

pub fn https(parts: &Parts) -> bool {
    parts.headers.get("x-forwarded-proto").and_then(|v| v.to_str().ok()) == Some("https")
}
