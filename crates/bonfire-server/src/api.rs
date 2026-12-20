//! `/api/v1` handlers.

use std::path::PathBuf;

use axum::body::Body;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post, put};
use axum::{Json, Router};
use bonfire_core::engine::{CustomSource, RestoreOptions};
use bonfire_core::model::{Backup, Game};
use bonfire_core::store::GamePatch;
use bonfire_core::{Config, hub as corehub};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::AppState;
use crate::auth::{self, Admin, Me};
use crate::error::{ApiError, ApiResult};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/health", get(health))
        .route("/auth/status", get(auth_status))
        .route("/auth/setup", post(auth_setup))
        .route("/auth/login", post(auth_login))
        .route("/auth/logout", post(auth_logout))
        .route("/auth/password", post(auth_password))
        .route("/auth/join", post(auth_join))
        .route("/me", get(me_get).patch(me_patch))
        .route("/users", get(users).post(create_user))
        .route("/users/{id}", patch(update_user).delete(delete_user))
        .route("/users/{id}/password", post(reset_user_password))
        .route("/invites", get(invites).post(create_invite))
        .route("/invites/{code}", delete(delete_invite))
        .route("/activity", get(activity))
        .route("/notify/test", post(notify_test))
        .route("/system/snapshot", post(db_snapshot))
        .route("/system/health", get(system_health))
        .route("/overview", get(overview))
        .route("/status", get(status))
        .route("/ws", get(ws))
        .route("/scan", post(scan))
        .route("/launchers", get(launchers))
        .route("/games", get(games))
        .route("/games/{id}", get(game).patch(patch_game).delete(delete_game))
        .route("/games/{id}/backup", post(backup_game))
        .route("/games/{id}/locations", post(add_location))
        .route("/games/{id}/locations/{loc}", patch(toggle_location).delete(delete_location))
        .route("/games/{id}/art/{kind}", get(art).post(crate::api_v3::art_choose).put(crate::api_v3::art_upload))
        .route("/games/{id}/art/refresh", post(refresh_art))
        .route("/games/{id}/hub", get(game_hub_backups))
        .route("/games/{id}/changes", get(game_changes))
        .route("/games/{id}/info", get(game_info))
        .route("/games/{id}/sessions", get(game_sessions))
        .route("/backup-all", post(backup_all))
        .route("/sources", post(add_source))
        .route("/backups", get(backups))
        .route("/backups/{id}", get(backup).patch(patch_backup).delete(delete_backup))
        .route("/backups/{id}/verify", post(verify_backup))
        .route("/backups/{id}/restore", post(restore_backup))
        .route("/backups/{id}/restore-plan", post(restore_plan))
        .route("/backups/{id}/download", get(download_backup))
        .route("/backups/{id}/upload", post(upload_backup))
        .route("/backups/{id}/recompress", post(recompress_backup))
        .route("/backups/{id}/files", get(backup_files))
        .route("/backups/{id}/compare/{other}", get(compare_backups))
        .route("/storage/optimize", post(optimize))
        .route("/events", get(events))
        .route("/notifications", get(notifications).put(read_notifications))
        .route("/settings", get(settings).put(put_settings))
        .route("/storage", get(storage))
        .route("/tokens", get(tokens).post(create_token))
        .route("/tokens/{id}", delete(delete_token))
        .route("/devices", get(devices))
        .route("/devices/{id}", delete(delete_device))
        .route("/hub/pairing-code", post(pairing_code))
        .route("/hub/connect", post(hub_connect))
        .route("/hub/disconnect", post(hub_disconnect))
        .route("/hub/status", get(hub_status))
        .route("/hub/sync", post(hub_sync))
        .route("/hub/fetch/{hub_id}", post(hub_fetch))
        .route("/watch", put(set_watch))
        .route("/fs/browse", get(browse))
}

// ---- public -------------------------------------------------------------------

async fn health() -> Json<Value> {
    Json(json!({"status": "ok", "version": bonfire_core::VERSION}))
}

async fn auth_status(State(st): State<AppState>, req: Request) -> ApiResult<Json<Value>> {
    let (parts, _) = req.into_parts();
    let me = auth::identify(&parts, &st).ok().flatten();
    let user = match me {
        Some(m) => st.engine.db.user(m.id).ok(),
        None => None,
    };
    let cfg = st.engine.config();
    Ok(Json(json!({
        "authenticated": me.is_some(),
        "via": me.map(|m| m.via).unwrap_or(""),
        "user": user,
        "admin": me.is_some_and(|m| m.admin),
        "local": auth::is_local(&parts),
        "has_admin": st.engine.db.admin_has_password()?,
        "setup_required": !cfg.general.setup_complete,
        "hub_enabled": cfg.server.hub_enabled,
        "version": bonfire_core::VERSION,
        "device_name": cfg.general.device_name,
    })))
}

#[derive(Deserialize)]
struct Credentials {
    username: String,
    password: String,
    #[serde(default)]
    setup_code: Option<String>,
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default)]
    invite: Option<String>,
}

async fn read_json<T: serde::de::DeserializeOwned>(body: Body) -> ApiResult<T> {
    let bytes = axum::body::to_bytes(body, 64 * 1024).await.map_err(|e| ApiError::bad_request(e.to_string()))?;
    serde_json::from_slice(&bytes).map_err(|e| ApiError::bad_request(format!("invalid request: {e}")))
}

fn session_response(st: &AppState, user_id: i64, secure: bool) -> ApiResult<Response> {
    let sid = format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple());
    let expires = time::OffsetDateTime::now_utc() + time::Duration::days(auth::SESSION_DAYS);
    st.engine.db.create_session(&sid, user_id, &bonfire_core::util::iso(expires))?;
    let cookie = format!(
        "{}={sid}; Path=/; HttpOnly; SameSite=Strict; Max-Age={}{}",
        auth::SESSION_COOKIE,
        auth::SESSION_DAYS * 86_400,
        if secure { "; Secure" } else { "" }
    );
    let mut resp = Json(json!({"ok": true})).into_response();
    resp.headers_mut()
        .insert(header::SET_COOKIE, HeaderValue::from_str(&cookie).map_err(|e| ApiError::bad_request(e.to_string()))?);
    Ok(resp)
}

