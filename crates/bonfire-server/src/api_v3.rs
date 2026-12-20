//! `/api/v1` handlers of the third round: checkpoints, sync between devices, reminders,
//! new-game prompts, moving backups, the artwork picker, "restore to my device",
//! end-to-end encryption and hub-to-hub replication (peers).

use axum::body::Body;
use axum::extract::{Path, Query, Request, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post};
use axum::{Json, Router};
use bonfire_core::hub::UploadMeta;
use bonfire_core::store::GamePatch;
use bonfire_core::sync::Resolution;
use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;

use crate::AppState;
use crate::api::{own_backup, own_game};
use crate::auth::{Admin, Me};
use crate::error::{ApiError, ApiResult};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/checkpoint", post(checkpoint_running))
        .route("/games/{id}/checkpoint", post(checkpoint))
        .route("/games/{id}/sync", post(resolve))
        .route("/games/{id}/snooze", post(snooze))
        .route("/games/{id}/art-candidates", get(art_candidates))
        .route("/sync", get(sync_issues))
        .route("/sync/check", post(sync_check))
        .route("/reminders", get(reminders))
        .route("/new-games", get(new_games).post(answer_new_games))
        .route("/storage/move", post(move_backups))
        .route("/art/search", get(art_search))
        .route("/backups/{id}/push-restore", post(push_restore))
        .route("/commands", get(commands))
        .route("/commands/{id}", delete(cancel_command))
        .route("/hub/e2e", post(set_e2e))
        .route("/peers", get(peers).post(create_peer))
        .route("/peers/{id}", patch(update_peer).delete(delete_peer))
        .route("/peers/{id}/sync", post(sync_peer))
        .route("/peer/index", get(peer_index))
        .route("/peer/backups", post(peer_receive))
        .route("/peer/backups/{id}/file", get(peer_file))
}

/// Writes on this machine: only the owner's own (local) games.
fn local_game(st: &AppState, me: &Me, id: i64) -> ApiResult<bonfire_core::Game> {
    let g = own_game(st, me, id)?;
    if !me.admin || g.user_id != st.engine.owner {
        return Err(ApiError::forbidden("only the owner of this machine can do this for its games"));
    }
    Ok(g)
}

// ---- checkpoints ---------------------------------------------------------------------

#[derive(Deserialize, Default)]
struct NoteReq {
    #[serde(default)]
    note: String,
    #[serde(default)]
    game_id: Option<i64>,
}

async fn checkpoint(
    State(st): State<AppState>,
    me: Me,
    Path(id): Path<i64>,
    body: Option<Json<NoteReq>>,
) -> ApiResult<Json<Value>> {
    local_game(&st, &me, id)?;
    let note = body.map(|b| b.0.note).unwrap_or_default();
    Ok(Json(json!(st.engine.checkpoint(Some(id), &note).await?)))
}

/// The game that is running now (the tray, a hotkey, `bonfire checkpoint`).
async fn checkpoint_running(
    State(st): State<AppState>,
    _a: Admin,
    body: Option<Json<NoteReq>>,
) -> ApiResult<Json<Value>> {
    let r = body.map(|b| b.0).unwrap_or_default();
    Ok(Json(json!(st.engine.checkpoint(r.game_id, &r.note).await?)))
}

// ---- sync between devices -----------------------------------------------------------

async fn sync_issues(State(st): State<AppState>, me: Me) -> ApiResult<Json<Value>> {
    Ok(Json(json!({
        "active": bonfire_core::sync::active(&st.engine),
        "issues": bonfire_core::sync::issues(&st.engine, me.id)?,
    })))
}

async fn sync_check(State(st): State<AppState>, _a: Admin) -> ApiResult<Json<Value>> {
    let (newer, conflicts) = bonfire_core::sync::check(&st.engine).await?;
    Ok(Json(json!({"remote_newer": newer, "conflicts": conflicts})))
}

#[derive(Deserialize)]
struct ResolveReq {
    action: Resolution,
}

async fn resolve(
    State(st): State<AppState>,
    me: Me,
    Path(id): Path<i64>,
    Json(r): Json<ResolveReq>,
) -> ApiResult<Json<Value>> {
    local_game(&st, &me, id)?;
    Ok(Json(bonfire_core::sync::resolve(&st.engine, id, r.action).await?))
}

// ---- reminders and new games ------------------------------------------------------------

