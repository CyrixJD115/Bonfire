//! Third-round engine features on a throwaway install: named checkpoints, moving the backup
//! folder, conflicts between devices (on a hub), end-to-end encrypted uploads.

use bonfire_core::engine::CustomSource;
use bonfire_core::hub::UploadMeta;
use bonfire_core::sync::Resolution;
use bonfire_core::{Bonfire, Paths};

fn setup() -> (tempfile::TempDir, std::sync::Arc<Bonfire>, std::path::PathBuf, i64) {
    let t = tempfile::tempdir().unwrap();
    let saves = t.path().join("saves");
    std::fs::create_dir_all(&saves).unwrap();
    std::fs::write(saves.join("slot1.sav"), b"v1").unwrap();
    let engine = Bonfire::open(Paths::rooted(&t.path().join("bonfire"))).unwrap();
    let game = engine
        .add_custom_source(&CustomSource {
            name: "Souls".into(),
            path: saves.to_string_lossy().into(),
            include: vec![],
            exclude: vec![],
        })
        .unwrap();
    (t, engine, saves, game.id)
}

#[tokio::test]
async fn checkpoint_is_pinned_and_forced() {
    let (_t, engine, _saves, id) = setup();
    engine.backup_game(id, "manual", false).await.unwrap();
    // Nothing changed, but a checkpoint is still made, pinned, with its note.
    let o = engine.checkpoint(Some(id), "before the boss").await.unwrap();
    let b = o.backup.unwrap();
    assert!(b.pinned);
    assert_eq!(b.note, "before the boss");
    assert_eq!(b.trigger, bonfire_core::tasks::MANUAL_CHECKPOINT);
    // Without a game and nothing running: a clear error.
    assert!(engine.checkpoint(None, "").await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn move_backups_to_a_new_folder() {
    let (t, engine, saves, id) = setup();
    engine.backup_game(id, "manual", false).await.unwrap();
    std::fs::write(saves.join("slot1.sav"), b"v2").unwrap();
    engine.backup_game(id, "manual", false).await.unwrap();
    let to = t.path().join("elsewhere");
    let r = engine.move_backups(&to.to_string_lossy()).await.unwrap();
    assert_eq!((r.moved, r.switched), (2, true));
    assert_eq!(engine.backups_dir(), to);
    for b in engine.db.backups(None, Some(id), 10).unwrap() {
        assert!(b.path.starts_with(&*to.to_string_lossy()));
        assert!(engine.verify_backup(b.id).await.unwrap().ok);
    }
    // Retention may still delete archives left in an earlier folder.
    assert!(!engine.previous_backup_dirs().is_empty());
    assert!(engine.move_backups(&to.join("inside").to_string_lossy()).await.is_err());
}

/// Another device of the same person uploads a backup with different saves.
fn upload_from_deck(
    engine: &Bonfire,
    game_key: &str,
    content: &[u8],
    dir: &std::path::Path,
    at: &str,
    parent: &str,
) -> (i64, String) {
    // File names cannot hold `:` on Windows.
    let name = format!("deck-{}", at.replace(':', "-"));
    let src = dir.join(&name);
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("slot1.sav"), content).unwrap();
    let out = dir.join(format!("{name}.bfr"));
    bonfire_core::archive::build(bonfire_core::archive::BuildSpec {
        roots: std::slice::from_ref(&src),
        output: &out,
        algorithm: "zstd",
        level: 3,
        source: serde_json::json!({"kind": "game"}),
        owner: serde_json::json!({}),
        include: &[],
        exclude: &[],
        staging: &dir.join("stage"),
    })
    .unwrap();
    let cache = bonfire_core::manifest::HashCache::default();
    let files = bonfire_core::manifest::collect(std::slice::from_ref(&src), &[], &[], &cache).unwrap();
    let meta = UploadMeta {
        game_key: game_key.into(),
        title: "Souls".into(),
        launcher: "custom".into(),
        created_at: at.into(),
        trigger: "exit".into(),
        file_hash: String::new(),
        data_hash: bonfire_core::manifest::data_hash(&files),
        sync_hash: bonfire_core::manifest::sync_hash(&files, &[src]),
        parent_hash: parent.into(),
        encrypted: false,
        original_size: 0,
        file_count: 0,
        content_hash: String::new(),
        compression: String::new(),
        level: 0,
        username: String::new(),
        device_name: "Steam Deck".into(),
        origin_hub: String::new(),
        note: String::new(),
        pinned: false,
    };
    engine.db.upsert_device("deck", "Steam Deck", "linux", false, engine.owner).unwrap();
    let hash = meta.sync_hash.clone();
    (bonfire_core::hub::ingest(engine, engine.owner, &out, &meta, "deck", "device").unwrap(), hash)
}

#[tokio::test(flavor = "multi_thread")]
async fn newer_save_and_conflict_on_a_hub() {
    let (t, engine, saves, id) = setup();
    let mut c = engine.config();
    c.server.hub_enabled = true;
    engine.set_config(c).unwrap();
    let key = engine.game(id).unwrap().key;
    engine.backup_game(id, "manual", false).await.unwrap();
    assert_eq!(bonfire_core::sync::check(&engine).await.unwrap(), (0, 0));

    // The Deck played on: a newer save, and nothing changed here.
    let (_, d1) = upload_from_deck(&engine, &key, b"deck progress", t.path(), "2999-01-01T00:00:00Z", "");
    assert_eq!(bonfire_core::sync::check(&engine).await.unwrap(), (1, 0));
    assert_eq!(engine.game(id).unwrap().sync_state, "remote_newer");
    // Take it: the Deck's save is restored here.
    bonfire_core::sync::resolve(&engine, id, Resolution::UseRemote).await.unwrap();
    assert_eq!(std::fs::read(saves.join("slot1.sav")).unwrap(), b"deck progress");
    assert_eq!(bonfire_core::sync::check(&engine).await.unwrap(), (0, 0));

    // Both play from D1: a backup here (PC1) and the Deck's D2, made without PC1 -> conflict.
    std::fs::write(saves.join("slot1.sav"), b"pc progress").unwrap();
    engine.backup_game(id, "manual", false).await.unwrap();
    upload_from_deck(&engine, &key, b"deck again", t.path(), "2999-02-01T00:00:00Z", &d1);
    assert_eq!(bonfire_core::sync::check(&engine).await.unwrap(), (0, 1));
    // Keep both: this device's save stays, the Deck's is kept pinned; no longer a conflict.
    bonfire_core::sync::resolve(&engine, id, Resolution::KeepBoth).await.unwrap();
    assert_eq!(std::fs::read(saves.join("slot1.sav")).unwrap(), b"pc progress");
    assert_eq!(bonfire_core::sync::check(&engine).await.unwrap(), (0, 0));
    assert!(engine.db.backups(None, Some(id), 50).unwrap().iter().any(|b| b.pinned && b.device_id == "deck"));
}

#[tokio::test(flavor = "multi_thread")]
async fn encrypted_upload_is_opaque_to_the_hub() {
    let (t, engine, _saves, id) = setup();
    let o = engine.backup_game(id, "manual", false).await.unwrap();
    let b = o.backup.unwrap();
    let key = bonfire_core::crypto::derive_key("a long passphrase", "00112233445566778899aabbccddeeff").unwrap();
    let sealed = t.path().join("sealed.bfre");
    bonfire_core::crypto::encrypt_file(std::path::Path::new(&b.path), &sealed, &key).unwrap();
    let mut meta = UploadMeta::of(&b, "custom");
    meta.file_hash = bonfire_core::archive::file_hash(&sealed).unwrap();
    meta.encrypted = true;
    meta.game_key = "custom:souls-from-laptop".into();
    let hub_id = bonfire_core::hub::ingest(&engine, engine.owner, &sealed, &meta, "laptop", "device").unwrap();
    let hb = engine.db.backup(hub_id).unwrap();
    assert!(hb.encrypted);
    assert_eq!(hb.file_count, b.file_count);
    // The hub can check the file but not read it without the key.
    assert!(engine.verify_backup(hub_id).await.unwrap().ok);
    assert!(engine.backup_info(hub_id).is_err());
    // A device with the passphrase can.
    let mut c = engine.config();
    c.hub.e2e_key = hex::encode(key);
    engine.set_config(c).unwrap();
    assert_eq!(engine.backup_info(hub_id).unwrap().1.file_count, b.file_count);
}