async fn auth_setup(State(st): State<AppState>, req: Request) -> ApiResult<Response> {
    let (parts, body) = req.into_parts();
    let c: Credentials = read_json(body).await?;
    if !parts.headers.contains_key("x-bonfire") {
        return Err(ApiError::forbidden("missing x-bonfire header"));
    }
    if st.engine.db.admin_has_password()? {
        return Err(ApiError::new(StatusCode::CONFLICT, "an admin account already exists"));
    }
    let local = auth::is_local(&parts);
    let code_ok =
        st.auth.setup_code().is_some_and(|code| c.setup_code.as_deref().map(str::trim) == Some(code.as_str()));
    if !local && !code_ok {
        return Err(ApiError::forbidden("enter the setup code printed in the server's log"));
    }
    if c.username.trim().is_empty() || c.password.len() < 8 {
        return Err(ApiError::bad_request("choose a username and a password of at least 8 characters"));
    }
    // The owner account exists from the start (the local agent acts as it); setup names it
    // and gives it a password.
    let id = st.engine.owner;
    let name = c.username.trim();
    if st.engine.db.user_by_name(name)?.is_some_and(|u| u.0 != id) {
        return Err(ApiError::new(StatusCode::CONFLICT, "that username is taken"));
    }
    let display = c.display_name.as_deref().map(str::trim).filter(|s| !s.is_empty()).unwrap_or(name);
    st.engine.db.update_user(id, Some(display), Some("admin"), None, Some(false), Some(name))?;
    st.engine.db.set_password(id, &auth::hash_password(&c.password)?)?;
    st.auth.clear_setup_code();
    st.engine.log("info", "system", None, "Admin account created", json!({}));
    session_response(&st, id, auth::https(&parts))
}

async fn auth_login(State(st): State<AppState>, req: Request) -> ApiResult<Response> {
    let (parts, body) = req.into_parts();
    let c: Credentials = read_json(body).await?;
    let ip = auth::peer_ip(&parts);
    st.auth.check_rate(ip)?;
    match st.engine.db.user_by_name(c.username.trim())? {
        Some((id, hash, _, false)) if !hash.is_empty() && auth::verify_password(&c.password, &hash) => {
            st.auth.clear_failures(ip);
            session_response(&st, id, auth::https(&parts))
        }
        _ => {
            st.auth.record_failure(ip);
            Err(ApiError::unauthorized("wrong username or password"))
        }
    }
}

async fn auth_logout(State(st): State<AppState>, req: Request) -> ApiResult<Response> {
    let (parts, _) = req.into_parts();
    if let Some(sid) = auth::session_cookie_from(&parts) {
        st.engine.db.delete_session(&sid)?;
    }
    let mut resp = Json(json!({"ok": true})).into_response();
    resp.headers_mut().insert(
        header::SET_COOKIE,
        HeaderValue::from_static("bonfire_session=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0"),
    );
    Ok(resp)
}

#[derive(Deserialize)]
struct PasswordChange {
    #[serde(default)]
    current: String,
    new: String,
}

async fn auth_password(State(st): State<AppState>, me: Me, Json(p): Json<PasswordChange>) -> ApiResult<Json<Value>> {
    let u = st.engine.db.user(me.id)?;
    let Some((id, hash, _, _)) = st.engine.db.user_by_name(&u.username)? else {
        return Err(ApiError::bad_request("unknown user"));
    };
    // Setting a first password from this machine needs no current one.
    if !hash.is_empty() && !auth::verify_password(&p.current, &hash) {
        return Err(ApiError::unauthorized("the current password is wrong"));
    }
    if p.new.len() < 8 {
        return Err(ApiError::bad_request("use at least 8 characters"));
    }
    st.engine.db.set_password(id, &auth::hash_password(&p.new)?)?;
    Ok(Json(json!({"ok": true})))
}

// ---- overview / status ------------------------------------------------------

async fn overview(State(st): State<AppState>, me: Me) -> ApiResult<Json<Value>> {
    let e = &st.engine;
    let games = e.games_of(me.id)?;
    let visible: Vec<_> = games.iter().filter(|g| !g.hidden && (g.installed || g.custom)).collect();
    let count = |s: &str| visible.iter().filter(|g| g.status == s).count();
    Ok(Json(json!({
        "stats": e.db.stats(me.id)?,
        "status": e.status(),
        "protection": {
            "protected": count("protected"),
            "changed": count("changed"),
            "unprotected": count("unprotected"),
            "no_saves": count("no_saves"),
        },
        "attention": visible.iter().filter(|g| g.tracked && (g.status == "unprotected" || g.status == "changed")).take(8).collect::<Vec<_>>(),
        "recent_backups": e.db.backups(Some(me.id), None, 8)?,
        "events": e.db.events(me.id, me.admin, None, 12, None)?,
        "storage": if me.admin { e.storage()? } else { json!(null) },
        "usage": e.db.user_usage(me.id).map(|(used, quota)| json!({"used": used, "quota": quota}))?,
        "activity": activity_json(e, me.id)?,
        "device": {"id": e.device_id, "name": e.config().general.device_name, "platform": bonfire_core::util::os_name()},
        "hub": {"enabled": e.config().server.hub_enabled, "paired": !e.config().hub.url.is_empty(), "url": e.config().hub.url},
    })))
}

async fn status(State(st): State<AppState>, _me: Me) -> Json<Value> {
    Json(json!(st.engine.status()))
}

async fn ws(State(st): State<AppState>, me: Me, up: WebSocketUpgrade) -> Response {
    up.on_upgrade(move |socket| ws_loop(st, me, socket))
}