async fn reminders(State(st): State<AppState>, me: Me) -> ApiResult<Json<Value>> {
    Ok(Json(json!(st.engine.reminders(me.id)?)))
}

#[derive(Deserialize)]
struct SnoozeReq {
    hours: u64,
}

async fn snooze(
    State(st): State<AppState>,
    me: Me,
    Path(id): Path<i64>,
    Json(r): Json<SnoozeReq>,
) -> ApiResult<Json<Value>> {
    own_game(&st, &me, id)?;
    st.engine.snooze(id, r.hours)?;
    Ok(Json(json!({"ok": true})))
}

async fn new_games(State(st): State<AppState>, _a: Admin) -> ApiResult<Json<Value>> {
    Ok(Json(json!(st.engine.new_games()?)))
}

#[derive(Deserialize)]
struct NewGamesAnswer {
    #[serde(default)]
    track: Vec<i64>,
    #[serde(default)]
    ignore: Vec<i64>,
}

/// Track some of the games a scan found, stop tracking others; the prompt is answered.
async fn answer_new_games(
    State(st): State<AppState>,
    a: Admin,
    Json(r): Json<NewGamesAnswer>,
) -> ApiResult<Json<Value>> {
    for (ids, tracked) in [(&r.track, true), (&r.ignore, false)] {
        for id in ids {
            local_game(&st, &a.0, *id)?;
            st.engine.patch_game(*id, &GamePatch { tracked: Some(tracked), ..GamePatch::default() })?;
        }
    }
    st.engine.ack_new_games()?;
    st.engine.emit(bonfire_core::events::Live::Library);
    Ok(Json(json!({"ok": true})))
}

// ---- moving the backup folder --------------------------------------------------------

#[derive(Deserialize)]
struct MoveReq {
    dir: String,
}

async fn move_backups(
    State(st): State<AppState>,
    _a: Admin,
    Json(r): Json<MoveReq>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let to = bonfire_core::util::expand_tilde(std::path::Path::new(r.dir.trim()));
    if !to.is_absolute() {
        return Err(ApiError::bad_request("the new folder must be an absolute path"));
    }
    if st.engine.status().moving.is_some() {
        return Err(ApiError::new(StatusCode::CONFLICT, "backups are already being moved"));
    }
    let e = st.engine.clone();
    tokio::spawn(async move {
        if let Err(err) = e.move_backups(&r.dir).await {
            e.log("error", "system", None, &format!("Moving the backups failed: {err}"), json!({}));
        }
    });
    Ok((StatusCode::ACCEPTED, Json(json!({"started": true}))))
}

// ---- artwork picker ---------------------------------------------------------------------

#[derive(Deserialize)]
struct CandQ {
    kind: String,
    sgdb_id: Option<i64>,
}

async fn art_candidates(
    State(st): State<AppState>,
    me: Me,
    Path(id): Path<i64>,
    Query(q): Query<CandQ>,
) -> ApiResult<Json<Value>> {
    own_game(&st, &me, id)?;
    Ok(Json(json!(bonfire_core::art::candidates(&st.engine, id, &q.kind, q.sgdb_id).await?)))
}

#[derive(Deserialize)]
struct SearchQ {
    q: String,
}

async fn art_search(State(st): State<AppState>, _me: Me, Query(q): Query<SearchQ>) -> ApiResult<Json<Value>> {
    Ok(Json(json!(bonfire_core::art::search(&st.engine, &q.q).await?)))
}

#[derive(Deserialize)]
pub(crate) struct UrlReq {
    url: String,
}

/// `POST /games/{id}/art/{kind}` `{url}`: use an image from the picker.
pub(crate) async fn art_choose(
    State(st): State<AppState>,
    me: Me,
    Path((id, kind)): Path<(i64, String)>,
    Json(r): Json<UrlReq>,
) -> ApiResult<Json<Value>> {
    own_game(&st, &me, id)?;
    bonfire_core::art::choose(&st.engine, id, &kind, &r.url).await?;
    Ok(Json(json!({"ok": true})))
}

