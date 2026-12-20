//! HTTP API: security rules and the main flows, through the real router.

use std::net::SocketAddr;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode};
use bonfire_core::{Bonfire, Paths};
use bonfire_server::{AppState, AuthState, router};
use serde_json::{Value, json};
use tower::ServiceExt;

struct T {
    _dir: tempfile::TempDir,
    app: axum::Router,
    state: AppState,
    saves: std::path::PathBuf,
}

fn harness() -> T {
    let dir = tempfile::tempdir().unwrap();
    let saves = dir.path().join("saves");
    std::fs::create_dir_all(&saves).unwrap();
    std::fs::write(saves.join("a.sav"), b"hello").unwrap();
    let engine = Bonfire::open(Paths::rooted(&dir.path().join("bf"))).unwrap();
    let state = AppState { auth: std::sync::Arc::new(AuthState::new(&engine)), engine };
    T { app: router(state.clone()), state, _dir: dir, saves }
}

fn req(method: &str, uri: &str, local: bool, body: Option<Value>) -> axum::http::request::Builder {
    let peer: SocketAddr = if local { "127.0.0.1:5000" } else { "192.168.1.50:5000" }.parse().unwrap();
    let mut b =
        Request::builder().method(method).uri(uri).header("host", if local { "127.0.0.1:21465" } else { "nas:21465" });
    b = b.extension(ConnectInfo(peer));
    if body.is_some() {
        b = b.header("content-type", "application/json");
    }
    b
}

async fn send(
    app: &axum::Router,
    b: axum::http::request::Builder,
    body: Option<Value>,
) -> (StatusCode, Value, axum::http::HeaderMap) {
    let body = body.map_or_else(Body::empty, |v| Body::from(v.to_string()));
    let resp = app.clone().oneshot(b.body(body).unwrap()).await.unwrap();
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = axum::body::to_bytes(resp.into_body(), 1 << 24).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null), headers)
}

#[tokio::test]
async fn local_is_trusted_but_csrf_header_required() {
    let t = harness();
    let (s, _, _) = send(&t.app, req("GET", "/api/v1/games", true, None), None).await;
    assert_eq!(s, StatusCode::OK);
    let (s, _, _) = send(&t.app, req("POST", "/api/v1/backup-all", true, None), None).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _, _) = send(&t.app, req("POST", "/api/v1/backup-all", true, None).header("x-bonfire", "1"), None).await;
    assert_eq!(s, StatusCode::ACCEPTED);
}