async fn ws_loop(st: AppState, me: Me, mut socket: WebSocket) {
    let mut rx = st.engine.subscribe();
    let hello = serde_json::to_string(&bonfire_core::events::Live::Status(st.engine.status())).unwrap_or_default();
    if socket.send(Message::Text(hello.into())).await.is_err() {
        return;
    }
    loop {
        tokio::select! {
            msg = rx.recv() => match msg {
                Ok(live) => {
                    if let bonfire_core::events::Live::NotificationsRead { user_id, .. } | bonfire_core::events::Live::Artwork { user_id, .. } = &live
                        && *user_id != me.id { continue; }
                    // Each user sees their own activity (admins also see system events).
                    if let bonfire_core::events::Live::Event(ev) = &live
                        && !(ev.user_id == Some(me.id) || (me.admin && ev.user_id.is_none()))
                    {
                        continue;
                    }
                    // About this machine's own library: its owner only.
                    if matches!(live, bonfire_core::events::Live::NewGames { .. } | bonfire_core::events::Live::Sync { .. })
                        && me.id != st.engine.owner
                    {
                        continue;
                    }
                    let text = serde_json::to_string(&live).unwrap_or_default();
                    if socket.send(Message::Text(text.into())).await.is_err() { return; }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    let _ = socket.send(Message::Text(json!({"type": "library"}).to_string().into())).await;
                }
                Err(_) => return,
            },
            incoming = socket.recv() => match incoming {
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => return,
                _ => {}
            }
        }
    }
}

#[derive(Deserialize, Default)]
struct ScanReq {
    #[serde(default)]
    refresh_manifest: bool,
}

async fn scan(
    State(st): State<AppState>,
    _a: Admin,
    body: Option<Json<ScanReq>>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    if st.engine.status().scanning {
        return Err(ApiError::new(StatusCode::CONFLICT, "a scan is already running"));
    }
    let refresh = body.map(|b| b.0.refresh_manifest).unwrap_or(false);
    let e = st.engine.clone();
    tokio::spawn(async move {
        match e.scan(refresh).await {
            Ok(report) => {
                let _ = e.db.set_meta("last_scan_report", &serde_json::to_string(&report).unwrap_or_default());
                bonfire_core::art::fetch_missing(&e).await;
            }
            Err(err) => e.log("error", "scan", None, &format!("Scan failed: {err}"), json!({})),
        }
    });
    Ok((StatusCode::ACCEPTED, Json(json!({"started": true}))))
}

async fn launchers(State(st): State<AppState>, _a: Admin) -> ApiResult<Json<Value>> {
    let report = st.engine.db.meta("last_scan_report")?.and_then(|s| serde_json::from_str::<Value>(&s).ok());
    Ok(Json(report.unwrap_or(json!({"launchers": []}))))
}

// ---- games ------------------------------------------------------------------

async fn games(State(st): State<AppState>, me: Me) -> ApiResult<Json<Value>> {
    Ok(Json(json!(st.engine.games_of(me.id)?)))
}

async fn game(State(st): State<AppState>, me: Me, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let e = &st.engine;
    let game = own_game(&st, &me, id)?;
    Ok(Json(json!({
        "game": game,
        "locations": e.db.locations(id)?,
        "backups": e.db.backups(None, Some(id), 200)?,
        "art": e.db.art_kinds(id)?,
        "running": e.is_running(id),
        "held": e.hold_reason(id, "change"),
        "local": game.user_id == e.owner,
    })))
}

async fn patch_game(
    State(st): State<AppState>,
    me: Me,
    Path(id): Path<i64>,
    Json(p): Json<GamePatch>,
) -> ApiResult<Json<Value>> {
    own_game(&st, &me, id)?;
    Ok(Json(json!(st.engine.patch_game(id, &p)?)))
}

#[derive(Deserialize, Default)]
struct DeleteGameQ {
    #[serde(default)]
    delete_backups: bool,
}

async fn delete_game(
    State(st): State<AppState>,
    me: Me,
    Path(id): Path<i64>,
    Query(q): Query<DeleteGameQ>,
) -> ApiResult<Json<Value>> {
    let e = &st.engine;
    let g = own_game(&st, &me, id)?;
    if g.installed && !g.custom {
        return Err(ApiError::bad_request("installed games come back on the next scan; hide the game instead"));
    }
    let backups = e.db.backups(None, Some(id), 100_000)?;
    if !backups.is_empty() && !q.delete_backups {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            format!("{} has {} backups; delete them too to remove it", g.title, backups.len()),
        ));
    }
    for b in backups {
        e.delete_backup(b.id)?;
    }
    e.db.delete_game(id)?;
    e.log("info", "source", None, &format!("Removed {}", g.title), json!({}));
    e.emit(bonfire_core::events::Live::Library);
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize, Default)]
struct BackupReq {
    #[serde(default)]
    force: bool,
}

async fn backup_game(
    State(st): State<AppState>,
    me: Me,
    Path(id): Path<i64>,
    body: Option<Json<BackupReq>>,
) -> ApiResult<Json<Value>> {
    let force = body.map(|b| b.0.force).unwrap_or(false);
    own_game(&st, &me, id)?;
    Ok(Json(json!(st.engine.backup_game(id, "manual", force).await?)))
}

async fn backup_all(State(st): State<AppState>, _a: Admin) -> ApiResult<(StatusCode, Json<Value>)> {
    let e = st.engine.clone();
    tokio::spawn(async move {
        if let Err(err) = e.backup_all("manual").await {
            e.log("error", "backup", None, &format!("Backup all failed: {err}"), json!({}));
        }
    });
    Ok((StatusCode::ACCEPTED, Json(json!({"started": true}))))
}

#[derive(Deserialize)]
struct PathReq {
    path: String,
}

async fn add_location(
    State(st): State<AppState>,
    _a: Admin,
    Path(id): Path<i64>,
    Json(p): Json<PathReq>,
) -> ApiResult<Json<Value>> {
    st.engine.add_location(id, &p.path)?;
    Ok(Json(json!(st.engine.db.locations(id)?)))
}

#[derive(Deserialize)]
struct EnabledReq {
    enabled: Option<bool>,
    pair_key: Option<String>,
}

async fn toggle_location(
    State(st): State<AppState>,
    _a: Admin,
    Path((id, loc)): Path<(i64, i64)>,
    Json(p): Json<EnabledReq>,
) -> ApiResult<Json<Value>> {
    st.engine.game_of(st.engine.owner, id)?;
    if let Some(key) = p.pair_key {
        st.engine.db.set_location_pair(id, loc, &key)?;
    }
    if let Some(enabled) = p.enabled {
        st.engine.db.set_location_enabled(id, loc, enabled)?;
        st.engine.emit(bonfire_core::events::Live::Library);
    }
    st.engine.emit(bonfire_core::events::Live::Game { id });
    Ok(Json(json!(st.engine.db.locations(id)?)))
}

