//! Devices and hubs talking over real HTTP: "restore to my device", end-to-end encrypted
//! uploads, newer-save detection through a hub, and hub-to-hub replication.

use std::net::SocketAddr;
use std::sync::Arc;

use bonfire_core::engine::CustomSource;
use bonfire_core::{Bonfire, Paths};
use serde_json::{Value, json};

struct Node {
    _dir: tempfile::TempDir,
    engine: Arc<Bonfire>,
    url: String,
    saves: std::path::PathBuf,
    game: i64,
}

async fn node(hub: bool, content: &[u8]) -> Node {
    let dir = tempfile::tempdir().unwrap();
    let saves = dir.path().join("saves");
    std::fs::create_dir_all(&saves).unwrap();
    std::fs::write(saves.join("slot.sav"), content).unwrap();
    let engine = Bonfire::open(Paths::rooted(&dir.path().join("bf"))).unwrap();
    let mut c = engine.config();
    c.server.hub_enabled = hub;
    engine.set_config(c).unwrap();
    let game = engine
        .add_custom_source(&CustomSource {
            name: "Souls".into(),
            path: saves.to_string_lossy().into(),
            include: vec![],
            exclude: vec![],
        })
        .unwrap()
        .id;
    let (addr, _h) = bonfire_server::bind(engine.clone(), SocketAddr::from(([127, 0, 0, 1], 0))).await.unwrap();
    Node { _dir: dir, engine, url: format!("http://127.0.0.1:{}", addr.port()), saves, game }
}

async fn pair(device: &Node, hub: &Node) {
    let code = format!("C{}", &uuid_like()[..5]).to_uppercase();
    let exp = bonfire_core::util::iso(time::OffsetDateTime::now_utc() + time::Duration::minutes(5));
    hub.engine.db.create_pairing_code(&code, hub.engine.owner, &exp).unwrap();
    bonfire_core::hub::pair(&device.engine, &hub.url, &code).await.unwrap();
}

