//! Hub endpoints for paired devices (bearer device tokens). Uploads stream to disk, are
//! hash-checked and land in this install's catalogue as backups owned by that device.

use axum::body::Body;
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use bonfire_core::hub::UploadMeta;
use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;

use crate::AppState;
use crate::auth::{self, DeviceAuth};
use crate::error::{ApiError, ApiResult};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/hub/pair", post(pair))
        .route("/hub/whoami", get(whoami))
        .route("/hub/backups", get(list).post(upload))
        .route("/hub/backups/{id}/file", get(file))
        .route("/hub/latest", get(latest))
        .route("/hub/commands", get(commands))
        .route("/hub/commands/{id}", post(command_status))
}

#[derive(Deserialize)]
struct PairReq {
    code: String,
    device_id: String,
    device_name: String,
    #[serde(default)]
    platform: String,
}

async fn pair(State(st): State<AppState>, req: Request) -> ApiResult<Json<Value>> {
    let (parts, body) = req.into_parts();
    let ip = auth::peer_ip(&parts);
    st.auth.check_rate(ip)?;
    if !st.engine.config().server.hub_enabled {
        return Err(ApiError::forbidden("this Bonfire is not accepting devices (hub mode is off)"));
    }
    let bytes = axum::body::to_bytes(body, 64 * 1024).await.map_err(|e| ApiError::bad_request(e.to_string()))?;
    let r: PairReq = serde_json::from_slice(&bytes).map_err(|e| ApiError::bad_request(e.to_string()))?;
    let id = r.device_id.trim();
    if id.is_empty()
        || id.len() > 64
        || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        || id == st.engine.device_id
    {
        return Err(ApiError::bad_request("invalid device id"));
    }
    let Some(user_id) = st.engine.db.take_pairing_code(r.code.trim().to_uppercase().as_str())? else {
        st.auth.record_failure(ip);
        return Err(ApiError::unauthorized("the pairing code is wrong or expired"));
    };
    // A device already paired to another user keeps its owner (codes can't steal devices).
    if let Some(owner) = st.engine.db.device_user(id)?
        && owner != user_id
    {
        return Err(ApiError::new(StatusCode::CONFLICT, "this device is paired with another user on this hub"));
    }
    st.engine.db.upsert_device(id, r.device_name.trim(), r.platform.trim(), false, user_id)?;
    let (token, prefix) = auth::new_token();
    st.engine.db.create_token(
        user_id,
        &format!("device: {}", r.device_name.trim()),
        &prefix,
        &auth::sha256_hex(&token),
        Some(id),
    )?;
    st.engine.log(
        "success",
        "hub",
        None,
        &format!("Paired device \"{}\"", r.device_name.trim()),
        json!({"device": id, "user": user_id}),
    );
    let user = st.engine.db.user(user_id)?;
    Ok(Json(json!({
        "token": token,
        "hub_device_id": st.engine.device_id,
        "hub_name": st.engine.config().general.device_name,
        "user": user.display_name,
    })))
}

async fn whoami(State(st): State<AppState>, d: DeviceAuth) -> Json<Value> {
    Json(json!({
        "device_id": d.device_id,
        "user": st.engine.db.user(d.user_id).map(|u| u.display_name).unwrap_or_default(),
        "usage": st.engine.db.user_usage(d.user_id).map(|(used, quota)| json!({"used": used, "quota": quota})).ok(),
        "hub_name": st.engine.config().general.device_name,
        "version": bonfire_core::VERSION,
        "e2e_salt": st.engine.db.e2e_salt(d.user_id).unwrap_or_default(),
    }))
}

#[derive(Deserialize)]
struct LatestQ {
    game_key: Option<String>,
}

/// The newest backup of each of the user's games from any device but the asking one.
async fn latest(State(st): State<AppState>, d: DeviceAuth, Query(q): Query<LatestQ>) -> ApiResult<Json<Value>> {
    let e = st.engine.clone();
    let (user, device) = (d.user_id, d.device_id.clone());
    let key = q.game_key.clone();
    let mut all =
        tokio::task::spawn_blocking(move || e.db.latest_from_other_devices_for(user, &device, key.as_deref()))
            .await
            .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))??;
    for r in &mut all {
        r.source = "hub".into();
    }
    let _ = st.engine.db.upsert_device_seen(&d.device_id);
    Ok(Json(json!(all)))
}

/// Requests from the web UI for this device.
async fn commands(State(st): State<AppState>, d: DeviceAuth) -> ApiResult<Json<Value>> {
    Ok(Json(json!(st.engine.db.pending_commands(&d.device_id)?)))
}

#[derive(Deserialize)]
struct CommandStatus {
    status: String,
    #[serde(default)]
    message: String,
}