async fn delete_location(
    State(st): State<AppState>,
    _a: Admin,
    Path((id, loc)): Path<(i64, i64)>,
) -> ApiResult<Json<Value>> {
    st.engine.game_of(st.engine.owner, id)?;
    st.engine.db.delete_user_location(id, loc)?;
    st.engine.emit(bonfire_core::events::Live::Library);
    st.engine.emit(bonfire_core::events::Live::Game { id });
    Ok(Json(json!(st.engine.db.locations(id)?)))
}

async fn art(State(st): State<AppState>, me: Me, Path((id, kind)): Path<(i64, String)>) -> ApiResult<Response> {
    own_game(&st, &me, id)?;
    let path = st.engine.db.art(id, &kind)?.ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "no art"))?;
    let bytes = tokio::fs::read(&path).await?;
    let mime = mime_guess::from_path(&path).first_or_octet_stream();
    Ok(([(header::CONTENT_TYPE, mime.to_string()), (header::CACHE_CONTROL, "private, no-cache".into())], bytes)
        .into_response())
}

async fn refresh_art(State(st): State<AppState>, me: Me, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    own_game(&st, &me, id)?;
    let n = bonfire_core::art::fetch(&st.engine, id).await?;
    Ok(Json(json!({"fetched": n})))
}

async fn game_hub_backups(State(st): State<AppState>, me: Me, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let g = own_game(&st, &me, id)?;
    Ok(Json(corehub::remote_backups(&st.engine, &g.key).await?))
}

#[derive(Deserialize)]
struct SourceRequest {
    #[serde(flatten)]
    source: CustomSource,
    #[serde(default)]
    sync_key: String,
    #[serde(default)]
    pair_key: String,
}

async fn add_source(State(st): State<AppState>, _a: Admin, Json(src): Json<SourceRequest>) -> ApiResult<Json<Value>> {
    Ok(Json(json!(st.engine.add_paired_source(&src.source, &src.sync_key, &src.pair_key)?)))
}

// ---- backups ------------------------------------------------------------------

#[derive(Deserialize)]
struct ListQ {
    game_id: Option<i64>,
    user_id: Option<i64>,
    limit: Option<i64>,
    before: Option<i64>,
}

async fn backups(State(st): State<AppState>, me: Me, Query(q): Query<ListQ>) -> ApiResult<Json<Value>> {
    let user = scoped_user(&me, q.user_id)?;
    Ok(Json(json!(st.engine.db.backups(Some(user), q.game_id, q.limit.unwrap_or(200).clamp(1, 5000))?)))
}

async fn backup(State(st): State<AppState>, me: Me, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    own_backup(&st, &me, id)?;
    let (b, info) = st.engine.backup_info(id)?;
    Ok(Json(json!({"backup": b, "archive": info, "roots": bonfire_core::archive::roots(&info)})))
}

#[derive(Deserialize)]
struct BackupPatch {
    pinned: Option<bool>,
    note: Option<String>,
}

async fn patch_backup(
    State(st): State<AppState>,
    me: Me,
    Path(id): Path<i64>,
    Json(p): Json<BackupPatch>,
) -> ApiResult<Json<Value>> {
    let b = own_backup(&st, &me, id)?;
    if let Some(pin) = p.pinned {
        st.engine.db.set_backup_pinned(id, pin)?;
    }
    if let Some(note) = p.note {
        st.engine.db.set_backup_note(id, note.trim())?;
    }
    st.engine.emit(bonfire_core::events::Live::Game { id: b.game_id });
    Ok(Json(json!(st.engine.db.backup(id)?)))
}

async fn delete_backup(State(st): State<AppState>, me: Me, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    own_backup(&st, &me, id)?;
    st.engine.delete_backup(id)?;
    Ok(Json(json!({"ok": true})))
}

async fn verify_backup(State(st): State<AppState>, me: Me, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    own_backup(&st, &me, id)?;
    Ok(Json(json!(st.engine.verify_backup(id).await?)))
}

async fn restore_plan(
    State(st): State<AppState>,
    me: Me,
    Path(id): Path<i64>,
    Json(opts): Json<RestoreOptions>,
) -> ApiResult<Json<Value>> {
    let b = own_backup(&st, &me, id)?;
    if b.user_id != st.engine.owner || me.id != st.engine.owner {
        return Err(ApiError::forbidden("Preview the restore on the device that owns the saves"));
    }
    let (_, info) = st.engine.backup_info(id)?;
    let plan = st.engine.restore_plan(&b, &info, &opts)?;
    Ok(Json(json!(
        plan.into_iter()
            .map(|(root, destination)| json!({
                "original":root.path, "destination":destination, "pair_key":info.source["pairs"][&root.path]
            }))
            .collect::<Vec<_>>()
    )))
}

async fn restore_backup(
    State(st): State<AppState>,
    me: Me,
    Path(id): Path<i64>,
    body: Option<Json<RestoreOptions>>,
) -> ApiResult<Json<Value>> {
    let opts = body.map(|b| b.0).unwrap_or_default();
    // Restoring writes files on this machine: the owner's own games only. Other users
    // restore on their own devices (they download the backup from the hub).
    let b = own_backup(&st, &me, id)?;
    if !me.admin || b.user_id != st.engine.owner {
        return Err(ApiError::forbidden(
            "restore this backup on the device it belongs to (Bonfire there can fetch it from this hub), or download it",
        ));
    }
    Ok(Json(json!(st.engine.restore(id, opts).await?)))
}

async fn download_backup(State(st): State<AppState>, me: Me, Path(id): Path<i64>) -> ApiResult<Response> {
    let b = own_backup(&st, &me, id)?;
    let file = tokio::fs::File::open(&b.path)
        .await
        .map_err(|_| ApiError::new(StatusCode::NOT_FOUND, "the archive file is missing"))?;
    let len = file.metadata().await?.len();
    let name = format!(
        "{}-{}.bfr",
        bonfire_core::util::slug(&b.game_title),
        b.created_at.replace([':', 'T'], "-").trim_end_matches('Z')
    );
    let body = Body::from_stream(tokio_util::io::ReaderStream::new(file));
    Ok((
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_string()),
            (header::CONTENT_LENGTH, len.to_string()),
            (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}\"")),
        ],
        body,
    )
        .into_response())
}