fn uuid_like() -> String {
    format!("{:x}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos())
        .chars()
        .rev()
        .collect()
}

async fn post(url: &str, body: Value) -> (u16, Value) {
    let r = reqwest::Client::new().post(url).header("x-bonfire", "1").json(&body).send().await.unwrap();
    let s = r.status().as_u16();
    (s, r.json().await.unwrap_or(Value::Null))
}

#[tokio::test(flavor = "multi_thread")]
async fn restore_requested_from_the_hub_runs_on_the_device() {
    let hub = node(true, b"hub").await;
    let dev = node(false, b"level 9").await;
    pair(&dev, &hub).await;
    let made = dev.engine.backup_game(dev.game, "manual", false).await.unwrap().backup.unwrap();
    let hub_id = bonfire_core::hub::upload_backup(&dev.engine, made.id).await.unwrap();
    std::fs::write(dev.saves.join("slot.sav"), b"broken").unwrap();

    let (s, cmd) =
        post(&format!("{}/api/v1/backups/{hub_id}/push-restore", hub.url), json!({"device_id": dev.engine.device_id}))
            .await;
    assert_eq!(s, 200, "{cmd}");
    assert_eq!(cmd["status"], "pending");

    assert_eq!(bonfire_core::hub::run_commands(&dev.engine).await.unwrap(), 1);
    assert_eq!(std::fs::read(dev.saves.join("slot.sav")).unwrap(), b"level 9");
    let cmds = hub.engine.db.commands(None, 10).unwrap();
    assert_eq!(cmds[0].status, "done");
    // Nothing left to do.
    assert_eq!(bonfire_core::hub::run_commands(&dev.engine).await.unwrap(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn encrypted_uploads_are_readable_only_with_the_passphrase() {
    let hub = node(true, b"hub").await;
    let laptop = node(false, b"secret save").await;
    pair(&laptop, &hub).await;
    bonfire_core::hub::set_passphrase(&laptop.engine, "correct horse battery").await.unwrap();
    let made = laptop.engine.backup_game(laptop.game, "manual", false).await.unwrap().backup.unwrap();
    let hub_id = bonfire_core::hub::upload_backup(&laptop.engine, made.id).await.unwrap();
    let on_hub = hub.engine.db.backup(hub_id).unwrap();
    assert!(on_hub.encrypted);
    assert!(bonfire_core::crypto::is_encrypted(std::path::Path::new(&on_hub.path)));
    assert!(!std::fs::read(&on_hub.path).unwrap().windows(11).any(|w| w == b"secret save"));

    // A second device of the same person: without the passphrase it cannot open it...
    let deck = node(false, b"old").await;
    pair(&deck, &hub).await;
    let err = bonfire_core::hub::download(&deck.engine, hub_id).await.unwrap_err();
    assert!(err.to_string().contains("passphrase"), "{err}");
    // ...with it, it can (and the copy here is plain).
    bonfire_core::hub::set_passphrase(&deck.engine, "correct horse battery").await.unwrap();
    let local = bonfire_core::hub::download(&deck.engine, hub_id).await.unwrap();
    let b = deck.engine.db.backup(local).unwrap();
    assert!(!b.encrypted);
    deck.engine.restore(local, Default::default()).await.unwrap();
    assert_eq!(std::fs::read(deck.saves.join("slot.sav")).unwrap(), b"secret save");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_newer_save_on_another_device_is_found_through_the_hub() {
    let hub = node(true, b"hub").await;
    let pc = node(false, b"start").await;
    let deck = node(false, b"start").await;
    pair(&pc, &hub).await;
    pair(&deck, &hub).await;
    // Same game key on both devices (both are custom "Souls").
    let b = pc.engine.backup_game(pc.game, "manual", false).await.unwrap().backup.unwrap();
    bonfire_core::hub::upload_backup(&pc.engine, b.id).await.unwrap();
    let b = deck.engine.backup_game(deck.game, "manual", false).await.unwrap().backup.unwrap();
    bonfire_core::hub::upload_backup(&deck.engine, b.id).await.unwrap();
    assert_eq!(bonfire_core::sync::check(&pc.engine).await.unwrap(), (0, 0), "same saves on both");

    // The Deck plays on.
    std::fs::write(deck.saves.join("slot.sav"), b"deck progress").unwrap();
    let b = deck.engine.backup_game(deck.game, "exit", false).await.unwrap().backup.unwrap();
    bonfire_core::hub::upload_backup(&deck.engine, b.id).await.unwrap();
    assert_eq!(bonfire_core::sync::check(&pc.engine).await.unwrap(), (1, 0));
    bonfire_core::sync::resolve(&pc.engine, pc.game, bonfire_core::sync::Resolution::UseRemote).await.unwrap();
    assert_eq!(std::fs::read(pc.saves.join("slot.sav")).unwrap(), b"deck progress");
    assert_eq!(bonfire_core::sync::check(&pc.engine).await.unwrap(), (0, 0));
}

#[tokio::test(flavor = "multi_thread")]
async fn hubs_replicate_both_ways_without_sending_twice() {
    let a = node(true, b"a saves").await;
    let b = node(true, b"b saves").await;
    a.engine.backup_game(a.game, "manual", false).await.unwrap();
    let (token, prefix) = bonfire_server::new_token();
    b.engine.db.create_token(b.engine.owner, "peer a", &prefix, &bonfire_server::sha256_hex(&token), None).unwrap();
    let peer_id = a.engine.db.create_peer("B", &b.url, &token, "both", 60).unwrap();
    let peer = a.engine.db.peer(peer_id).unwrap();

    let r = bonfire_core::replicate::sync_peer(&a.engine, &peer).await.unwrap();
    assert_eq!((r["pushed"].as_u64(), r["pulled"].as_u64()), (Some(1), Some(0)), "{r}");
    let on_b = b.engine.db.backups(None, None, 10).unwrap();
    assert_eq!(on_b.len(), 1);
    assert_eq!(on_b[0].origin_hub, a.engine.device_id);

    // B backs up its own game; A pulls it and sends nothing back.
    b.engine.backup_game(b.game, "manual", false).await.unwrap();
    let r = bonfire_core::replicate::sync_peer(&a.engine, &peer).await.unwrap();
    assert_eq!((r["pushed"].as_u64(), r["pulled"].as_u64()), (Some(0), Some(1)), "{r}");
    let r = bonfire_core::replicate::sync_peer(&a.engine, &peer).await.unwrap();
    assert_eq!((r["pushed"].as_u64(), r["pulled"].as_u64()), (Some(0), Some(0)), "{r}");
    // Replicated copies are readable and verify.
    for x in a.engine.db.backups(None, None, 10).unwrap() {
        assert!(a.engine.verify_backup(x.id).await.unwrap().ok);
    }
}