/// `PUT /games/{id}/art/{kind}` (image bytes): use your own image.
pub(crate) async fn art_upload(
    State(st): State<AppState>,
    me: Me,
    Path((id, kind)): Path<(i64, String)>,
    req: Request,
) -> ApiResult<Json<Value>> {
    own_game(&st, &me, id)?;
    let bytes = axum::body::to_bytes(req.into_body(), 10 * 1024 * 1024 + 1)
        .await
        .map_err(|_| ApiError::bad_request("the image is larger than 10 MiB"))?;
    bonfire_core::art::upload(&st.engine, id, &kind, &bytes)?;
    Ok(Json(json!({"ok": true})))
}

// ---- restore to my device --------------------------------------------------------------

#[derive(Deserialize)]
struct PushReq {
    device_id: String,
}

async fn push_restore(
    State(st): State<AppState>,
    me: Me,
    Path(id): Path<i64>,
    Json(r): Json<PushReq>,
) -> ApiResult<Json<Value>> {
    let e = &st.engine;
    let b = own_backup(&st, &me, id)?;
    // This machine itself: restore right away (its owner only).
    if r.device_id == e.device_id {
        if !me.admin || b.user_id != e.owner {
            return Err(ApiError::forbidden("only the owner of this machine can restore onto it"));
        }
        let out = e
            .restore(id, bonfire_core::engine::RestoreOptions { safety_backup: Some(true), ..Default::default() })
            .await?;
        return Ok(Json(json!({"restored": out})));
    }
    let owner =
        e.db.device_user(&r.device_id)?.ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "no such device"))?;
    if owner != b.user_id {
        return Err(ApiError::forbidden("that device belongs to someone else"));
    }
    if !e.config().server.hub_enabled {
        return Err(ApiError::bad_request("devices pick up requests only from a hub (turn on hub mode)"));
    }
    let cid = e.db.create_command(&r.device_id, b.user_id, "restore", id)?;
    e.log(
        "info",
        "restore",
        Some(b.game_id),
        &format!(
            "Asked a device to restore {} from backup #{} (it does so within a minute when online)",
            b.game_title, b.generation
        ),
        json!({"command": cid, "device": r.device_id}),
    );
    Ok(Json(json!(e.db.command(cid)?)))
}

async fn commands(State(st): State<AppState>, me: Me) -> ApiResult<Json<Value>> {
    Ok(Json(json!(st.engine.db.commands(if me.admin { None } else { Some(me.id) }, 100)?)))
}

async fn cancel_command(State(st): State<AppState>, me: Me, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let c = st.engine.db.command(id)?;
    if !me.can(c.user_id) {
        return Err(ApiError::new(StatusCode::NOT_FOUND, format!("not found: command {id}")));
    }
    if c.status != "pending" {
        return Err(ApiError::bad_request("only a request that has not started can be cancelled"));
    }
    st.engine.db.set_command_status(id, "cancelled", "")?;
    Ok(Json(json!({"ok": true})))
}

// ---- end-to-end encryption --------------------------------------------------------------

#[derive(Deserialize)]
struct E2eReq {
    #[serde(default)]
    passphrase: String,
}

async fn set_e2e(State(st): State<AppState>, _a: Admin, Json(r): Json<E2eReq>) -> ApiResult<Json<Value>> {
    bonfire_core::hub::set_passphrase(&st.engine, &r.passphrase).await?;
    Ok(Json(json!({"enabled": !st.engine.config().hub.e2e_key.is_empty()})))
}

// ---- replication peers --------------------------------------------------------------------

async fn peers(State(st): State<AppState>, _a: Admin) -> ApiResult<Json<Value>> {
    Ok(Json(json!(st.engine.db.peers()?)))
}

#[derive(Deserialize)]
struct PeerReq {
    name: String,
    url: String,
    #[serde(default)]
    token: Option<String>,
    #[serde(default = "push")]
    direction: String,
    #[serde(default = "sixty")]
    interval_minutes: i64,
    #[serde(default)]
    enabled: Option<bool>,
}

fn push() -> String {
    "push".into()
}
fn sixty() -> i64 {
    60
}

async fn create_peer(State(st): State<AppState>, _a: Admin, Json(r): Json<PeerReq>) -> ApiResult<Json<Value>> {
    let (name, url) = bonfire_core::replicate::validate(&r.name, &r.url, &r.direction)?;
    let token = r.token.unwrap_or_default();
    if token.trim().is_empty() {
        return Err(ApiError::bad_request("an admin API token from the other hub is required"));
    }
    let id = st.engine.db.create_peer(&name, &url, token.trim(), &r.direction, r.interval_minutes.max(0))?;
    Ok(Json(json!(st.engine.db.peer(id)?)))
}

