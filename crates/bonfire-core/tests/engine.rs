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
    assert_eq!(copy.meta("schema_version").unwrap().as_deref(), Some("4"));
    // Once a day.
    assert!(bonfire_core::watch::db_snapshot(&engine, 3).unwrap().is_none());
}

fn custom(name: &str, path: &std::path::Path) -> CustomSource {
    CustomSource { name: name.into(), path: path.to_string_lossy().into(), include: vec![], exclude: vec![] }
}

#[tokio::test]
async fn safety_copy_does_not_prune_the_requested_snapshot() {
    let (_t, e, saves) = setup();
    let mut cfg = e.config();
    cfg.backup.keep_last = 1;
    e.set_config(cfg).unwrap();
    let id = e.add_custom_source(&custom("Game", &saves)).unwrap().id;
    let b = e.backup_game(id, "manual", false).await.unwrap().backup.unwrap();
    std::fs::write(saves.join("options.ini"), "new").unwrap();
    let restored = e.restore(b.id, RestoreOptions::default()).await.unwrap();
    assert!(restored.safety_backup_id.is_some());
    assert!(e.verify_backup(b.id).await.unwrap().ok);
    assert_eq!(std::fs::read(saves.join("options.ini")).unwrap(), b"vsync=1");
    assert!(e.status().restoring.is_empty());
    std::fs::write(&b.path, "damaged").unwrap();
    std::fs::write(saves.join("options.ini"), "untouched").unwrap();
    assert!(e.restore(b.id, RestoreOptions::default()).await.is_err());
    assert_eq!(std::fs::read(saves.join("options.ini")).unwrap(), b"untouched");
    assert_eq!(e.db.backup(b.id).unwrap().status, "corrupt");
}

#[tokio::test]
async fn portable_pairings_round_trip_between_installs() {
    let (t, a, profile) = setup();
    let state = t.path().join("a-states");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(state.join("options.ini"), "state").unwrap();
    let game = a.add_paired_source(&custom("Desktop", &profile), "my-game", "Profile").unwrap();
    a.add_location(game.id, state.to_str().unwrap()).unwrap();
    let l = a.db.locations(game.id).unwrap().into_iter().find(|l| l.path == state.to_string_lossy()).unwrap();
    let before = a.backup_game(game.id, "manual", false).await.unwrap().backup.unwrap();
    assert!(a.db.set_location_pair(game.id, l.id, "profile").is_err());
    a.db.set_location_pair(game.id, l.id, "states").unwrap();
    let snapshot = a.backup_game(game.id, "manual", false).await.unwrap();
    assert_eq!(snapshot.status, "created");
    let backup = snapshot.backup.unwrap();
    assert_ne!(backup.sync_hash, before.sync_hash);
    let b = Bonfire::open(Paths::rooted(&t.path().join("portable"))).unwrap();
    let local = t.path().join("b-profile");
    let second = t.path().join("z-states");
    let local_game = b.add_paired_source(&custom("Deck", &local), &game.key, "profile").unwrap();
    let meta = bonfire_core::hub::UploadMeta::of(&backup, "custom");
    b.db.upsert_device(&a.device_id, "PC", "windows", false, b.owner).unwrap();
    let id = bonfire_core::hub::ingest(&b, b.owner, std::path::Path::new(&backup.path), &meta, &a.device_id, "device")
        .unwrap();
    std::fs::write(profile.join("options.ini"), "do not touch").unwrap();
    assert!(b.restore(id, RestoreOptions::default()).await.is_err());
    assert!(!local.exists());
    b.add_location(local_game.id, second.to_str().unwrap()).unwrap();
    let l = b.db.locations(local_game.id).unwrap().into_iter().find(|l| l.pair_key.is_empty()).unwrap();
    b.db.set_location_pair(local_game.id, l.id, "states").unwrap();
    let restored = b.restore(id, RestoreOptions::default()).await.unwrap();
    assert_eq!(restored.restored_files, 3);
    assert_eq!(std::fs::read(local.join("options.ini")).unwrap(), b"vsync=1");
    assert_eq!(std::fs::read(second.join("options.ini")).unwrap(), b"state");
    assert_eq!(std::fs::read(profile.join("options.ini")).unwrap(), b"do not touch");
    let local_copy = b.backup_game(local_game.id, "manual", false).await.unwrap().backup.unwrap();
    assert_eq!(backup.sync_hash, local_copy.sync_hash);
    b.db.set_location_enabled(local_game.id, l.id, false).unwrap();
    assert!(b.restore(id, RestoreOptions::default()).await.is_err());
}

#[tokio::test]
async fn empty_selection_and_recursion_are_rejected() {
    let (t, e, saves) = setup();
    assert!(e.add_custom_source(&custom("Recursive", t.path())).is_err());
    let mut spec = custom("Filtered", &saves);
    spec.include = vec!["*.xyz".into()];
    let game = e.add_custom_source(&spec).unwrap();
    assert_eq!(e.backup_game(game.id, "manual", false).await.unwrap().status, "no_saves");
    let id = e.add_custom_source(&custom("Single file", &saves.join("options.ini"))).unwrap().id;
    let snapshot = e.backup_game(id, "manual", false).await.unwrap().backup.unwrap();
    std::fs::write(saves.join("options.ini"), "new").unwrap();
    assert!(e.restore(snapshot.id, RestoreOptions { files: Some(vec![]), ..Default::default() }).await.is_err());
    assert_eq!(std::fs::read(saves.join("options.ini")).unwrap(), b"new");
    e.restore(snapshot.id, RestoreOptions::default()).await.unwrap();
    assert_eq!(std::fs::read(saves.join("options.ini")).unwrap(), b"vsync=1");
}

