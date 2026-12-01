//! A demo install for screenshots and trying the companion without touching real saves:
//! `cargo run -p bonfire-desk --example demo -- /tmp/bonfire-demo`, then
//! `BONFIRE_CONFIG_DIR=/tmp/bonfire-demo/config BONFIRE_DATA_DIR=/tmp/bonfire-demo/data bonfire-desk --panel`.

use std::path::{Path, PathBuf};

use bonfire_core::model::{Detected, Launcher, Origin, SaveCandidate};
use bonfire_core::{Bonfire, Paths};

fn saves(root: &Path, name: &str, content: &str) -> PathBuf {
    let d = root.join("demo-saves").join(name);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("slot0.sav"), content).unwrap();
    d
}

fn game(engine: &Bonfire, key: &str, title: &str, launcher: Launcher, dir: &Path) -> i64 {
    let d = Detected {
        key: key.into(),
        title: title.into(),
        launcher: Some(launcher),
        platform: "linux".into(),
        saves: vec![SaveCandidate { path: dir.to_path_buf(), origin: Origin::Launcher, tags: vec!["save".into()] }],
        ..Detected::default()
    };
    let (id, _) = engine.db.upsert_detected(engine.owner, &d, true).unwrap();
    engine.db.set_scanned_locations(id, &d.saves).unwrap();
    id
}

#[tokio::main(flavor = "multi_thread")]
async fn main() {
    let home = PathBuf::from(std::env::args().nth(1).expect("usage: demo <folder>"));
    let _ = std::fs::remove_dir_all(&home);
    let engine = Bonfire::open(Paths::rooted(&home)).unwrap();
    let mut c = engine.config();
    c.general.device_name = "Desktop PC".into();
    c.server.hub_enabled = true;
    c.scan.on_startup = false;
    c.backup.auto_on_change = false;
    c.backup.auto_on_exit = false;
    c.art.enabled = false;
    c.maintenance.protondb = false;
    engine.set_config(c).unwrap();

    let ds3 = game(&engine, "steam:374320", "DARK SOULS III", Launcher::Steam, &saves(&home, "ds3", "ashen one"));
    let er = game(&engine, "steam:1245620", "ELDEN RING", Launcher::Steam, &saves(&home, "er", "tarnished"));
    let sm = game(
        &engine,
        "emu:retroarch:super-metroid",
        "Super Metroid (RetroArch)",
        Launcher::Emulator,
        &saves(&home, "sm", "samus"),
    );
    let _hk = game(&engine, "steam:367520", "Hollow Knight", Launcher::Steam, &saves(&home, "hk", "knight"));
    for id in [ds3, er, sm] {
        engine.backup_game(id, "manual", false).await.unwrap();
    }
    // A checkpoint, and saves changed since the last backup.
    engine.checkpoint(Some(ds3), "Before the Nameless King").await.unwrap();
    std::fs::write(home.join("demo-saves/sm/slot0.sav"), "samus, more missiles").unwrap();

    // The Steam Deck played ELDEN RING without the PC's latest progress: a conflict.
    std::fs::write(home.join("demo-saves/er/slot0.sav"), "tarnished, elden lord").unwrap();
    engine.backup_game(er, "exit", false).await.unwrap();
    let deck = home.join("deck-er");
    std::fs::create_dir_all(&deck).unwrap();
    std::fs::write(deck.join("slot0.sav"), "tarnished on the deck").unwrap();
    let out = home.join("deck-er.bfr");
    bonfire_core::archive::build(bonfire_core::archive::BuildSpec {
        roots: std::slice::from_ref(&deck),
        output: &out,
        algorithm: "zstd",
        level: 3,
        source: serde_json::json!({"kind": "game"}),
        owner: serde_json::json!({}),
        include: &[],
        exclude: &[],
        staging: &home.join("stage"),
    })
    .unwrap();
    let cache = bonfire_core::manifest::HashCache::default();
    let files = bonfire_core::manifest::collect(std::slice::from_ref(&deck), &[], &[], &cache).unwrap();
    let er_first = engine.db.backups(None, Some(er), 10).unwrap().last().unwrap().sync_hash.clone();
    let mut meta = bonfire_core::hub::UploadMeta::of(
        &engine.db.backup(engine.db.backups(None, Some(er), 1).unwrap()[0].id).unwrap(),
        "steam",
    );
    meta.created_at = bonfire_core::util::now_iso();
    meta.file_hash = String::new();
    meta.sync_hash = bonfire_core::manifest::sync_hash(&files, &[deck]);
    meta.parent_hash = er_first;
    meta.data_hash = bonfire_core::manifest::data_hash(&files);
    engine.db.upsert_device("deck0001", "Steam Deck", "linux", false, engine.owner).unwrap();
    bonfire_core::hub::ingest(&engine, engine.owner, &out, &meta, "deck0001", "device").unwrap();
    bonfire_core::sync::check(&engine).await.unwrap();

    // Two games a later scan found.
    engine.db.set_meta("first_scan_done", "1").unwrap();
    engine.db.set_meta("new_games_seen_at", "2000-01-01T00:00:00Z").unwrap();
    engine.ack_new_games().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1100));
    game(&engine, "steam:504230", "Celeste", Launcher::Steam, &saves(&home, "celeste", "strawberry"));
    game(&engine, "heroic:gog:1207658924", "Hades", Launcher::Heroic, &saves(&home, "hades", "zagreus"));
    engine.log("info", "play", Some(sm), "Super Metroid (RetroArch) closed after 42 min", serde_json::json!({}));
    println!("Demo install ready in {}", home.display());
}