#[tokio::test]
async fn remote_needs_login_and_rebinding_is_refused() {
    let t = harness();
    let (s, _, _) = send(&t.app, req("GET", "/api/v1/games", false, None), None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    // Loopback peer, but a foreign Host header (DNS rebinding).
    let peer: SocketAddr = "127.0.0.1:5000".parse().unwrap();
    let b = Request::builder().uri("/api/v1/games").header("host", "evil.example:21465").extension(ConnectInfo(peer));
    let (s, _, _) = send(&t.app, b, None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    // Two Host headers are ambiguous: refused.
    let b = req("GET", "/api/v1/games", true, None).header("host", "evil.example:21465");
    let (s, _, _) = send(&t.app, b, None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    // Same-host reverse proxy: not trusted either.
    let b = req("GET", "/api/v1/games", true, None).header("x-forwarded-for", "8.8.8.8");
    let (s, _, _) = send(&t.app, b, None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn remote_setup_needs_the_code_then_sessions_work() {
    let t = harness();
    let creds = json!({"username": "admin", "password": "correct horse"});
    let (s, _, _) = send(
        &t.app,
        req("POST", "/api/v1/auth/setup", false, Some(creds.clone())).header("x-bonfire", "1"),
        Some(creds),
    )
    .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let code = t.state.auth.setup_code().unwrap();
    let creds = json!({"username": "admin", "password": "correct horse", "setup_code": code});
    let (s, _, h) = send(
        &t.app,
        req("POST", "/api/v1/auth/setup", false, Some(creds.clone())).header("x-bonfire", "1"),
        Some(creds),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let cookie = h.get("set-cookie").unwrap().to_str().unwrap().split(';').next().unwrap().to_string();
    let (s, _, _) = send(&t.app, req("GET", "/api/v1/games", false, None).header("cookie", &cookie), None).await;
    assert_eq!(s, StatusCode::OK);
    let bad = json!({"username": "admin", "password": "nope"});
    let (s, _, _) = send(&t.app, req("POST", "/api/v1/auth/login", false, Some(bad.clone())), Some(bad)).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn backup_and_restore_over_http() {
    let t = harness();
    let src = json!({"name": "My saves", "path": t.saves, "sync_key": "Portable", "pair_key":"Profile"});
    let (s, game, _) =
        send(&t.app, req("POST", "/api/v1/sources", true, Some(src.clone())).header("x-bonfire", "1"), Some(src)).await;
    assert_eq!(s, StatusCode::OK, "{game}");
    let id = game["id"].as_i64().unwrap();
    let (s, out, _) = send(
        &t.app,
        req("POST", &format!("/api/v1/games/{id}/backup"), true, Some(json!({}))).header("x-bonfire", "1"),
        Some(json!({})),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(out["status"], "created");
    let bid = out["backup"]["id"].as_i64().unwrap();
    let (s, detail, _) = send(&t.app, req("GET", &format!("/api/v1/backups/{bid}"), true, None), None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(detail["archive"]["file_count"], 1);
    assert_eq!(game["key"], "custom:portable");
    let (status, plan, _) = send(
        &t.app,
        req("POST", &format!("/api/v1/backups/{bid}/restore-plan"), true, Some(json!({}))).header("x-bonfire", "1"),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{plan}");
    assert_eq!(plan, json!([{"original":t.saves,"destination":t.saves,"pair_key":"profile"}]));
    std::fs::write(t.saves.join("a.sav"), b"oops").unwrap();
    let body = json!({"safety_backup": false});
    let (s, r, _) = send(
        &t.app,
        req("POST", &format!("/api/v1/backups/{bid}/restore"), true, Some(body.clone())).header("x-bonfire", "1"),
        Some(body),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{r}");
    assert_eq!(std::fs::read(t.saves.join("a.sav")).unwrap(), b"hello");
}

#[tokio::test]
async fn hub_pairing_and_upload() {
    let t = harness();
    let mut c = t.state.engine.config();
    c.server.hub_enabled = true;
    t.state.engine.set_config(c).unwrap();
    let (_, code, _) =
        send(&t.app, req("POST", "/api/v1/hub/pairing-code", true, None).header("x-bonfire", "1"), None).await;
    let pair = json!({"code": code["code"], "device_id": "deck01", "device_name": "Steam Deck", "platform": "linux"});
    let (s, tok, _) =
        send(&t.app, req("POST", "/api/v1/hub/pair", false, Some(pair.clone())), Some(pair.clone())).await;
    assert_eq!(s, StatusCode::OK, "{tok}");
    let token = tok["token"].as_str().unwrap().to_string();
    // A code works once.
    let (s, _, _) = send(&t.app, req("POST", "/api/v1/hub/pair", false, Some(pair.clone())), Some(pair)).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    // Device tokens reach the hub endpoints, not the admin API.
    let (s, _, _) =
        send(&t.app, req("GET", "/api/v1/games", false, None).header("authorization", format!("Bearer {token}")), None)
            .await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);

    // Make an archive and upload it as the device.
    let arch = t.saves.parent().unwrap().join("up.bfr");
    bfr::port::build_backup(t.saves.clone(), arch.clone(), None, None, None, None, None, None).unwrap();
    let hash = bonfire_core::archive::file_hash(&arch).unwrap();
    let meta = json!({"game_key": "steam:374320", "title": "DARK SOULS III", "launcher": "steam", "created_at": "", "trigger": "exit", "file_hash": hash});
    let up = Request::builder()
        .method("POST")
        .uri("/api/v1/hub/backups")
        .header("host", "nas:21465")
        .header("authorization", format!("Bearer {token}"))
        .header("x-bonfire-meta", meta.to_string())
        .extension(ConnectInfo("192.168.1.9:4000".parse::<SocketAddr>().unwrap()))
        .body(Body::from(std::fs::read(&arch).unwrap()))
        .unwrap();
    let resp = t.app.clone().oneshot(up).await.unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let (s, list, _) = send(
        &t.app,
        req("GET", "/api/v1/hub/backups?game_key=steam:374320", false, None)
            .header("authorization", format!("Bearer {token}")),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["device_name"], "Steam Deck");
}

/// A family hub: each user sees only their own games and backups, devices pair into the
/// account that made the code, and members can't touch the machine.
#[tokio::test]
async fn users_are_isolated() {
    let t = harness();
    let mut c = t.state.engine.config();
    c.server.hub_enabled = true;
    t.state.engine.set_config(c).unwrap();
    let local = |m: &str, u: &str| req(m, u, true, None).header("x-bonfire", "1");

    // The owner (this machine) adds a custom game and a member account.
    let src = json!({"name": "Owner game", "path": t.saves.to_string_lossy()});
    let (s, owner_game, _) =
        send(&t.app, local("POST", "/api/v1/sources").header("content-type", "application/json"), Some(src)).await;
    assert_eq!(s, StatusCode::OK, "{owner_game}");
    let mom = json!({"username": "mom", "password": "hunter22!", "display_name": "Mom"});
    let (s, u, _) =
        send(&t.app, local("POST", "/api/v1/users").header("content-type", "application/json"), Some(mom)).await;
    assert_eq!(s, StatusCode::OK, "{u}");

    // Mom signs in from her laptop.
    let creds = json!({"username": "mom", "password": "hunter22!"});
    let (s, _, h) = send(&t.app, req("POST", "/api/v1/auth/login", false, Some(creds.clone())), Some(creds)).await;
    assert_eq!(s, StatusCode::OK);
    let cookie = h.get("set-cookie").unwrap().to_str().unwrap().split(';').next().unwrap().to_string();
    let as_mom = |m: &str, u: &str| req(m, u, false, None).header("cookie", cookie.clone()).header("x-bonfire", "1");

    let (_, games, _) = send(&t.app, as_mom("GET", "/api/v1/games"), None).await;
    assert_eq!(games.as_array().unwrap().len(), 0, "members don't see the owner's games");
    let gid = owner_game["id"].as_i64().unwrap();
    let (s, _, _) = send(&t.app, as_mom("GET", &format!("/api/v1/games/{gid}")), None).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    for (m, u) in
        [("GET", "/api/v1/settings"), ("POST", "/api/v1/scan"), ("GET", "/api/v1/users"), ("GET", "/api/v1/fs/browse")]
    {
        let (s, _, _) = send(&t.app, as_mom(m, u), None).await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{m} {u}");
    }

    // Her own pairing code puts her Steam Deck in her account.
    let (_, code, _) = send(&t.app, as_mom("POST", "/api/v1/hub/pairing-code"), None).await;
    let pair = json!({"code": code["code"], "device_id": "momdeck", "device_name": "Mom's Deck"});
    let (s, tok, _) = send(&t.app, req("POST", "/api/v1/hub/pair", false, Some(pair.clone())), Some(pair)).await;
    assert_eq!(s, StatusCode::OK, "{tok}");
    assert_eq!(tok["user"], "Mom");
    let token = tok["token"].as_str().unwrap().to_string();
    let arch = t.saves.parent().unwrap().join("mom.bfr");
    bfr::port::build_backup(t.saves.clone(), arch.clone(), None, None, None, None, None, None).unwrap();
    let meta = json!({"game_key": "steam:620", "title": "Portal 2", "launcher": "steam", "created_at": "", "trigger": "exit", "file_hash": ""});
    let up = Request::builder()
        .method("POST")
        .uri("/api/v1/hub/backups")
        .header("host", "nas:21465")
        .header("authorization", format!("Bearer {token}"))
        .header("x-bonfire-meta", meta.to_string())
        .extension(ConnectInfo("192.168.1.9:4000".parse::<SocketAddr>().unwrap()))
        .body(Body::from(std::fs::read(&arch).unwrap()))
        .unwrap();
    assert_eq!(t.app.clone().oneshot(up).await.unwrap().status(), StatusCode::CREATED);

    let (_, games, _) = send(&t.app, as_mom("GET", "/api/v1/games"), None).await;
    assert_eq!(games.as_array().unwrap().len(), 1);
    assert_eq!(games[0]["title"], "Portal 2");
    let (_, backups, _) = send(&t.app, as_mom("GET", "/api/v1/backups"), None).await;
    let bid = backups[0]["id"].as_i64().unwrap();
    // Members can't restore onto the hub's disk.
    let (s, _, _) = send(&t.app, as_mom("POST", &format!("/api/v1/backups/{bid}/restore")), None).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    // The owner's library is unchanged; the owner can still see Mom's backup as an admin.
    let (_, games, _) = send(&t.app, local("GET", "/api/v1/games"), None).await;
    assert_eq!(games.as_array().unwrap().len(), 1);
    assert_eq!(games[0]["title"], "Owner game");
    let (s, _, _) = send(&t.app, local("GET", &format!("/api/v1/backups/{bid}")), None).await;
    assert_eq!(s, StatusCode::OK);

    // Invites: a friend joins on their own.
    let (_, inv, _) =
        send(&t.app, local("POST", "/api/v1/invites").header("content-type", "application/json"), Some(json!({})))
            .await;
    let join =
        json!({"invite": inv["code"], "username": "friend", "password": "praise the sun", "display_name": "Solaire"});
    let (s, _, _) = send(
        &t.app,
        req("POST", "/api/v1/auth/join", false, Some(join.clone())).header("x-bonfire", "1"),
        Some(join.clone()),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let (s, _, _) =
        send(&t.app, req("POST", "/api/v1/auth/join", false, Some(join.clone())).header("x-bonfire", "1"), Some(join))
            .await;
    assert_eq!(s, StatusCode::UNAUTHORIZED, "an invite works once");
}

#[tokio::test]
async fn notification_read_position_is_persistent_scoped_and_monotonic() {
    let t = harness();
    let e = &t.state.engine;
    let other = e.db.create_user("test-user", "fake", "user", "Other").unwrap();
    let a = e.db.log(Some(e.owner), "success", "backup", None, "first", &json!({})).unwrap();
    let b = e.db.log(None, "warning", "disk", None, "global", &json!({})).unwrap();
    let c = e.db.log(Some(other), "error", "sync", None, "private", &json!({})).unwrap();
    for _ in 0..205 {
        e.db.log(None, "info", "system", None, "unrelated", &json!({})).unwrap();
    }
    let path = "/api/v1/notifications";
    let (s, inbox, _) = send(&t.app, req("GET", path, true, None), None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(inbox["through"], 0);
    assert_eq!(inbox["events"][0]["id"], b.id);
    assert!(inbox["events"].as_array().unwrap().iter().all(|ev| ev["id"] != c.id));
    for id in [b.id, a.id, c.id] {
        let mark = json!({"through":id});
        let (s, out, _) =
            send(&t.app, req("PUT", path, true, Some(mark.clone())).header("x-bonfire", "1"), Some(mark)).await;
        if id == c.id {
            assert_eq!(s, StatusCode::NOT_FOUND);
        } else {
            assert_eq!(s, StatusCode::OK);
            assert_eq!(out["through"], b.id);
        }
    }
    let (_, inbox, _) = send(&t.app, req("GET", path, true, None), None).await;
    assert_eq!(inbox["through"], b.id);
    let (_, badge, _) = send(&t.app, req("GET", "/api/v1/notifications?count_only=true", true, None), None).await;
    assert_eq!(badge, json!({"unread":0}));
    assert!(e.db.meta(&format!("notifications_read:{other}")).unwrap().is_none());
}

#[tokio::test]
async fn source_browser_lists_files_only_when_requested() {
    let t = harness();
    std::fs::write(t.saves.join(".hidden"), "hidden").unwrap();
    std::fs::create_dir(t.saves.join("profile")).unwrap();
    let path = t.saves.to_string_lossy().replace('\\', "/").replace(' ', "%20");
    for (query, expected) in [("", 0), ("&files=true", 1), ("&files=true&hidden=true", 2)] {
        let uri = format!("/api/v1/fs/browse?path={path}{query}");
        let (s, listing, _) = send(&t.app, req("GET", &uri, true, None), None).await;
        assert_eq!(s, StatusCode::OK, "{listing}");
        assert_eq!(listing["dirs"][0]["name"], "profile");
        assert_eq!(listing["files"].as_array().unwrap().len(), expected);
    }
}