#[derive(Deserialize)]
struct RecompressReq {
    algorithm: String,
    level: i64,
}

async fn recompress_backup(
    State(st): State<AppState>,
    me: Me,
    Path(id): Path<i64>,
    Json(r): Json<RecompressReq>,
) -> ApiResult<Json<Value>> {
    own_backup(&st, &me, id)?;
    Ok(Json(json!({"saved_bytes": st.engine.recompress_backup(id, &r.algorithm, r.level).await?})))
}

async fn optimize(State(st): State<AppState>, _a: Admin) -> ApiResult<(StatusCode, Json<Value>)> {
    let e = st.engine.clone();
    tokio::spawn(async move {
        let _ = e.optimize_all().await;
    });
    Ok((StatusCode::ACCEPTED, Json(json!({"started": true}))))
}

async fn upload_backup(State(st): State<AppState>, _a: Admin, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    Ok(Json(json!({"hub_id": corehub::upload_backup(&st.engine, id).await?})))
}

#[derive(Deserialize)]
struct InboxQuery {
    #[serde(default)]
    count_only: bool,
}

async fn notifications(State(st): State<AppState>, me: Me, Query(q): Query<InboxQuery>) -> ApiResult<Json<Value>> {
    let db = &st.engine.db;
    let through = db.meta(&format!("notifications_read:{}", me.id))?.and_then(|s| s.parse::<i64>().ok()).unwrap_or(0);
    let events = db.notifications(me.id, me.admin)?;
    let unread = events.iter().take_while(|e| e.id > through).count();
    if q.count_only {
        return Ok(Json(json!({"unread":unread})));
    }
    Ok(Json(json!({"events":events,"through":through,"unread":unread})))
}

#[derive(Deserialize)]
struct ReadNotifications {
    through: i64,
}

async fn read_notifications(
    State(st): State<AppState>,
    me: Me,
    Json(r): Json<ReadNotifications>,
) -> ApiResult<Json<Value>> {
    let through = st.engine.db.read_notifications(me.id, me.admin, r.through)?;
    st.engine.emit(bonfire_core::events::Live::NotificationsRead { user_id: me.id, through });
    Ok(Json(json!({"through":through})))
}

async fn events(State(st): State<AppState>, me: Me, Query(q): Query<ListQ>) -> ApiResult<Json<Value>> {
    Ok(Json(json!(st.engine.db.events(me.id, me.admin, q.game_id, q.limit.unwrap_or(100).clamp(1, 1000), q.before)?)))
}

// ---- settings -----------------------------------------------------------------

fn redacted(c: &Config) -> Value {
    let mut v = json!(c);
    v["hub"]["token"] = json!(null);
    v["hub"]["token_set"] = json!(!c.hub.token.is_empty());
    v["art"]["steamgriddb_key"] = json!(null);
    v["art"]["steamgriddb_key_set"] = json!(!c.art.steamgriddb_key.is_empty());
    v["notify"]["token"] = json!(null);
    v["notify"]["token_set"] = json!(!c.notify.token.is_empty());
    v["hub"]["e2e_key"] = json!(null);
    v["hub"]["e2e_enabled"] = json!(!c.hub.e2e_key.is_empty());
    v
}

async fn settings(State(st): State<AppState>, _a: Admin) -> Json<Value> {
    Json(redacted(&st.engine.config()))
}

async fn put_settings(State(st): State<AppState>, _a: Admin, Json(mut v): Json<Value>) -> ApiResult<Json<Value>> {
    let old = st.engine.config();
    // Secrets are write-only: null/absent keeps the stored value.
    if v.pointer("/hub/token").is_none_or(Value::is_null) {
        v["hub"]["token"] = json!(old.hub.token);
    }
    if v.pointer("/art/steamgriddb_key").is_none_or(Value::is_null) {
        v["art"]["steamgriddb_key"] = json!(old.art.steamgriddb_key);
    }
    if v.get("notify").is_some() && v.pointer("/notify/token").is_none_or(Value::is_null) {
        v["notify"]["token"] = json!(old.notify.token);
    }
    // The end-to-end key is only set through /hub/e2e (from a passphrase).
    if v.get("hub").is_some() {
        v["hub"]["e2e_key"] = json!(old.hub.e2e_key);
        if let Some(m) = v["hub"].as_object_mut() {
            m.remove("e2e_enabled");
            m.remove("token_set");
        }
    }
    let new: Config = serde_json::from_value(v).map_err(|e| ApiError::bad_request(format!("invalid settings: {e}")))?;
    let saved = st.engine.set_config(new)?;
    Ok(Json(redacted(&saved)))
}

async fn storage(State(st): State<AppState>, _a: Admin) -> ApiResult<Json<Value>> {
    Ok(Json(st.engine.storage()?))
}

// ---- tokens / devices / hub (this side) ------------------------------------------

async fn tokens(State(st): State<AppState>, me: Me) -> ApiResult<Json<Value>> {
    Ok(Json(json!(st.engine.db.tokens(me.id)?)))
}

#[derive(Deserialize)]
struct NameReq {
    name: String,
}

async fn create_token(State(st): State<AppState>, me: Me, Json(r): Json<NameReq>) -> ApiResult<Json<Value>> {
    if r.name.trim().is_empty() {
        return Err(ApiError::bad_request("give the token a name"));
    }
    let (token, prefix) = auth::new_token();
    let id = st.engine.db.create_token(me.id, r.name.trim(), &prefix, &auth::sha256_hex(&token), None)?;
    Ok(Json(json!({"id": id, "token": token, "prefix": prefix})))
}

async fn delete_token(State(st): State<AppState>, me: Me, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    st.engine.db.delete_token(me.id, id)?;
    Ok(Json(json!({"ok": true})))
}

async fn devices(State(st): State<AppState>, me: Me) -> ApiResult<Json<Value>> {
    Ok(Json(json!(st.engine.db.devices(if me.admin { None } else { Some(me.id) })?)))
}