#[tokio::test]
async fn restore_never_overwrites_saves_outside_the_safety_copy() {
    let (t, engine, saves) = setup();
    let game = engine.add_custom_source(&custom("Filtered", &saves)).unwrap();
    let snapshot = engine.backup_game(game.id, "manual", false).await.unwrap().backup.unwrap();
    std::fs::write(saves.join("options.ini"), "new").unwrap();
    std::fs::write(saves.join("slot1/save.dat"), "level 2").unwrap();
    let patch = bonfire_core::store::GamePatch { exclude: Some(vec!["options.ini".into()]), ..Default::default() };
    engine.patch_game(game.id, &patch).unwrap();
    let err = engine.restore(snapshot.id, RestoreOptions::default()).await.unwrap_err();
    assert!(err.to_string().contains("options.ini"), "{err}");
    assert_eq!(std::fs::read(saves.join("options.ini")).unwrap(), b"new");
    assert_eq!(std::fs::read(saves.join("slot1/save.dat")).unwrap(), b"level 2");
    let export =
        || RestoreOptions { target: Some(t.path().join("exports").to_string_lossy().into()), ..Default::default() };
    engine.restore(snapshot.id, export()).await.unwrap();
    assert!(engine.restore(snapshot.id, export()).await.is_err());
}

#[tokio::test]
async fn a_portable_file_can_have_a_different_name_on_the_other_device() {
    let (t, pc, saves) = setup();
    let g = pc.add_paired_source(&custom("PC", &saves.join("options.ini")), "portable", "slot").unwrap();
    let source = pc.backup_game(g.id, "manual", false).await.unwrap().backup.unwrap();
    let other = Bonfire::open(Paths::rooted(&t.path().join("other"))).unwrap();
    let target = t.path().join("new-profile/player.cfg");
    let local = other.add_paired_source(&custom("Handheld", &target), &g.key, "slot").unwrap();
    other.db.upsert_device(&pc.device_id, "PC", "windows", false, other.owner).unwrap();
    let id = bonfire_core::hub::ingest(
        &other,
        other.owner,
        std::path::Path::new(&source.path),
        &bonfire_core::hub::UploadMeta::of(&source, "custom"),
        &pc.device_id,
        "device",
    )
    .unwrap();
    other.restore(id, RestoreOptions::default()).await.unwrap();
    assert_eq!(std::fs::read(&target).unwrap(), b"vsync=1");
    let mirrored = other.backup_game(local.id, "manual", false).await.unwrap().backup.unwrap();
    assert_eq!(mirrored.sync_hash, source.sync_hash);
    assert!(!other.db.locations(local.id).unwrap()[0].is_dir);
}

#[tokio::test]
async fn pcsx2_redirected_cards_and_state_only_game_are_recoverable() {
    let (tmp, engine, _) = setup();
    let base = tmp.path().join("portable");
    let cards = tmp.path().join("Shared cards");
    let states = base.join("Custom states");
    let external = tmp.path().join("external.ps2");
    for dir in [&base.join("inis"), &states, &cards] {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::write(
        base.join("inis/PCSX2.ini"),
        format!(
            "[Folders]\nMemoryCards = {}\nSavestates = Custom states\n[MemoryCards]\nSlot2_Filename = {}",
            cards.display(),
            external.display()
        ),
    )
    .unwrap();
    let state = states.join("SLUS-21005 (F00DCAFE).01.p2s");
    std::fs::write(&state, b"level 4").unwrap();
    std::fs::write(&external, b"card").unwrap();
    std::fs::write(cards.join("Mcd001.ps2"), b"raw").unwrap();
    let split = bonfire_core::scan::emusplit::pcsx2(&base);
    assert_eq!(split.rest.len(), 2);
    assert!(split.rest.contains(&external));
    let detected = &split.titles[0];
    let (id, _) = engine.db.upsert_detected(engine.owner, detected, true).unwrap();
    engine.db.set_scanned_locations(id, &detected.saves).unwrap();
    let b = engine.backup_game(id, "manual", false).await.unwrap().backup.unwrap();
    assert!(engine.verify_backup(b.id).await.unwrap().ok);
    std::fs::remove_file(&state).unwrap();
    let empty = engine.backup_game(id, "manual", true).await.unwrap();
    assert_eq!(empty.status, "no_saves");
    assert!(empty.message.contains("PCSX2") && empty.backup.is_none());
    assert_eq!(engine.db.backups(None, Some(id), 10).unwrap().len(), 1);
    engine.restore(b.id, RestoreOptions::default()).await.unwrap();
    assert_eq!(std::fs::read(&state).unwrap(), b"level 4");
}

#[tokio::test]
async fn chosen_art_survives_a_late_download() {
    let (_tmp, engine, saves) = setup();
    let g = engine
        .add_custom_source(&CustomSource {
            name: "Art".into(),
            path: saves.to_string_lossy().into(),
            include: vec![],
            exclude: vec![],
        })
        .unwrap();
    bonfire_core::art::upload(&engine, g.id, "icon", b"\x89PNG\r\n\x1a\nexample").unwrap();
    let chosen = engine.db.art(g.id, "icon").unwrap().unwrap();
    engine.db.set_art(g.id, "icon", "automatic.jpg", "steam-cache").unwrap();
    assert_eq!(engine.db.art(g.id, "icon").unwrap(), Some(chosen));
    assert_eq!(engine.game(g.id).unwrap().artwork, ["icon"]);
}