async fn update_peer(
    State(st): State<AppState>,
    _a: Admin,
    Path(id): Path<i64>,
    Json(r): Json<PeerReq>,
) -> ApiResult<Json<Value>> {
    let mut p = st.engine.db.peer(id)?;
    let (name, url) = bonfire_core::replicate::validate(&r.name, &r.url, &r.direction)?;
    p.name = name;
    p.url = url;
    p.direction = r.direction;
    p.interval_minutes = r.interval_minutes.max(0);
    if let Some(t) = r.token.filter(|t| !t.trim().is_empty()) {
        p.token = t.trim().to_string();
    }
    if let Some(e) = r.enabled {
        p.enabled = e;
    }
    st.engine.db.update_peer(&p)?;
    Ok(Json(json!(st.engine.db.peer(id)?)))
}

async fn delete_peer(State(st): State<AppState>, _a: Admin, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    st.engine.db.delete_peer(id)?;
    Ok(Json(json!({"ok": true})))
}

async fn sync_peer(State(st): State<AppState>, _a: Admin, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let p = st.engine.db.peer(id)?;
    Ok(Json(bonfire_core::replicate::sync_peer(&st.engine, &p).await?))
}

// ---- this hub as a peer (another hub's admin token) ----------------------------------------

async fn peer_index(State(st): State<AppState>, _a: Admin) -> ApiResult<Json<Value>> {
    let e = st.engine.clone();
    let idx = tokio::task::spawn_blocking(move || bonfire_core::replicate::index(&e))
        .await
        .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))??;
    Ok(Json(json!(idx)))
}

async fn peer_receive(State(st): State<AppState>, _a: Admin, req: Request) -> ApiResult<(StatusCode, Json<Value>)> {
    let (parts, body) = req.into_parts();
    let meta: UploadMeta = parts
        .headers
        .get("x-bonfire-meta")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| serde_json::from_str(s).ok())
        .ok_or_else(|| ApiError::bad_request("missing x-bonfire-meta"))?;
    let device = parts
        .headers
        .get("x-bonfire-device")
        .and_then(|v| v.to_str().ok())
        .filter(|d| !d.is_empty() && d.len() <= 64 && d.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
        .ok_or_else(|| ApiError::bad_request("missing or invalid x-bonfire-device"))?
        .to_string();
    if meta.game_key.is_empty() || meta.game_key.len() > 300 || meta.username.len() > 100 {
        return Err(ApiError::bad_request("invalid metadata"));
    }
    let dir = st
        .engine
        .paths
        .data_dir
        .join("hub")
        .join(format!(
            "peer-{}",
            bonfire_core::util::slug(if meta.origin_hub.is_empty() { "unknown" } else { &meta.origin_hub })
        ))
        .join(bonfire_core::util::slug(&meta.game_key.replace(':', "-")));
    tokio::fs::create_dir_all(&dir).await?;
    let unique = &uuid::Uuid::new_v4().simple().to_string()[..6];
    let path = dir.join(format!("{}-{unique}.bfr", bonfire_core::util::stamp()));
    let tmp = path.with_extension("bfr.part");
    let mut f = tokio::fs::File::create(&tmp).await?;
    let mut stream = body.into_data_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| ApiError::bad_request(format!("upload interrupted: {e}")))?;
        f.write_all(&chunk).await?;
    }
    f.flush().await?;
    drop(f);
    tokio::fs::rename(&tmp, &path).await?;
    let e = st.engine.clone();
    let id = tokio::task::spawn_blocking(move || bonfire_core::replicate::receive(&e, &path, &meta, &device))
        .await
        .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))??;
    Ok((StatusCode::CREATED, Json(json!({"id": id}))))
}

async fn peer_file(State(st): State<AppState>, _a: Admin, Path(id): Path<i64>) -> ApiResult<Response> {
    let b = st.engine.db.backup(id)?;
    let f =
        tokio::fs::File::open(&b.path).await.map_err(|_| ApiError::new(StatusCode::NOT_FOUND, "archive missing"))?;
    let len = f.metadata().await?.len();
    Ok((
        [(header::CONTENT_TYPE, "application/octet-stream".to_string()), (header::CONTENT_LENGTH, len.to_string())],
        Body::from_stream(tokio_util::io::ReaderStream::new(f)),
    )
        .into_response())
}
