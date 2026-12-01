//! End-to-end engine behavior on a throwaway install: custom source, backup, unchanged
//! skip, retention, restore with a safety backup.

use bonfire_core::engine::{CustomSource, RestoreOptions};
use bonfire_core::{Bonfire, Paths};

fn setup() -> (tempfile::TempDir, std::sync::Arc<Bonfire>, std::path::PathBuf) {
    let t = tempfile::tempdir().unwrap();
    let saves = t.path().join("game-saves");
    std::fs::create_dir_all(saves.join("slot1")).unwrap();
    std::fs::write(saves.join("slot1/save.dat"), b"level 1").unwrap();
    std::fs::write(saves.join("options.ini"), b"vsync=1").unwrap();
    let engine = Bonfire::open(Paths::rooted(&t.path().join("bonfire"))).unwrap();
    let mut c = engine.config();
    c.backup.keep_last = 2;
    engine.set_config(c).unwrap();
    (t, engine, saves)
}

#[tokio::test]
async fn backup_skip_retention_restore() {
    let (_t, engine, saves) = setup();
    let game = engine
        .add_custom_source(&CustomSource {
            name: "Emu saves".into(),
            path: saves.to_string_lossy().into(),
            include: vec![],
            exclude: vec![],
        })
        .unwrap();

    let first = engine.backup_game(game.id, "manual", false).await.unwrap();
    assert_eq!(first.status, "created", "{}", first.message);
    let again = engine.backup_game(game.id, "manual", false).await.unwrap();
    assert_eq!(again.status, "unchanged");

    // Three more changed backups: retention keeps the newest two.
    for i in 2..5 {
        std::fs::write(saves.join("slot1/save.dat"), format!("level {i}")).unwrap();
        let o = engine.backup_game(game.id, "manual", false).await.unwrap();
        assert_eq!(o.status, "created");
    }
    let backups = engine.db.backups(None, Some(game.id), 100).unwrap();
    assert_eq!(backups.len(), 2);
    let latest = &backups[0];
    assert!(engine.verify_backup(latest.id).await.unwrap().ok);

    // Break the save, restore the latest: content returns, a safety backup is made first.
    std::fs::write(saves.join("slot1/save.dat"), b"CORRUPTED").unwrap();
    let out = engine.restore(latest.id, RestoreOptions::default()).await.unwrap();
    assert_eq!(std::fs::read_to_string(saves.join("slot1/save.dat")).unwrap(), "level 4");
    assert!(out.safety_backup_id.is_some());
    assert_eq!(out.restored_files, 2);

    // Restore into another folder.
    let elsewhere = saves.parent().unwrap().join("copy");
    engine
        .restore(latest.id, RestoreOptions { target: Some(elsewhere.to_string_lossy().into()), ..Default::default() })
        .await
        .unwrap();
    assert_eq!(std::fs::read_to_string(elsewhere.join("options.ini")).unwrap(), "vsync=1");
}

#[tokio::test]
async fn no_saves_is_reported_not_an_error() {
    let (_t, engine, saves) = setup();
    let game = engine
        .add_custom_source(&CustomSource {
            name: "Gone".into(),
            path: saves.join("missing").to_string_lossy().into(),
            include: vec![],
            exclude: vec![],
        })
        .unwrap();
    let o = engine.backup_game(game.id, "manual", false).await.unwrap();
    assert_eq!(o.status, "no_saves");
}

/// Games rewrite saves with identical bytes (new mtimes): no new backup, and the live diff
/// shows exactly what changed; while a game runs, automatic backups wait.
#[tokio::test]
async fn identical_rewrites_are_deduped_and_play_holds_backups() {
    let (_t, engine, saves) = setup();
    let game = engine
        .add_custom_source(&CustomSource {
            name: "Souls".into(),
            path: saves.to_string_lossy().into(),
            include: vec![],
            exclude: vec![],
        })
        .unwrap();
    assert_eq!(engine.backup_game(game.id, "manual", false).await.unwrap().status, "created");

    // Same bytes, new modification time.
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(saves.join("slot1/save.dat"), b"level 1").unwrap();
    let o = engine.backup_game(game.id, "change", false).await.unwrap();
    assert_eq!(o.status, "unchanged", "{}", o.message);
    assert_eq!(engine.game(game.id).unwrap().status, "protected");

    // A real change shows up file by file before it is backed up.
    std::fs::write(saves.join("slot1/save.dat"), b"level 2 - boss down").unwrap();
    std::fs::write(saves.join("slot2.dat"), b"new slot").unwrap();
    let c = engine.changes(game.id).unwrap();
    assert_eq!((c.diff.added, c.diff.modified, c.diff.removed), (1, 1, 0), "{:?}", c.diff.changes);
    assert!(!c.approximate);

    // Cooldown: the last backup was just now.
    assert!(engine.hold_reason(game.id, "change").is_some_and(|r| r.contains("cooling down")));
    // Playing: held until the game exits; exit and manual backups are never held.
    let mut cfg = engine.config();
    cfg.backup.cooldown_minutes = 0;
    engine.set_config(cfg).unwrap();
    assert!(engine.hold_reason(game.id, "change").is_none());
    engine.game_started(game.id);
    assert!(engine.hold_reason(game.id, "change").is_some_and(|r| r.contains("running")));
    assert!(engine.hold_reason(game.id, "exit").is_none());
    engine.game_stopped(game.id);
    assert!(engine.hold_reason(game.id, "change").is_none());
    assert_eq!(engine.db.sessions(game.id, 10).unwrap().len(), 1);

    let b = engine.backup_game(game.id, "exit", false).await.unwrap();
    assert_eq!(b.status, "created");
    let backups = engine.db.backups(None, Some(game.id), 10).unwrap();
    let d = engine.compare_backups(backups[1].id, backups[0].id).unwrap();
    assert_eq!((d.added, d.modified), (1, 1));
    assert_eq!(engine.db.backup_files(backups[0].id).unwrap().len(), 3);
}

#[tokio::test]
async fn database_snapshot_and_integrity() {
    let (_t, engine, _saves) = setup();
    assert_eq!(engine.db.integrity_check().unwrap(), "ok");
    let p = bonfire_core::watch::db_snapshot(&engine, 3).unwrap().expect("a snapshot today");
    let copy = bonfire_core::store::Db::open(&p).unwrap();
    assert_eq!(copy.meta("schema_version").unwrap().as_deref(), Some("2"));
    // Once a day.
    assert!(bonfire_core::watch::db_snapshot(&engine, 3).unwrap().is_none());
}