async fn delete_device(State(st): State<AppState>, me: Me, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    st.engine.db.delete_device(&id, if me.admin { None } else { Some(me.id) })?;
    st.engine.log("info", "hub", None, "Removed a device and revoked its token", json!({"device": id}));
    Ok(Json(json!({"ok": true})))
}

async fn pairing_code(State(st): State<AppState>, me: Me) -> ApiResult<Json<Value>> {
    if !st.engine.config().server.hub_enabled {
        return Err(ApiError::bad_request("turn on hub mode in Settings first"));
    }
    let code: String = uuid::Uuid::new_v4().simple().to_string()[..6].to_uppercase();
    let expires = time::OffsetDateTime::now_utc() + time::Duration::minutes(10);
    st.engine.db.create_pairing_code(&code, me.id, &bonfire_core::util::iso(expires))?;
    Ok(Json(json!({"code": code, "expires_at": bonfire_core::util::iso(expires)})))
}

#[derive(Deserialize)]
struct ConnectReq {
    url: String,
    code: String,
}

async fn hub_connect(State(st): State<AppState>, _a: Admin, Json(r): Json<ConnectReq>) -> ApiResult<Json<Value>> {
    corehub::pair(&st.engine, &r.url, &r.code).await?;
    let e = st.engine.clone();
    tokio::spawn(async move {
        let _ = corehub::sync_pending(&e).await;
    });
    Ok(Json(json!({"ok": true})))
}

async fn hub_disconnect(State(st): State<AppState>, _a: Admin) -> ApiResult<Json<Value>> {
    corehub::unpair(&st.engine)?;
    Ok(Json(json!({"ok": true})))
}

async fn hub_status(State(st): State<AppState>, _a: Admin) -> ApiResult<Json<Value>> {
    let c = st.engine.config();
    if c.hub.url.is_empty() {
        return Ok(Json(json!({"paired": false})));
    }
    match corehub::status(&st.engine).await {
        Ok(v) => Ok(Json(json!({"paired": true, "url": c.hub.url, "online": true, "hub": v}))),
        Err(e) => Ok(Json(json!({"paired": true, "url": c.hub.url, "online": false, "error": e.to_string()}))),
    }
}

async fn hub_sync(State(st): State<AppState>, _a: Admin) -> ApiResult<Json<Value>> {
    Ok(Json(json!({"uploaded": corehub::sync_pending(&st.engine).await?})))
}

async fn hub_fetch(State(st): State<AppState>, _a: Admin, Path(hub_id): Path<i64>) -> ApiResult<Json<Value>> {
    let id = corehub::download(&st.engine, hub_id).await?;
    Ok(Json(json!(st.engine.db.backup(id)?)))
}

#[derive(Deserialize)]
struct WatchReq {
    paused: bool,
}

async fn set_watch(State(st): State<AppState>, _a: Admin, Json(r): Json<WatchReq>) -> Json<Value> {
    st.engine.status_mut(|s| s.paused = r.paused);
    st.engine.log(
        "info",
        "watch",
        None,
        if r.paused { "Automatic backups paused" } else { "Automatic backups resumed" },
        json!({}),
    );
    Json(json!(st.engine.status()))
}

// ---- folder picker --------------------------------------------------------------

#[derive(Deserialize)]
struct BrowseQ {
    path: Option<String>,
    #[serde(default)]
    hidden: bool,
    #[serde(default)]
    files: bool,
}

async fn browse(_a: Admin, Query(q): Query<BrowseQ>) -> ApiResult<Json<Value>> {
    let path = q
        .path
        .filter(|p| !p.trim().is_empty())
        .map(|p| bonfire_core::util::expand_tilde(std::path::Path::new(p.trim())))
        .unwrap_or_else(bonfire_core::paths::home);
    let rd = std::fs::read_dir(&path).map_err(|e| ApiError::bad_request(format!("{}: {e}", path.display())))?;
    let mut dirs = Vec::new();
    let mut files = Vec::new();
    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !q.hidden && name.starts_with('.') {
            continue;
        }
        let item = entry.path();
        if item.is_dir() {
            dirs.push(json!({"name": name, "path": item}));
        } else if q.files && item.is_file() {
            files.push(json!({"name": name, "path": item}));
        }
    }
    for entries in [&mut dirs, &mut files] {
        entries.sort_by_cached_key(|e| e["name"].as_str().unwrap_or_default().to_lowercase());
    }
    let shortcuts: Vec<Value> = [
        ("Home", bonfire_core::paths::home()),
        ("Documents", bonfire_core::paths::documents()),
        ("Config", bonfire_core::paths::config_home()),
        ("Data", bonfire_core::paths::data_home()),
    ]
    .into_iter()
    .filter(|(_, p)| p.is_dir())
    .map(|(n, p): (&str, PathBuf)| json!({"name": n, "path": p}))
    .collect();
    Ok(Json(json!({
        "path": path,
        "parent": path.parent(),
        "dirs": dirs,
        "files": files,
        "shortcuts": shortcuts,
    })))
}

// ---- ownership helpers -------------------------------------------------------------

/// A game the caller may see (other users' ids answer "not found").
pub(crate) fn own_game(st: &AppState, me: &Me, id: i64) -> ApiResult<Game> {
    let g = st.engine.game(id)?;
    if !me.can(g.user_id) {
        return Err(ApiError::new(StatusCode::NOT_FOUND, format!("not found: game {id}")));
    }
    Ok(g)
}

pub(crate) fn own_backup(st: &AppState, me: &Me, id: i64) -> ApiResult<Backup> {
    let b = st.engine.db.backup(id)?;
    if !me.can(b.user_id) {
        return Err(ApiError::new(StatusCode::NOT_FOUND, format!("not found: backup {id}")));
    }
    Ok(b)
}

/// The user a list is for: yourself, or (admins) anyone.
fn scoped_user(me: &Me, asked: Option<i64>) -> ApiResult<i64> {
    match asked {
        Some(u) if u != me.id => {
            me.require_admin()?;
            Ok(u)
        }
        _ => Ok(me.id),
    }
}

// ---- live diff, metadata, sessions ---------------------------------------------------