async fn command_status(
    State(st): State<AppState>,
    d: DeviceAuth,
    Path(id): Path<i64>,
    Json(r): Json<CommandStatus>,
) -> ApiResult<Json<Value>> {
    let c = st.engine.db.command(id)?;
    if c.device_id != d.device_id {
        return Err(ApiError::new(StatusCode::NOT_FOUND, format!("not found: command {id}")));
    }
    if !["running", "done", "failed"].contains(&r.status.as_str()) {
        return Err(ApiError::bad_request("status must be running, done or failed"));
    }
    let msg: String = r.message.chars().take(500).collect();
    st.engine.db.set_command_status(id, &r.status, &msg)?;
    if r.status != "running" {
        st.engine.log(
            if r.status == "done" { "success" } else { "warning" },
            "restore",
            None,
            &format!(
                "{} {} restoring {}{}",
                c.device_name,
                if r.status == "done" { "finished" } else { "failed" },
                c.game_title,
                if msg.is_empty() { String::new() } else { format!(": {msg}") }
            ),
            json!({"command": id, "user": c.user_id}),
        );
    }
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct ListQ {
    game_key: Option<String>,
}

async fn list(State(st): State<AppState>, d: DeviceAuth, Query(q): Query<ListQ>) -> ApiResult<Json<Value>> {
    let e = &st.engine;
    let game_id = match &q.game_key {
        Some(k) => match e.db.game_id_by_key(d.user_id, k)? {
            Some(id) => Some(id),
            None => return Ok(Json(json!([]))),
        },
        None => None,
    };
    let rows: Vec<Value> =
        e.db.backups(Some(d.user_id), game_id, 500)?
            .into_iter()
            .map(|b| {
                json!({
                    "id": b.id, "game_key": b.game_key, "title": b.game_title, "device_id": b.device_id,
                    "device_name": b.device_name, "created_at": b.created_at, "size": b.size,
                    "file_count": b.file_count, "trigger": b.trigger, "status": b.status,
                })
            })
            .collect();
    Ok(Json(json!(rows)))
}

fn meta_header(h: &HeaderMap) -> Result<UploadMeta, ApiError> {
    let raw = h
        .get("x-bonfire-meta")
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| ApiError::bad_request("missing x-bonfire-meta"))?;
    let m: UploadMeta = serde_json::from_str(raw).map_err(|e| ApiError::bad_request(format!("x-bonfire-meta: {e}")))?;
    if m.game_key.is_empty() || m.game_key.len() > 300 {
        return Err(ApiError::bad_request("invalid game key"));
    }
    Ok(m)
}

async fn upload(State(st): State<AppState>, d: DeviceAuth, req: Request) -> ApiResult<(StatusCode, Json<Value>)> {
    let (parts, body) = req.into_parts();
    let meta = meta_header(&parts.headers)?;
    // Quotas: refuse before receiving the bytes when the user is already over.
    let (used, quota) = st.engine.db.user_usage(d.user_id)?;
    if quota > 0 && used >= quota {
        return Err(ApiError::new(StatusCode::INSUFFICIENT_STORAGE, "storage quota reached on the hub"));
    }
    let dir = st
        .engine
        .paths
        .data_dir
        .join("hub")
        .join(&d.device_id)
        .join(bonfire_core::util::slug(&meta.game_key.replace(':', "-")));
    tokio::fs::create_dir_all(&dir).await?;
    let unique = &uuid::Uuid::new_v4().simple().to_string()[..6];
    let path = dir.join(format!("{}-{unique}.bfr", bonfire_core::util::stamp()));
    let tmp = path.with_extension("bfr.part");
    let mut f = tokio::fs::File::create(&tmp).await?;
    let mut stream = body.into_data_stream();
    let mut total: u64 = 0;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| ApiError::bad_request(format!("upload interrupted: {e}")))?;
        total += chunk.len() as u64;
        if total > 64 * 1024 * 1024 * 1024 {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(ApiError::new(StatusCode::PAYLOAD_TOO_LARGE, "archive too large"));
        }
        f.write_all(&chunk).await?;
    }
    f.flush().await?;
    drop(f);
    tokio::fs::rename(&tmp, &path).await?;
    let e = st.engine.clone();
    let device = d.device_id.clone();
    let (p2, m2) = (path.clone(), meta.clone());
    let user = d.user_id;
    let id = tokio::task::spawn_blocking(move || bonfire_core::hub::ingest(&e, user, &p2, &m2, &device, "device"))
        .await
        .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))??;
    st.engine.log(
        "success",
        "hub",
        st.engine.db.game_id_by_key(d.user_id, &meta.game_key)?,
        &format!("Received a backup of {} from a device", meta.title),
        json!({"device": d.device_id, "backup_id": id}),
    );
    Ok((StatusCode::CREATED, Json(json!({"id": id}))))
}

async fn file(State(st): State<AppState>, d: DeviceAuth, Path(id): Path<i64>) -> ApiResult<Response> {
    let b = st.engine.db.backup(id)?;
    if b.user_id != d.user_id {
        return Err(ApiError::new(StatusCode::NOT_FOUND, format!("not found: backup {id}")));
    }
    let f = tokio::fs::File::open(&b.path)
        .await
        .map_err(|_| ApiError::new(StatusCode::NOT_FOUND, "archive missing on the hub"))?;
    let len = f.metadata().await?.len();
    let launcher = st.engine.db.game(b.game_id, &st.engine.device_id).map(|g| g.launcher).unwrap_or_default();
    let meta = UploadMeta::of(&b, &launcher);
    Ok((
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_string()),
            (header::CONTENT_LENGTH, len.to_string()),
            (header::HeaderName::from_static("x-bonfire-meta"), serde_json::to_string(&meta).unwrap_or_default()),
            (header::HeaderName::from_static("x-bonfire-device"), b.device_id.clone()),
            (header::HeaderName::from_static("x-bonfire-device-name"), header_safe(&b.device_name)),
        ],
        Body::from_stream(tokio_util::io::ReaderStream::new(f)),
    )
        .into_response())
}

/// Header values must be visible ASCII.
fn header_safe(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_graphic() || c == ' ' { c } else { '?' }).collect()
}