async fn game_changes(State(st): State<AppState>, me: Me, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    own_game(&st, &me, id)?;
    let e = st.engine.clone();
    let changes = tokio::task::spawn_blocking(move || e.changes(id))
        .await
        .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))??;
    Ok(Json(json!(changes)))
}

async fn game_info(State(st): State<AppState>, me: Me, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    own_game(&st, &me, id)?;
    Ok(Json(st.engine.game_info(id).await?))
}

async fn game_sessions(State(st): State<AppState>, me: Me, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    own_game(&st, &me, id)?;
    Ok(Json(json!(st.engine.db.sessions(id, 200)?)))
}

async fn backup_files(State(st): State<AppState>, me: Me, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let b = own_backup(&st, &me, id)?;
    Ok(Json(json!(st.engine.manifest_of(&b)?)))
}

async fn compare_backups(
    State(st): State<AppState>,
    me: Me,
    Path((id, other)): Path<(i64, i64)>,
) -> ApiResult<Json<Value>> {
    let (a, b) = (own_backup(&st, &me, id)?, own_backup(&st, &me, other)?);
    // Always old -> new.
    let (old, new) =
        if (a.created_at.as_str(), a.id) <= (b.created_at.as_str(), b.id) { (a.id, b.id) } else { (b.id, a.id) };
    Ok(Json(json!({"from": old, "to": new, "diff": st.engine.compare_backups(old, new)?})))
}

fn activity_json(e: &bonfire_core::Bonfire, user: i64) -> ApiResult<Value> {
    let days: Vec<Value> =
        e.db.backup_activity(user, 182)?
            .into_iter()
            .map(|(day, n, bytes)| json!({"day": day, "count": n, "bytes": bytes}))
            .collect();
    let by_game: Vec<Value> =
        e.db.storage_by_game(user, 12)?
            .into_iter()
            .map(|(title, id, bytes, n)| json!({"title": title, "game_id": id, "bytes": bytes, "count": n}))
            .collect();
    Ok(json!({"days": days, "by_game": by_game}))
}

async fn activity(State(st): State<AppState>, me: Me, Query(q): Query<ListQ>) -> ApiResult<Json<Value>> {
    let user = scoped_user(&me, q.user_id)?;
    Ok(Json(activity_json(&st.engine, user)?))
}

// ---- you, users, invites --------------------------------------------------------------

async fn me_get(State(st): State<AppState>, me: Me) -> ApiResult<Json<Value>> {
    Ok(Json(json!({
        "user": st.engine.db.user(me.id)?,
        "admin": me.admin,
        "via": me.via,
        "prefs": st.engine.db.user_prefs(me.id)?,
    })))
}

#[derive(Deserialize)]
struct MePatch {
    display_name: Option<String>,
    /// Merged into the stored preferences (theme, accent, background effect...).
    prefs: Option<Value>,
}

async fn me_patch(State(st): State<AppState>, me: Me, Json(p): Json<MePatch>) -> ApiResult<Json<Value>> {
    if let Some(d) = &p.display_name {
        st.engine.db.update_user(me.id, Some(d.trim()), None, None, None, None)?;
    }
    if let Some(Value::Object(new)) = p.prefs {
        let mut prefs = st.engine.db.user_prefs(me.id)?;
        if let Value::Object(m) = &mut prefs {
            for (k, v) in new {
                if v.is_null() {
                    m.remove(&k);
                } else {
                    m.insert(k, v);
                }
            }
        }
        if prefs.to_string().len() > 16 * 1024 {
            return Err(ApiError::bad_request("preferences are too large"));
        }
        st.engine.db.set_user_prefs(me.id, &prefs)?;
    }
    me_get(State(st), me).await
}

async fn users(State(st): State<AppState>, _a: Admin) -> ApiResult<Json<Value>> {
    Ok(Json(json!(st.engine.db.users()?)))
}

fn valid_username(name: &str) -> ApiResult<()> {
    if name.is_empty() || name.len() > 40 || !name.chars().all(|c| c.is_alphanumeric() || "._-".contains(c)) {
        return Err(ApiError::bad_request("usernames use letters, digits, dot, dash and underscore (max 40)"));
    }
    Ok(())
}

fn valid_role(role: &str) -> ApiResult<()> {
    if role != "admin" && role != "member" {
        return Err(ApiError::bad_request("role must be admin or member"));
    }
    Ok(())
}

#[derive(Deserialize)]
struct NewUser {
    username: String,
    password: String,
    #[serde(default)]
    display_name: String,
    #[serde(default = "member")]
    role: String,
    #[serde(default)]
    quota_bytes: i64,
}

fn member() -> String {
    "member".into()
}

async fn create_user(State(st): State<AppState>, _a: Admin, Json(u): Json<NewUser>) -> ApiResult<Json<Value>> {
    let name = u.username.trim();
    valid_username(name)?;
    valid_role(&u.role)?;
    if u.password.len() < 8 {
        return Err(ApiError::bad_request("use a password of at least 8 characters"));
    }
    let display = if u.display_name.trim().is_empty() { name } else { u.display_name.trim() };
    let id = st.engine.db.create_user(name, &auth::hash_password(&u.password)?, &u.role, display)?;
    if u.quota_bytes > 0 {
        st.engine.db.update_user(id, None, None, Some(u.quota_bytes), None, None)?;
    }
    st.engine.log("info", "system", None, &format!("Added user {display}"), json!({"user": id}));
    Ok(Json(json!(st.engine.db.user(id)?)))
}

#[derive(Deserialize)]
struct UserPatch {
    display_name: Option<String>,
    role: Option<String>,
    quota_bytes: Option<i64>,
    disabled: Option<bool>,
}

async fn update_user(
    State(st): State<AppState>,
    Admin(me): Admin,
    Path(id): Path<i64>,
    Json(p): Json<UserPatch>,
) -> ApiResult<Json<Value>> {
    let target = st.engine.db.user(id)?;
    if let Some(r) = &p.role {
        valid_role(r)?;
    }
    let demoting = p.role.as_deref() == Some("member") || p.disabled == Some(true);
    if demoting && (id == st.engine.owner || id == me.id) && target.role == "admin" {
        return Err(ApiError::bad_request("the owner (and you) must stay an enabled admin"));
    }
    st.engine.db.update_user(
        id,
        p.display_name.as_deref().map(str::trim),
        p.role.as_deref(),
        p.quota_bytes,
        p.disabled,
        None,
    )?;
    Ok(Json(json!(st.engine.db.user(id)?)))
}

async fn delete_user(State(st): State<AppState>, Admin(me): Admin, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    if id == st.engine.owner || id == me.id {
        return Err(ApiError::bad_request("the owner and your own account cannot be removed"));
    }
    let u = st.engine.db.user(id)?;
    // Their backups' files go with them.
    for b in st.engine.db.backups(Some(id), None, 1_000_000)? {
        st.engine.delete_backup(b.id)?;
    }
    st.engine.db.delete_user(id)?;
    st.engine.log("info", "system", None, &format!("Removed user {}", u.display_name), json!({}));
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct NewPassword {
    password: String,
}

async fn reset_user_password(
    State(st): State<AppState>,
    _a: Admin,
    Path(id): Path<i64>,
    Json(p): Json<NewPassword>,
) -> ApiResult<Json<Value>> {
    if p.password.len() < 8 {
        return Err(ApiError::bad_request("use at least 8 characters"));
    }
    st.engine.db.user(id)?;
    st.engine.db.set_password(id, &auth::hash_password(&p.password)?)?;
    Ok(Json(json!({"ok": true})))
}

async fn invites(State(st): State<AppState>, _a: Admin) -> ApiResult<Json<Value>> {
    Ok(Json(json!(st.engine.db.invites()?)))
}

#[derive(Deserialize)]
struct InviteReq {
    #[serde(default = "member")]
    role: String,
    #[serde(default)]
    days: Option<i64>,
}

async fn create_invite(
    State(st): State<AppState>,
    Admin(me): Admin,
    Json(r): Json<InviteReq>,
) -> ApiResult<Json<Value>> {
    valid_role(&r.role)?;
    let code = format!("BF-{}", uuid::Uuid::new_v4().simple().to_string()[..10].to_uppercase());
    let expires = time::OffsetDateTime::now_utc() + time::Duration::days(r.days.unwrap_or(7).clamp(1, 60));
    st.engine.db.create_invite(&code, &r.role, me.id, &bonfire_core::util::iso(expires))?;
    Ok(Json(json!({"code": code, "role": r.role, "expires_at": bonfire_core::util::iso(expires)})))
}

async fn delete_invite(State(st): State<AppState>, _a: Admin, Path(code): Path<String>) -> ApiResult<Json<Value>> {
    st.engine.db.delete_invite(&code)?;
    Ok(Json(json!({"ok": true})))
}

/// Create your own account with an invite code (family members, friends).
async fn auth_join(State(st): State<AppState>, req: Request) -> ApiResult<Response> {
    let (parts, body) = req.into_parts();
    if !parts.headers.contains_key("x-bonfire") {
        return Err(ApiError::forbidden("missing x-bonfire header"));
    }
    let ip = auth::peer_ip(&parts);
    st.auth.check_rate(ip)?;
    let c: Credentials = read_json(body).await?;
    let code = c.invite.as_deref().map(str::trim).unwrap_or_default().to_uppercase();
    let Some(role) = st.engine.db.invite_role(&code)? else {
        st.auth.record_failure(ip);
        return Err(ApiError::unauthorized("the invite code is wrong, used or expired"));
    };
    let name = c.username.trim();
    valid_username(name)?;
    if c.password.len() < 8 {
        return Err(ApiError::bad_request("use a password of at least 8 characters"));
    }
    let display = c.display_name.as_deref().map(str::trim).filter(|s| !s.is_empty()).unwrap_or(name);
    let id = st.engine.db.create_user(name, &auth::hash_password(&c.password)?, &role, display)?;
    st.engine.db.use_invite(&code, id)?;
    st.engine.log("success", "system", None, &format!("{display} joined with an invite"), json!({"user": id}));
    session_response(&st, id, auth::https(&parts))
}

// ---- system ------------------------------------------------------------------------

async fn notify_test(State(st): State<AppState>, _a: Admin) -> ApiResult<Json<Value>> {
    let cfg = st.engine.config().notify;
    if cfg.kind.is_empty() {
        return Err(ApiError::bad_request("choose a notification service first"));
    }
    bonfire_core::notify::send(&cfg, "Bonfire", "Test notification — notifications work.", "default").await?;
    Ok(Json(json!({"ok": true})))
}

async fn db_snapshot(State(st): State<AppState>, _a: Admin) -> ApiResult<Json<Value>> {
    let keep = st.engine.config().maintenance.db_snapshots_keep.max(1) as usize;
    let e = st.engine.clone();
    let path = tokio::task::spawn_blocking(move || {
        // A manual snapshot replaces today's.
        let today = e.paths.db_snapshots_dir().join(format!("bonfire-{}.db", &bonfire_core::util::now_iso()[..10]));
        let _ = std::fs::remove_file(&today);
        bonfire_core::watch::db_snapshot(&e, keep)
    })
    .await
    .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))??;
    Ok(Json(json!({"path": path})))
}

async fn system_health(State(st): State<AppState>, _a: Admin) -> ApiResult<Json<Value>> {
    let e = &st.engine;
    let dir = e.paths.db_snapshots_dir();
    let mut snapshots: Vec<Value> = std::fs::read_dir(&dir)
        .map(|rd| {
            rd.filter_map(Result::ok)
                .map(|f| json!({"name": f.file_name().to_string_lossy(), "bytes": f.metadata().map(|m| m.len()).unwrap_or(0)}))
                .collect()
        })
        .unwrap_or_default();
    snapshots.sort_by(|a, b| b["name"].as_str().cmp(&a["name"].as_str()));
    Ok(Json(json!({
        "integrity": e.db.integrity_check()?,
        "schema_version": e.db.meta("schema_version")?,
        "db_bytes": std::fs::metadata(e.paths.db_file()).map(|m| m.len()).unwrap_or(0),
        "snapshots_dir": dir,
        "snapshots": snapshots,
        "manifest_entries": e.manifest().len(),
        "steam_appinfo_apps": e.steam_appinfo().map(|a| a.len()),
    })))
}
