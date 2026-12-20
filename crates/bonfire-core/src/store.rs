//! SQLite storage (one file, `bonfire.db`). A fresh schema (ADR-002): one table set serves
//! both the local agent and the hub role, so backups from other devices are first-class rows.

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

use rusqlite::{Connection, OptionalExtension, Row, params};
use serde_json::Value;

use crate::model::{Backup, Detected, Device, Event, Game, SaveLocation};
use crate::util::now_iso;
use crate::{Error, Result};

const SCHEMA_VERSION: i64 = 4;

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);

CREATE TABLE IF NOT EXISTS devices (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    platform TEXT NOT NULL DEFAULT '',
    is_local INTEGER NOT NULL DEFAULT 0,
    last_seen_at TEXT,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS games (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    key TEXT NOT NULL UNIQUE,
    title TEXT NOT NULL,
    title_override TEXT,
    launcher TEXT NOT NULL,
    store_id TEXT NOT NULL DEFAULT '',
    steam_app_id INTEGER,
    install_dir TEXT,
    wine_prefix TEXT,
    platform TEXT NOT NULL DEFAULT '',
    manifest_name TEXT,
    tracked INTEGER NOT NULL DEFAULT 1,
    favorite INTEGER NOT NULL DEFAULT 0,
    hidden INTEGER NOT NULL DEFAULT 0,
    installed INTEGER NOT NULL DEFAULT 1,
    custom INTEGER NOT NULL DEFAULT 0,
    include_globs TEXT NOT NULL DEFAULT '[]',
    exclude_globs TEXT NOT NULL DEFAULT '[]',
    first_seen TEXT NOT NULL,
    last_seen TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_games_launcher ON games(launcher);

CREATE TABLE IF NOT EXISTS save_locations (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    game_id INTEGER NOT NULL REFERENCES games(id) ON DELETE CASCADE,
    path TEXT NOT NULL,
    origin TEXT NOT NULL,
    tags TEXT NOT NULL DEFAULT '[]',
    exists_now INTEGER NOT NULL DEFAULT 0,
    is_dir INTEGER NOT NULL DEFAULT 1,
    files INTEGER NOT NULL DEFAULT 0,
    bytes INTEGER NOT NULL DEFAULT 0,
    modified_at TEXT,
    enabled INTEGER NOT NULL DEFAULT 1,
    last_scanned TEXT NOT NULL,
    UNIQUE(game_id, path)
);

CREATE TABLE IF NOT EXISTS backups (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    game_id INTEGER NOT NULL REFERENCES games(id) ON DELETE CASCADE,
    device_id TEXT NOT NULL,
    generation INTEGER NOT NULL,
    created_at TEXT NOT NULL,
    path TEXT NOT NULL,
    size INTEGER NOT NULL DEFAULT 0,
    original_size INTEGER NOT NULL DEFAULT 0,
    file_count INTEGER NOT NULL DEFAULT 0,
    compression TEXT NOT NULL DEFAULT '',
    level INTEGER NOT NULL DEFAULT 0,
    content_hash TEXT NOT NULL DEFAULT '',
    file_hash TEXT NOT NULL DEFAULT '',
    fingerprint TEXT NOT NULL DEFAULT '',
    status TEXT NOT NULL DEFAULT 'ok',
    trigger TEXT NOT NULL DEFAULT 'manual',
    note TEXT NOT NULL DEFAULT '',
    pinned INTEGER NOT NULL DEFAULT 0,
    verified_at TEXT,
    hub_id INTEGER,
    source TEXT NOT NULL DEFAULT 'local'
);
CREATE INDEX IF NOT EXISTS idx_backups_game ON backups(game_id, created_at);
CREATE INDEX IF NOT EXISTS idx_backups_device ON backups(device_id);

CREATE TABLE IF NOT EXISTS events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    ts TEXT NOT NULL,
    level TEXT NOT NULL,
    kind TEXT NOT NULL,
    game_id INTEGER,
    message TEXT NOT NULL,
    data TEXT NOT NULL DEFAULT '{}'
);
CREATE INDEX IF NOT EXISTS idx_events_ts ON events(ts);

CREATE TABLE IF NOT EXISTS tokens (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    prefix TEXT NOT NULL,
    hash TEXT NOT NULL UNIQUE,
    device_id TEXT,
    created_at TEXT NOT NULL,
    last_used_at TEXT
);

CREATE TABLE IF NOT EXISTS users (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    username TEXT NOT NULL UNIQUE,
    password_hash TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS sessions (
    id TEXT PRIMARY KEY,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at TEXT NOT NULL,
    expires_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS pairing_codes (
    code TEXT PRIMARY KEY,
    created_at TEXT NOT NULL,
    expires_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS art (
    game_id INTEGER NOT NULL REFERENCES games(id) ON DELETE CASCADE,
    kind TEXT NOT NULL,
    path TEXT NOT NULL,
    source_url TEXT NOT NULL DEFAULT '',
    updated_at TEXT NOT NULL,
    PRIMARY KEY (game_id, kind)
);
"#;

/// Schema v2: multi-user (users own games, devices, tokens), per-file backup manifests with
/// content hashes (dedupe + diffs), play sessions, a metadata cache and invites.
const MIGRATION_V2: &str = r#"
ALTER TABLE users ADD COLUMN role TEXT NOT NULL DEFAULT 'member';
ALTER TABLE users ADD COLUMN display_name TEXT NOT NULL DEFAULT '';
ALTER TABLE users ADD COLUMN quota_bytes INTEGER NOT NULL DEFAULT 0;
ALTER TABLE users ADD COLUMN disabled INTEGER NOT NULL DEFAULT 0;
ALTER TABLE users ADD COLUMN prefs TEXT NOT NULL DEFAULT '{}';
UPDATE users SET role = 'admin';
INSERT INTO users(username, password_hash, created_at, role, display_name)
    SELECT 'owner', '', strftime('%Y-%m-%dT%H:%M:%SZ', 'now'), 'admin', 'You' WHERE NOT EXISTS (SELECT 1 FROM users);
ALTER TABLE devices ADD COLUMN user_id INTEGER;
UPDATE devices SET user_id = (SELECT MIN(id) FROM users);
ALTER TABLE tokens ADD COLUMN user_id INTEGER;
UPDATE tokens SET user_id = (SELECT MIN(id) FROM users);
ALTER TABLE events ADD COLUMN user_id INTEGER;
UPDATE events SET user_id = (SELECT MIN(id) FROM users) WHERE game_id IS NOT NULL;
ALTER TABLE pairing_codes ADD COLUMN user_id INTEGER;
ALTER TABLE backups ADD COLUMN data_hash TEXT NOT NULL DEFAULT '';
CREATE TABLE games_v2 (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    key TEXT NOT NULL,
    title TEXT NOT NULL,
    title_override TEXT,
    launcher TEXT NOT NULL,
    store_id TEXT NOT NULL DEFAULT '',
    steam_app_id INTEGER,
    install_dir TEXT,
    wine_prefix TEXT,
    platform TEXT NOT NULL DEFAULT '',
    manifest_name TEXT,
    tracked INTEGER NOT NULL DEFAULT 1,
    favorite INTEGER NOT NULL DEFAULT 0,
    hidden INTEGER NOT NULL DEFAULT 0,
    installed INTEGER NOT NULL DEFAULT 1,
    custom INTEGER NOT NULL DEFAULT 0,
    include_globs TEXT NOT NULL DEFAULT '[]',
    exclude_globs TEXT NOT NULL DEFAULT '[]',
    first_seen TEXT NOT NULL,
    last_seen TEXT NOT NULL,
    UNIQUE(user_id, key)
);
INSERT INTO games_v2(id, user_id, key, title, title_override, launcher, store_id, steam_app_id, install_dir, wine_prefix,
    platform, manifest_name, tracked, favorite, hidden, installed, custom, include_globs, exclude_globs, first_seen, last_seen)
    SELECT id, (SELECT MIN(id) FROM users), key, title, title_override, launcher, store_id, steam_app_id, install_dir,
    wine_prefix, platform, manifest_name, tracked, favorite, hidden, installed, custom, include_globs, exclude_globs,
    first_seen, last_seen FROM games;
DROP TABLE games;
ALTER TABLE games_v2 RENAME TO games;
CREATE INDEX idx_games_launcher ON games(launcher);
CREATE INDEX idx_games_user ON games(user_id);
CREATE TABLE backup_files (
    backup_id INTEGER NOT NULL REFERENCES backups(id) ON DELETE CASCADE,
    path TEXT NOT NULL,
    size INTEGER NOT NULL,
    mtime REAL NOT NULL,
    sha256 TEXT NOT NULL,
    PRIMARY KEY (backup_id, path)
);
CREATE TABLE play_sessions (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    game_id INTEGER NOT NULL REFERENCES games(id) ON DELETE CASCADE,
    device_id TEXT NOT NULL,
    started_at TEXT NOT NULL,
    ended_at TEXT,
    seconds INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX idx_sessions_game ON play_sessions(game_id, started_at);
CREATE TABLE meta_cache (key TEXT PRIMARY KEY, data TEXT NOT NULL, fetched_at TEXT NOT NULL);
CREATE TABLE invites (
    code TEXT PRIMARY KEY,
    role TEXT NOT NULL,
    created_by INTEGER,
    created_at TEXT NOT NULL,
    expires_at TEXT NOT NULL,
    used_by INTEGER
);
"#;

/// Schema v3: per-game schedules and reminder snoozes, end-to-end encrypted hub copies,
/// sync state between a person's devices (conflicts), commands for devices ("restore to my
/// device") and hub-to-hub replication peers.
const MIGRATION_V3: &str = r#"
ALTER TABLE games ADD COLUMN schedule_minutes INTEGER;
ALTER TABLE games ADD COLUMN on_startup INTEGER NOT NULL DEFAULT 0;
ALTER TABLE games ADD COLUMN snoozed_until TEXT;
ALTER TABLE backups ADD COLUMN encrypted INTEGER NOT NULL DEFAULT 0;
ALTER TABLE backups ADD COLUMN origin_hub TEXT NOT NULL DEFAULT '';
ALTER TABLE backups ADD COLUMN sync_hash TEXT NOT NULL DEFAULT '';
ALTER TABLE backups ADD COLUMN parent_hash TEXT NOT NULL DEFAULT '';
ALTER TABLE users ADD COLUMN e2e_salt TEXT NOT NULL DEFAULT '';
CREATE TABLE sync_state (
    game_id INTEGER PRIMARY KEY REFERENCES games(id) ON DELETE CASCADE,
    base_hash TEXT NOT NULL DEFAULT '',
    base_at TEXT,
    state TEXT NOT NULL DEFAULT 'in_sync',
    remote TEXT NOT NULL DEFAULT 'null',
    dismissed TEXT NOT NULL DEFAULT '',
    updated_at TEXT NOT NULL
);
CREATE TABLE device_commands (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    device_id TEXT NOT NULL,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    kind TEXT NOT NULL,
    backup_id INTEGER NOT NULL,
    status TEXT NOT NULL DEFAULT 'pending',
    message TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX idx_commands_device ON device_commands(device_id, status);
CREATE TABLE peers (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    url TEXT NOT NULL,
    token TEXT NOT NULL,
    direction TEXT NOT NULL DEFAULT 'push',
    interval_minutes INTEGER NOT NULL DEFAULT 60,
    enabled INTEGER NOT NULL DEFAULT 1,
    last_sync_at TEXT,
    last_result TEXT NOT NULL DEFAULT '{}',
    created_at TEXT NOT NULL
);
"#;

/// Ordered migrations: `(version, SQL)`, applied once each inside a transaction.
const MIGRATIONS: [(i64, &str); 3] = [
    (2, MIGRATION_V2),
    (3, MIGRATION_V3),
    (
        4,
        r#"
ALTER TABLE save_locations ADD COLUMN pair_key TEXT NOT NULL DEFAULT '';
CREATE UNIQUE INDEX idx_location_pair ON save_locations(game_id, pair_key) WHERE pair_key != '';
"#,
    ),
];

/// `(token id, device id, user id, role)` of a token.
pub type TokenOwner = (i64, Option<String>, i64, String);

/// A user (API shape).
#[derive(Debug, Clone, serde::Serialize)]
pub struct User {
    pub id: i64,
    pub username: String,
    pub display_name: String,
    pub role: String,
    pub quota_bytes: i64,
    pub disabled: bool,
    pub has_password: bool,
    pub created_at: String,
    pub used_bytes: i64,
    pub games: i64,
    pub devices: i64,
}

/// One file in a backup's manifest.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq)]
pub struct FileRecord {
    pub path: String,
    pub size: i64,
    pub mtime: f64,
    pub sha256: String,
}

/// A play session (from the process monitor).
#[derive(Debug, Clone, serde::Serialize)]
pub struct PlaySession {
    pub id: i64,
    pub game_id: i64,
    pub device_id: String,
    pub started_at: String,
    pub ended_at: Option<String>,
    pub seconds: i64,
}

/// The database handle (cheap to clone).
#[derive(Clone)]
pub struct Db {
    conn: Arc<Mutex<Connection>>,
}

fn json_list(s: &str) -> Vec<String> {
    serde_json::from_str(s).unwrap_or_default()
}

fn to_json(v: &[String]) -> String {
    serde_json::to_string(v).unwrap_or_else(|_| "[]".into())
}

const GAME_SELECT: &str = r#"
SELECT g.id, g.key, COALESCE(g.title_override, g.title), g.launcher, g.store_id, g.steam_app_id,
       g.install_dir, g.wine_prefix, g.platform, g.manifest_name, g.tracked, g.favorite, g.hidden,
       g.installed, g.custom, g.include_globs, g.exclude_globs, g.first_seen, g.last_seen,
       (SELECT COUNT(*) FROM save_locations s WHERE s.game_id = g.id AND s.exists_now AND s.enabled),
       (SELECT COALESCE(SUM(bytes), 0) FROM save_locations s WHERE s.game_id = g.id AND s.exists_now AND s.enabled),
       (SELECT COALESCE(SUM(files), 0) FROM save_locations s WHERE s.game_id = g.id AND s.exists_now AND s.enabled),
       (SELECT MAX(modified_at) FROM save_locations s WHERE s.game_id = g.id AND s.exists_now AND s.enabled),
       (SELECT COUNT(*) FROM backups b WHERE b.game_id = g.id AND b.status NOT IN ('missing','corrupt')),
       (SELECT MAX(created_at) FROM backups b WHERE b.game_id = g.id AND b.status NOT IN ('missing','corrupt')),
       (SELECT id FROM backups b WHERE b.game_id = g.id AND b.status NOT IN ('missing','corrupt') ORDER BY created_at DESC, id DESC LIMIT 1),
       (SELECT COALESCE(SUM(size), 0) FROM backups b WHERE b.game_id = g.id AND b.status NOT IN ('missing','corrupt')),
       (SELECT fingerprint FROM backups b WHERE b.game_id = g.id AND b.status NOT IN ('missing','corrupt') AND b.device_id = ?1 ORDER BY created_at DESC, id DESC LIMIT 1),
       (SELECT GROUP_CONCAT(kind) FROM art a WHERE a.game_id = g.id),
       (SELECT GROUP_CONCAT(path, char(30)) FROM save_locations s WHERE s.game_id = g.id AND s.exists_now AND s.enabled),
       g.user_id,
       (SELECT COALESCE(SUM(seconds), 0) FROM play_sessions p WHERE p.game_id = g.id),
       (SELECT MAX(started_at) FROM play_sessions p WHERE p.game_id = g.id),
       g.schedule_minutes, g.on_startup, g.snoozed_until,
       (SELECT state FROM sync_state y WHERE y.game_id = g.id)
FROM games g
"#;

fn game_from_row(r: &Row<'_>) -> rusqlite::Result<(Game, Option<String>, Option<String>)> {
    let save_count: i64 = r.get(19)?;
    let backup_count: i64 = r.get(23)?;
    let saves_modified_at: Option<String> = r.get(22)?;
    let last_backup_at: Option<String> = r.get(24)?;
    let status = if save_count == 0 || r.get::<_, i64>(21)? == 0 {
        "no_saves"
    } else if backup_count == 0 {
        "unprotected"
    } else {
        // Refined by the engine with the fingerprint; this is the cheap first guess.
        match (&saves_modified_at, &last_backup_at) {
            (Some(m), Some(b)) if m > b => "changed",
            _ => "protected",
        }
    };
    Ok((
        Game {
            id: r.get(0)?,
            key: r.get(1)?,
            title: r.get(2)?,
            launcher: r.get(3)?,
            store_id: r.get(4)?,
            steam_app_id: r.get(5)?,
            install_dir: r.get(6)?,
            wine_prefix: r.get(7)?,
            platform: r.get(8)?,
            manifest_name: r.get(9)?,
            tracked: r.get(10)?,
            favorite: r.get(11)?,
            hidden: r.get(12)?,
            installed: r.get(13)?,
            custom: r.get(14)?,
            include: json_list(&r.get::<_, String>(15)?),
            exclude: json_list(&r.get::<_, String>(16)?),
            first_seen: r.get(17)?,
            last_seen: r.get(18)?,
            save_count,
            save_bytes: r.get(20)?,
            save_files: r.get(21)?,
            saves_modified_at,
            backup_count,
            last_backup_at,
            last_backup_id: r.get(25)?,
            backups_bytes: r.get(26)?,
            status: status.into(),
            has_art: r.get::<_, Option<String>>(28)?.is_some(),
            artwork: r
                .get::<_, Option<String>>(28)?
                .map(|v| v.split(',').map(str::to_owned).collect())
                .unwrap_or_default(),
            user_id: r.get(30)?,
            played_seconds: r.get(31)?,
            last_played_at: r.get(32)?,
            schedule_minutes: r.get(33)?,
            on_startup: r.get(34)?,
            snoozed_until: r.get(35)?,
            sync_state: r.get::<_, Option<String>>(36)?.unwrap_or_else(|| "in_sync".into()),
        },
        r.get(27)?,
        r.get(29)?,
    ))
}

pub(crate) const BACKUP_SELECT: &str = r#"
SELECT b.id, b.game_id, COALESCE(g.title_override, g.title), g.key, b.device_id, COALESCE(d.name, b.device_id),
       b.generation, b.created_at, b.path, b.size, b.original_size, b.file_count, b.compression, b.level,
       b.content_hash, b.file_hash, b.fingerprint, b.status, b.trigger, b.note, b.pinned, b.verified_at,
       b.hub_id, b.source, b.data_hash, g.user_id, b.encrypted, b.origin_hub, b.sync_hash, b.parent_hash
FROM backups b JOIN games g ON g.id = b.game_id LEFT JOIN devices d ON d.id = b.device_id
"#;

pub(crate) fn backup_from_row(r: &Row<'_>) -> rusqlite::Result<Backup> {
    Ok(Backup {
        id: r.get(0)?,
        game_id: r.get(1)?,
        game_title: r.get(2)?,
        game_key: r.get(3)?,
        device_id: r.get(4)?,
        device_name: r.get(5)?,
        generation: r.get(6)?,
        created_at: r.get(7)?,
        path: r.get(8)?,
        size: r.get(9)?,
        original_size: r.get(10)?,
        file_count: r.get(11)?,
        compression: r.get(12)?,
        level: r.get(13)?,
        content_hash: r.get(14)?,
        file_hash: r.get(15)?,
        fingerprint: r.get(16)?,
        status: r.get(17)?,
        trigger: r.get(18)?,
        note: r.get(19)?,
        pinned: r.get(20)?,
        verified_at: r.get(21)?,
        hub_id: r.get(22)?,
        source: r.get(23)?,
        data_hash: r.get(24)?,
        user_id: r.get(25)?,
        encrypted: r.get(26)?,
        origin_hub: r.get(27)?,
        sync_hash: r.get(28)?,
        parent_hash: r.get(29)?,
    })
}

fn location_from_row(r: &Row<'_>) -> rusqlite::Result<SaveLocation> {
    Ok(SaveLocation {
        id: r.get(0)?,
        game_id: r.get(1)?,
        path: r.get(2)?,
        origin: r.get(3)?,
        tags: json_list(&r.get::<_, String>(4)?),
        exists: r.get(5)?,
        is_dir: r.get(6)?,
        files: r.get(7)?,
        bytes: r.get(8)?,
        modified_at: r.get(9)?,
        enabled: r.get(10)?,
        pair_key: r.get(11)?,
    })
}

pub struct WatchGame {
    pub key: String,
    pub id: i64,
    pub steam_app_id: Option<i64>,
    pub install_dir: Option<String>,
    pub schedule_minutes: Option<i64>,
    pub installed: bool,
}

/// A new backup row.
pub struct NewBackup<'a> {
    pub game_id: i64,
    pub device_id: &'a str,
    pub created_at: &'a str,
    pub path: &'a str,
    pub size: i64,
    pub original_size: i64,
    pub file_count: i64,
    pub compression: &'a str,
    pub level: i64,
    pub content_hash: &'a str,
    pub file_hash: &'a str,
    pub fingerprint: &'a str,
    pub trigger: &'a str,
    pub note: &'a str,
    pub source: &'a str,
    pub data_hash: &'a str,
    pub encrypted: bool,
    pub origin_hub: &'a str,
    /// The saves' identity across devices (paths relative to their save folders).
    pub sync_hash: &'a str,
    /// The saves this backup was made from (the device's sync base at the time).
    pub parent_hash: &'a str,
}

/// Fields a user can change on a game.
#[derive(Debug, Default, serde::Deserialize)]
pub struct GamePatch {
    pub title: Option<String>,
    pub tracked: Option<bool>,
    pub favorite: Option<bool>,
    pub hidden: Option<bool>,
    pub include: Option<Vec<String>>,
    pub exclude: Option<Vec<String>>,
    /// Own backup interval in minutes: `-1` = the global interval, `0` = none.
    pub schedule_minutes: Option<i64>,
    /// Back up when Bonfire starts.
    pub on_startup: Option<bool>,
}

impl Db {
    pub fn open(path: &Path) -> Result<Db> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let conn = Connection::open(path)?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> Result<Db> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Db> {
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON; PRAGMA busy_timeout=5000;")?;
        conn.execute_batch(SCHEMA)?;
        conn.execute("INSERT OR IGNORE INTO meta(key, value) VALUES ('schema_version', '1')", [])?;
        let mut version: i64 = conn
            .query_row("SELECT value FROM meta WHERE key = 'schema_version'", [], |r| r.get::<_, String>(0))?
            .parse()
            .unwrap_or(1);
        for (v, sql) in MIGRATIONS {
            if v <= version {
                continue;
            }
            // Table rebuilds need foreign keys off; checked again before committing.
            conn.execute_batch("PRAGMA foreign_keys=OFF;")?;
            let tx = conn.unchecked_transaction()?;
            tx.execute_batch(sql)?;
            let broken: i64 = tx.query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |r| r.get(0))?;
            if broken > 0 {
                return Err(Error::other(format!("database migration {v} left {broken} broken references")));
            }
            tx.execute("UPDATE meta SET value = ?1 WHERE key = 'schema_version'", [v.to_string()])?;
            tx.commit()?;
            conn.execute_batch("PRAGMA foreign_keys=ON;")?;
            version = v;
            tracing::info!("database upgraded to schema v{v}");
        }
        debug_assert_eq!(version, SCHEMA_VERSION);
        Ok(Db { conn: Arc::new(Mutex::new(conn)) })
    }

    pub(crate) fn c(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    // ---- meta ------------------------------------------------------------

    pub fn meta(&self, key: &str) -> Result<Option<String>> {
        Ok(self.c().query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0)).optional()?)
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        self.c().execute(
            "INSERT INTO meta(key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    /// The install's owner (the first admin): the local agent acts as this user.
    pub fn owner_id(&self) -> Result<i64> {
        Ok(self.c().query_row("SELECT MIN(id) FROM users WHERE role = 'admin'", [], |r| r.get(0))?)
    }

    /// `PRAGMA quick_check`: `Ok(())` when the database is consistent.
    pub fn integrity_check(&self) -> Result<String> {
        Ok(self.c().query_row("PRAGMA quick_check", [], |r| r.get(0))?)
    }

    /// A consistent copy of the database (`VACUUM INTO`), for self-backups.
    pub fn snapshot_to(&self, path: &Path) -> Result<()> {
        if path.exists() {
            std::fs::remove_file(path)?;
        }
        self.c().execute("VACUUM INTO ?1", [path.to_string_lossy()])?;
        Ok(())
    }

    // ---- devices ---------------------------------------------------------

    /// This install's device id (created on first use).
    pub fn local_device(&self, name: &str) -> Result<String> {
        if let Some(id) = self.meta("device_id")? {
            self.c().execute(
                "UPDATE devices SET name = ?2, last_seen_at = ?3 WHERE id = ?1",
                params![id, name, now_iso()],
            )?;
            return Ok(id);
        }
        let id = uuid::Uuid::new_v4().simple().to_string()[..16].to_string();
        let owner = self.owner_id()?;
        self.upsert_device(&id, name, crate::util::os_name(), true, owner)?;
        self.set_meta("device_id", &id)?;
        Ok(id)
    }

    pub fn upsert_device(&self, id: &str, name: &str, platform: &str, is_local: bool, user_id: i64) -> Result<()> {
        let now = now_iso();
        self.c().execute(
            "INSERT INTO devices(id, name, platform, is_local, last_seen_at, created_at, user_id) VALUES (?1, ?2, ?3, ?4, ?5, ?5, ?6)
             ON CONFLICT(id) DO UPDATE SET name = excluded.name, platform = excluded.platform, last_seen_at = excluded.last_seen_at,
                user_id = excluded.user_id",
            params![id, name, platform, is_local, now, user_id],
        )?;
        Ok(())
    }

    /// Devices of a user (`None`: every device).
    pub fn devices(&self, user_id: Option<i64>) -> Result<Vec<Device>> {
        let c = self.c();
        let mut st = c.prepare(
            "SELECT d.id, d.name, d.platform, d.is_local, d.last_seen_at, d.created_at,
                    (SELECT COUNT(*) FROM backups b WHERE b.device_id = d.id),
                    (SELECT COALESCE(SUM(size), 0) FROM backups b WHERE b.device_id = d.id)
             FROM devices d WHERE (?1 IS NULL OR d.user_id = ?1 OR d.is_local = 1) ORDER BY d.is_local DESC, d.name",
        )?;
        let rows = st.query_map([user_id], |r| {
            Ok(Device {
                id: r.get(0)?,
                name: r.get(1)?,
                platform: r.get(2)?,
                is_local: r.get(3)?,
                last_seen_at: r.get(4)?,
                created_at: r.get(5)?,
                backup_count: r.get(6)?,
                backup_bytes: r.get(7)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn delete_device(&self, id: &str, user_id: Option<i64>) -> Result<()> {
        let c = self.c();
        let n = c.execute(
            "DELETE FROM devices WHERE id = ?1 AND is_local = 0 AND (?2 IS NULL OR user_id = ?2)",
            params![id, user_id],
        )?;
        if n == 0 {
            return Err(Error::not_found(format!("device {id}")));
        }
        c.execute("DELETE FROM tokens WHERE device_id = ?1", [id])?;
        Ok(())
    }

    pub fn device_user(&self, id: &str) -> Result<Option<i64>> {
        Ok(self.c().query_row("SELECT user_id FROM devices WHERE id = ?1", [id], |r| r.get(0)).optional()?.flatten())
    }

    // ---- games -----------------------------------------------------------

    /// Insert or refresh a detected game; returns `(id, newly_created)`.
    pub fn upsert_detected(&self, user_id: i64, d: &Detected, track_new: bool) -> Result<(i64, bool)> {
        let c = self.c();
        let now = now_iso();
        let existing: Option<i64> = c
            .query_row("SELECT id FROM games WHERE user_id = ?1 AND key = ?2", params![user_id, &d.key], |r| r.get(0))
            .optional()?;
        let launcher = d.launcher.map_or("custom", |l| l.as_str());
        let path = |p: &Option<std::path::PathBuf>| p.as_ref().map(|p| p.to_string_lossy().into_owned());
        match existing {
            Some(id) => {
                c.execute(
                    "UPDATE games SET title = ?2, launcher = ?3, store_id = ?4, steam_app_id = ?5, install_dir = ?6,
                        wine_prefix = ?7, platform = ?8, manifest_name = ?9, installed = 1, last_seen = ?10, custom = (?3 = 'custom')
                     WHERE id = ?1",
                    params![
                        id,
                        d.title,
                        launcher,
                        d.store_id,
                        d.steam_app_id.map(|x| x as i64),
                        path(&d.install_dir),
                        path(&d.wine_prefix),
                        d.platform,
                        d.manifest_name,
                        now
                    ],
                )?;
                if d.launcher == Some(crate::Launcher::Emulator) {
                    c.execute(
                        "UPDATE games SET include_globs = ?2, exclude_globs = ?3 WHERE id = ?1",
                        params![id, to_json(&d.include), to_json(&d.exclude)],
                    )?;
                }
                Ok((id, false))
            }
            None => {
                c.execute(
                    "INSERT INTO games(key, title, launcher, store_id, steam_app_id, install_dir, wine_prefix, platform,
                        manifest_name, tracked, custom, include_globs, exclude_globs, first_seen, last_seen, user_id)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?14, ?15)",
                    params![
                        d.key,
                        d.title,
                        launcher,
                        d.store_id,
                        d.steam_app_id.map(|x| x as i64),
                        path(&d.install_dir),
                        path(&d.wine_prefix),
                        d.platform,
                        d.manifest_name,
                        track_new,
                        launcher == "custom",
                        to_json(&d.include),
                        to_json(&d.exclude),
                        now,
                        user_id
                    ],
                )?;
                Ok((c.last_insert_rowid(), true))
            }
        }
    }

    /// Games a scan no longer saw are marked uninstalled (their backups stay).
    pub fn mark_unseen(&self, user_id: i64, seen_keys: &[String]) -> Result<()> {
        self.mark_unseen_except(user_id, seen_keys, &[])
    }

    /// Incomplete launcher data cannot reliably signal an uninstall.
    pub(crate) fn mark_unseen_except(&self, user_id: i64, seen_keys: &[String], failed: &[&str]) -> Result<()> {
        let seen_keys: std::collections::HashSet<_> = seen_keys.iter().collect();
        let c = self.c();
        let mut st =
            c.prepare("SELECT id, key, launcher FROM games WHERE user_id = ?1 AND custom = 0 AND installed = 1")?;
        let rows: Vec<(i64, String, String)> =
            st.query_map([user_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?;
        drop(st);
        for (id, key, launcher) in rows {
            if !seen_keys.contains(&key) && !failed.contains(&launcher.as_str()) {
                // Nothing worth keeping (no backups, no user paths, not a favorite): forget it.
                let removed = c.execute(
                    "DELETE FROM games WHERE id = ?1 AND favorite = 0
                       AND NOT EXISTS (SELECT 1 FROM backups WHERE game_id = ?1)
                       AND NOT EXISTS (SELECT 1 FROM save_locations WHERE game_id = ?1 AND (origin = 'user' OR pair_key != ''))",
                    [id],
                )?;
                if removed == 0 {
                    c.execute("UPDATE games SET installed = 0 WHERE id = ?1", [id])?;
                    c.execute(
                        "UPDATE save_locations SET exists_now = 0 WHERE game_id = ?1 AND origin != 'user'",
                        [id],
                    )?;
                }
            }
        }
        Ok(())
    }

    /// Ensure a game exists for a key (hub uploads from other devices).
    pub fn ensure_game(&self, user_id: i64, key: &str, title: &str, launcher: &str) -> Result<i64> {
        let c = self.c();
        if let Some(id) = c
            .query_row("SELECT id FROM games WHERE user_id = ?1 AND key = ?2", params![user_id, key], |r| r.get(0))
            .optional()?
        {
            return Ok(id);
        }
        let now = now_iso();
        c.execute(
            "INSERT INTO games(user_id, key, title, launcher, installed, tracked, first_seen, last_seen)
             VALUES (?1, ?2, ?3, ?4, 0, 0, ?5, ?5)",
            params![user_id, key, title, launcher, now],
        )?;
        Ok(c.last_insert_rowid())
    }

    pub fn games(&self, user_id: i64, device_id: &str) -> Result<Vec<Game>> {
        let c = self.c();
        let mut st = c.prepare(&format!(
            "{GAME_SELECT} WHERE g.user_id = ?2 ORDER BY COALESCE(g.title_override, g.title) COLLATE NOCASE"
        ))?;
        let rows = st.query_map(params![device_id, user_id], game_from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        drop(st);
        drop(c);
        Ok(rows.into_iter().map(|(g, fp, paths)| refine_status(g, fp, paths)).collect())
    }

    pub fn game(&self, id: i64, device_id: &str) -> Result<Game> {
        let c = self.c();
        let row = c
            .query_row(&format!("{GAME_SELECT} WHERE g.id = ?2"), params![device_id, id], game_from_row)
            .optional()?
            .ok_or_else(|| Error::not_found(format!("game {id}")))?;
        drop(c);
        Ok(refine_status(row.0, row.1, row.2))
    }

    pub fn game_id_by_key(&self, user_id: i64, key: &str) -> Result<Option<i64>> {
        Ok(self
            .c()
            .query_row("SELECT id FROM games WHERE user_id = ?1 AND key = ?2", params![user_id, key], |r| r.get(0))
            .optional()?)
    }

    pub fn patch_game(&self, id: i64, p: &GamePatch) -> Result<()> {
        let c = self.c();
        if let Some(t) = &p.title {
            let t = t.trim();
            c.execute(
                "UPDATE games SET title_override = ?2 WHERE id = ?1",
                params![id, if t.is_empty() { None } else { Some(t) }],
            )?;
        }
        for (col, v) in [("tracked", p.tracked), ("favorite", p.favorite), ("hidden", p.hidden)] {
            if let Some(v) = v {
                c.execute(&format!("UPDATE games SET {col} = ?2 WHERE id = ?1"), params![id, v])?;
            }
        }
        if let Some(m) = p.schedule_minutes {
            c.execute(
                "UPDATE games SET schedule_minutes = ?2 WHERE id = ?1",
                params![id, (m >= 0).then_some(m.min(7 * 24 * 60))],
            )?;
        }
        if let Some(v) = p.on_startup {
            c.execute("UPDATE games SET on_startup = ?2 WHERE id = ?1", params![id, v])?;
        }
        if let Some(v) = &p.include {
            c.execute("UPDATE games SET include_globs = ?2 WHERE id = ?1", params![id, to_json(v)])?;
        }
        if let Some(v) = &p.exclude {
            c.execute("UPDATE games SET exclude_globs = ?2 WHERE id = ?1", params![id, to_json(v)])?;
        }
        Ok(())
    }

    pub fn delete_game(&self, id: i64) -> Result<()> {
        self.c().execute("DELETE FROM games WHERE id = ?1", [id])?;
        Ok(())
    }

    // ---- save locations --------------------------------------------------

    pub fn custom_game_ids(&self, owner: i64) -> Result<Vec<i64>> {
        let c = self.c();
        let mut st = c.prepare("SELECT id FROM games WHERE user_id = ?1 AND custom")?;
        let rows = st.query_map([owner], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn location_filters(&self, game_id: i64) -> Result<(String, Vec<String>, Vec<String>)> {
        Ok(self.c().query_row("SELECT key,include_globs,exclude_globs FROM games WHERE id=?1", [game_id], |r| {
            Ok((r.get(0)?, json_list(&r.get::<_, String>(1)?), json_list(&r.get::<_, String>(2)?)))
        })?)
    }

    /// Replace the scanned (non-user) locations of a game with what was found now.
    pub fn set_scanned_locations(&self, game_id: i64, found: &[crate::model::SaveCandidate]) -> Result<()> {
        let (_, include, exclude) = self.location_filters(game_id)?;
        let stats = found.iter().map(|s| crate::util::filtered_stats(&s.path, &include, &exclude)).collect::<Vec<_>>();
        self.store_scan(game_id, found, &stats)
    }

    pub(crate) fn store_scan(
        &self,
        game_id: i64,
        found: &[crate::model::SaveCandidate],
        stats: &[crate::util::DirStats],
    ) -> Result<()> {
        let mut db = self.c();
        let c = db.transaction()?;
        let now = now_iso();
        c.execute(
            "UPDATE save_locations SET exists_now = 0, last_scanned = '' WHERE game_id = ?1 AND origin != 'user'",
            [game_id],
        )?;
        for (cand, stats) in found.iter().zip(stats) {
            let exists = cand.path.exists();
            c.execute(
                "INSERT INTO save_locations(game_id, path, origin, tags, exists_now, is_dir, files, bytes, modified_at, last_scanned)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                 ON CONFLICT(game_id, path) DO UPDATE SET origin = CASE WHEN save_locations.origin = 'user' THEN 'user' ELSE excluded.origin END,
                    tags = excluded.tags, exists_now = excluded.exists_now, is_dir = excluded.is_dir, files = excluded.files,
                    bytes = excluded.bytes, modified_at = excluded.modified_at, last_scanned = excluded.last_scanned",
                params![
                    game_id,
                    cand.path.to_string_lossy(),
                    cand.origin.as_str(),
                    to_json(&cand.tags),
                    exists,
                    !cand.path.is_file(),
                    stats.files as i64,
                    stats.bytes as i64,
                    stats.newest.map(crate::util::iso_from_system),
                    now
                ],
            )?;
        }
        c.commit()?;
        Ok(())
    }

    /// Re-measure every location of a game (after a backup or restore).
    pub fn refresh_locations(&self, game_id: i64) -> Result<()> {
        let (key, include, exclude) = self.location_filters(game_id)?;
        let locs = self.locations(game_id)?;
        for l in locs {
            let p = std::path::Path::new(&l.path);
            let stats = if let Some(title) = key.strip_prefix("emu:retroarch:") {
                crate::scan::emusplit::retroarch_stats(p).remove(title).unwrap_or_default()
            } else {
                crate::util::filtered_stats(p, &include, &exclude)
            };
            self.c().execute(
                "UPDATE save_locations SET exists_now = ?2, files = ?3, bytes = ?4, modified_at = ?5,
                 is_dir = CASE WHEN ?2 THEN ?6 ELSE is_dir END WHERE id = ?1 AND (origin = 'user' OR last_scanned != '')",
                params![
                    l.id,
                    p.exists(),
                    stats.files as i64,
                    stats.bytes as i64,
                    stats.newest.map(crate::util::iso_from_system),
                    p.is_dir()
                ],
            )?;
        }
        Ok(())
    }

    pub fn locations(&self, game_id: i64) -> Result<Vec<SaveLocation>> {
        let c = self.c();
        let mut st = c.prepare(
            "SELECT id, game_id, path, origin, tags, exists_now, is_dir, files, bytes, modified_at, enabled, pair_key
             FROM save_locations WHERE game_id = ?1 ORDER BY exists_now DESC, origin, path",
        )?;
        let rows = st.query_map([game_id], location_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Background timers need only tracked games, never a recursive file fingerprint.
    pub fn watched_games(&self, owner: i64) -> Result<Vec<WatchGame>> {
        let c = self.c();
        let mut st = c.prepare(
            "SELECT id, steam_app_id, CASE WHEN key NOT LIKE 'emu:%:%' THEN install_dir END,
                    schedule_minutes, installed, key FROM games g
             WHERE user_id = ?1 AND tracked AND NOT hidden
               AND EXISTS(SELECT 1 FROM save_locations WHERE game_id = g.id AND enabled AND (exists_now OR origin = 'user'))"
        )?;
        let rows = st.query_map([owner], |r| {
            Ok(WatchGame {
                id: r.get(0)?,
                steam_app_id: r.get(1)?,
                install_dir: r.get(2)?,
                schedule_minutes: r.get(3)?,
                installed: r.get(4)?,
                key: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn watch_locations(&self) -> Result<Vec<(i64, String, String)>> {
        let c = self.c();
        let mut st = c.prepare(
            "SELECT s.game_id, s.path, g.key FROM save_locations s JOIN games g ON g.id = s.game_id
             WHERE (s.exists_now OR s.origin = 'user') AND s.enabled AND g.tracked AND NOT g.hidden AND g.user_id = (SELECT MIN(id) FROM users WHERE role = 'admin')",
        )?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn add_user_location(&self, game_id: i64, path: &str) -> Result<()> {
        let p = std::path::Path::new(path);
        let stats = crate::util::dir_stats(p);
        self.c().execute(
            "INSERT INTO save_locations(game_id, path, origin, exists_now, is_dir, files, bytes, modified_at, last_scanned)
             VALUES (?1, ?2, 'user', ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(game_id, path) DO UPDATE SET origin = 'user', enabled = 1, exists_now = excluded.exists_now",
            params![
                game_id,
                path,
                p.exists(),
                !p.is_file(),
                stats.files as i64,
                stats.bytes as i64,
                stats.newest.map(crate::util::iso_from_system),
                now_iso()
            ],
        )?;
        Ok(())
    }

    /// A portable name identifies the same slot on different machines. Blank clears it.
    pub fn set_location_pair(&self, game_id: i64, location_id: i64, key: &str) -> Result<()> {
        let key = crate::pairing::key(key)?;
        let mut c = self.c();
        let tx = c.transaction()?;
        let old: String = tx
            .query_row(
                "SELECT pair_key FROM save_locations WHERE game_id = ?1 AND id = ?2",
                params![game_id, location_id],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(|| Error::not_found(format!("save location {location_id}")))?;
        if old == key {
            return Ok(());
        }
        if !key.is_empty()
            && tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM save_locations WHERE game_id = ?1 AND pair_key = ?2)",
                params![game_id, key],
                |r| r.get::<_, bool>(0),
            )?
        {
            return Err(Error::Conflict(format!("Another location already uses “{key}” for this game")));
        }
        tx.execute("UPDATE save_locations SET pair_key = ?2 WHERE id = ?1", params![location_id, key])?;
        // The next snapshot must carry the new map even when the saves are byte-identical.
        tx.execute("UPDATE backups SET fingerprint = '' WHERE game_id = ?1 AND source = 'local'", [game_id])?;
        tx.commit()?;
        Ok(())
    }

    pub fn set_location_enabled(&self, game_id: i64, location_id: i64, enabled: bool) -> Result<()> {
        let n = self.c().execute(
            "UPDATE save_locations SET enabled = ?3 WHERE id = ?2 AND game_id = ?1",
            params![game_id, location_id, enabled],
        )?;
        if n == 0 {
            return Err(Error::not_found(format!("save location {location_id}")));
        }
        Ok(())
    }

    pub fn delete_user_location(&self, game_id: i64, location_id: i64) -> Result<()> {
        self.c().execute(
            "DELETE FROM save_locations WHERE id = ?2 AND game_id = ?1 AND origin = 'user'",
            params![game_id, location_id],
        )?;
        Ok(())
    }

    // ---- backups ---------------------------------------------------------

    pub fn next_generation(&self, game_id: i64, device_id: &str) -> Result<i64> {
        Ok(self.c().query_row(
            "SELECT COALESCE(MAX(generation), 0) + 1 FROM backups WHERE game_id = ?1 AND device_id = ?2",
            params![game_id, device_id],
            |r| r.get(0),
        )?)
    }

    pub fn insert_backup(&self, b: &NewBackup<'_>) -> Result<i64> {
        let generation = self.next_generation(b.game_id, b.device_id)?;
        let c = self.c();
        c.execute(
            "INSERT INTO backups(game_id, device_id, generation, created_at, path, size, original_size, file_count,
                compression, level, content_hash, file_hash, fingerprint, status, trigger, note, source, data_hash,
                encrypted, origin_hub, sync_hash, parent_hash)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, 'ok', ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21)",
            params![
                b.game_id,
                b.device_id,
                generation,
                b.created_at,
                b.path,
                b.size,
                b.original_size,
                b.file_count,
                b.compression,
                b.level,
                b.content_hash,
                b.file_hash,
                b.fingerprint,
                b.trigger,
                b.note,
                b.source,
                b.data_hash,
                b.encrypted,
                b.origin_hub,
                b.sync_hash,
                b.parent_hash
            ],
        )?;
        Ok(c.last_insert_rowid())
    }

    pub fn backup(&self, id: i64) -> Result<Backup> {
        self.c()
            .query_row(&format!("{BACKUP_SELECT} WHERE b.id = ?1"), [id], backup_from_row)
            .optional()?
            .ok_or_else(|| Error::not_found(format!("backup {id}")))
    }

    /// Backups, newest first: of one game, and/or of one user's games.
    pub fn backups(&self, user_id: Option<i64>, game_id: Option<i64>, limit: i64) -> Result<Vec<Backup>> {
        let c = self.c();
        let mut st = c.prepare(&format!(
            "{BACKUP_SELECT} WHERE (?1 IS NULL OR g.user_id = ?1) AND (?2 IS NULL OR b.game_id = ?2)
             ORDER BY b.created_at DESC, b.id DESC LIMIT ?3"
        ))?;
        let rows = st.query_map(params![user_id, game_id, limit], backup_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn latest_backup(&self, game_id: i64, device_id: &str) -> Result<Option<Backup>> {
        Ok(self
            .c()
            .query_row(
                &format!(
                    "{BACKUP_SELECT} WHERE b.game_id = ?1 AND b.device_id = ?2 AND b.status NOT IN ('missing','corrupt')
                     ORDER BY b.created_at DESC, b.id DESC LIMIT 1"
                ),
                params![game_id, device_id],
                backup_from_row,
            )
            .optional()?)
    }

    pub fn set_backup_status(&self, id: i64, status: &str, verified: bool) -> Result<()> {
        let c = self.c();
        if verified {
            c.execute(
                "UPDATE backups SET status = ?2, verified_at = ?3 WHERE id = ?1",
                params![id, status, now_iso()],
            )?;
        } else {
            c.execute("UPDATE backups SET status = ?2 WHERE id = ?1", params![id, status])?;
        }
        Ok(())
    }

    pub fn set_backup_pinned(&self, id: i64, pinned: bool) -> Result<()> {
        self.c().execute("UPDATE backups SET pinned = ?2 WHERE id = ?1", params![id, pinned])?;
        Ok(())
    }

    pub fn set_backup_note(&self, id: i64, note: &str) -> Result<()> {
        self.c().execute("UPDATE backups SET note = ?2 WHERE id = ?1", params![id, note])?;
        Ok(())
    }

    /// After recompression: new size, codec and file hash (content is unchanged).
    pub fn set_backup_archive(&self, id: i64, size: i64, compression: &str, level: i64, file_hash: &str) -> Result<()> {
        self.c().execute(
            "UPDATE backups SET size = ?2, compression = ?3, level = ?4, file_hash = ?5, status = 'ok', hub_id = NULL WHERE id = ?1",
            params![id, size, compression, level, file_hash],
        )?;
        Ok(())
    }

    /// The saves were rewritten with identical bytes: the last backup still matches them.
    pub fn set_backup_fingerprint(&self, id: i64, fingerprint: &str) -> Result<()> {
        self.c().execute("UPDATE backups SET fingerprint = ?2 WHERE id = ?1", params![id, fingerprint])?;
        Ok(())
    }

    /// Archives whose last verification is older than `days` (or never ran), oldest first.
    pub fn backups_to_verify(&self, days: u32, limit: i64) -> Result<Vec<i64>> {
        let c = self.c();
        let mut st = c.prepare(
            "SELECT id FROM backups WHERE status IN ('ok', 'verified')
               AND (verified_at IS NULL OR verified_at < strftime('%Y-%m-%dT%H:%M:%SZ', 'now', ?1))
             ORDER BY COALESCE(verified_at, created_at) LIMIT ?2",
        )?;
        let rows = st.query_map(params![format!("-{days} days"), limit], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn set_backup_hub_id(&self, id: i64, hub_id: i64) -> Result<()> {
        self.c().execute("UPDATE backups SET hub_id = ?2 WHERE id = ?1", params![id, hub_id])?;
        Ok(())
    }

    pub fn delete_backup_row(&self, id: i64) -> Result<()> {
        self.c().execute("DELETE FROM backups WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Backups of a game on a device, newest first (retention input).
    pub fn device_backups(&self, game_id: i64, device_id: &str) -> Result<Vec<Backup>> {
        let c = self.c();
        let mut st = c.prepare(&format!(
            "{BACKUP_SELECT} WHERE b.game_id = ?1 AND b.device_id = ?2 ORDER BY b.created_at DESC, b.id DESC"
        ))?;
        let rows = st.query_map(params![game_id, device_id], backup_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn backups_pending_hub(&self, device_id: &str) -> Result<Vec<Backup>> {
        let c = self.c();
        let mut st = c.prepare(&format!(
            "{BACKUP_SELECT} WHERE b.device_id = ?1 AND b.hub_id IS NULL AND b.status IN ('ok', 'verified')
             ORDER BY b.created_at"
        ))?;
        let rows = st.query_map([device_id], backup_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn backup_by_content(&self, game_id: i64, device_id: &str, content_hash: &str) -> Result<Option<i64>> {
        Ok(self
            .c()
            .query_row(
                "SELECT id FROM backups WHERE game_id = ?1 AND device_id = ?2 AND content_hash = ?3 LIMIT 1",
                params![game_id, device_id, content_hash],
                |r| r.get(0),
            )
            .optional()?)
    }

    // ---- events ----------------------------------------------------------

    pub fn log(
        &self,
        user_id: Option<i64>,
        level: &str,
        kind: &str,
        game_id: Option<i64>,
        message: &str,
        data: &Value,
    ) -> Result<Event> {
        let ts = now_iso();
        let c = self.c();
        // An event about a game belongs to the game's owner.
        let user_id = match (user_id, game_id) {
            (Some(u), _) => Some(u),
            (None, Some(g)) => c.query_row("SELECT user_id FROM games WHERE id = ?1", [g], |r| r.get(0)).optional()?,
            _ => None,
        };
        c.execute(
            "INSERT INTO events(ts, level, kind, game_id, message, data, user_id) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![ts, level, kind, game_id, message, data.to_string(), user_id],
        )?;
        let id = c.last_insert_rowid();
        // Keep the log bounded.
        c.execute("DELETE FROM events WHERE id <= ?1 - 5000", [id])?;
        Ok(Event {
            id,
            ts,
            level: level.into(),
            kind: kind.into(),
            game_id,
            message: message.into(),
            data: data.clone(),
            user_id,
        })
    }

    /// Advance the read cursor monotonically, and only to an event visible to this account.
    pub fn read_notifications(&self, user: i64, admin: bool, through: i64) -> Result<i64> {
        let c = self.c();
        c.query_row(
            "INSERT INTO meta(key,value)
             SELECT ?1, CAST(id AS TEXT) FROM events WHERE id=?2 AND (user_id=?3 OR (?4 AND user_id IS NULL))
             ON CONFLICT(key) DO UPDATE SET value=CAST(MAX(CAST(meta.value AS INTEGER),?2) AS TEXT)
             RETURNING CAST(value AS INTEGER)",
            params![format!("notifications_read:{user}"), through, user, admin],
            |r| r.get(0),
        )
        .optional()?
        .ok_or_else(|| Error::not_found("notification"))
    }

    /// Apply the notification filter before paging so unrelated activity cannot
    /// displace a warning from the inbox.
    pub fn notifications(&self, user: i64, admin: bool) -> Result<Vec<Event>> {
        self.event_rows(user, admin, None, 100, None, true)
    }

    /// A user's events (plus system-wide ones for admins), newest first.
    pub fn events(
        &self,
        user_id: i64,
        admin: bool,
        game_id: Option<i64>,
        limit: i64,
        before: Option<i64>,
    ) -> Result<Vec<Event>> {
        self.event_rows(user_id, admin, game_id, limit, before, false)
    }

    fn event_rows(
        &self,
        user_id: i64,
        admin: bool,
        game_id: Option<i64>,
        limit: i64,
        before: Option<i64>,
        notifications_only: bool,
    ) -> Result<Vec<Event>> {
        let c = self.c();
        let mut st = c.prepare(
            "SELECT id, ts, level, kind, game_id, message, data, user_id FROM events
             WHERE (user_id = ?4 OR (?5 AND user_id IS NULL))
               AND (?1 IS NULL OR game_id = ?1) AND (?2 IS NULL OR id < ?2)
               AND (NOT ?6 OR level IN ('error','warning')
                    OR kind IN ('backup','restore','scan','sync','verify','hub','play','watch'))
             ORDER BY id DESC LIMIT ?3",
        )?;
        let rows = st.query_map(params![game_id, before, limit, user_id, admin, notifications_only], |r| {
            Ok(Event {
                id: r.get(0)?,
                ts: r.get(1)?,
                level: r.get(2)?,
                kind: r.get(3)?,
                game_id: r.get(4)?,
                message: r.get(5)?,
                data: serde_json::from_str(&r.get::<_, String>(6)?).unwrap_or(Value::Null),
                user_id: r.get(7)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    // ---- auth --------------------------------------------------------------

    /// Whether an admin can log in (has a password): remote access is possible.
    pub fn admin_has_password(&self) -> Result<bool> {
        Ok(self.c().query_row(
            "SELECT EXISTS(SELECT 1 FROM users WHERE role = 'admin' AND password_hash != '' AND disabled = 0)",
            [],
            |r| r.get(0),
        )?)
    }

    pub fn create_user(&self, username: &str, password_hash: &str, role: &str, display_name: &str) -> Result<i64> {
        let c = self.c();
        let taken: bool =
            c.query_row("SELECT EXISTS(SELECT 1 FROM users WHERE username = ?1)", [username], |r| r.get(0))?;
        if taken {
            return Err(Error::Conflict(format!("the username \"{username}\" is taken")));
        }
        c.execute(
            "INSERT INTO users(username, password_hash, created_at, role, display_name) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![username, password_hash, now_iso(), role, display_name],
        )?;
        Ok(c.last_insert_rowid())
    }

    /// `(id, password hash, role, disabled)` by username.
    pub fn user_by_name(&self, username: &str) -> Result<Option<(i64, String, String, bool)>> {
        Ok(self
            .c()
            .query_row(
                "SELECT id, password_hash, role, disabled FROM users WHERE username = ?1 COLLATE NOCASE",
                [username],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?)
    }

    pub fn users(&self) -> Result<Vec<User>> {
        let c = self.c();
        let mut st = c.prepare(
            "SELECT u.id, u.username, u.display_name, u.role, u.quota_bytes, u.disabled, u.password_hash != '', u.created_at,
                (SELECT COALESCE(SUM(b.size), 0) FROM backups b JOIN games g ON g.id = b.game_id WHERE g.user_id = u.id),
                (SELECT COUNT(*) FROM games g WHERE g.user_id = u.id),
                (SELECT COUNT(*) FROM devices d WHERE d.user_id = u.id)
             FROM users u ORDER BY u.id",
        )?;
        let rows = st.query_map([], |r| {
            Ok(User {
                id: r.get(0)?,
                username: r.get(1)?,
                display_name: r.get(2)?,
                role: r.get(3)?,
                quota_bytes: r.get(4)?,
                disabled: r.get(5)?,
                has_password: r.get(6)?,
                created_at: r.get(7)?,
                used_bytes: r.get(8)?,
                games: r.get(9)?,
                devices: r.get(10)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn user(&self, id: i64) -> Result<User> {
        self.users()?.into_iter().find(|u| u.id == id).ok_or_else(|| Error::not_found(format!("user {id}")))
    }

    pub fn update_user(
        &self,
        id: i64,
        display_name: Option<&str>,
        role: Option<&str>,
        quota_bytes: Option<i64>,
        disabled: Option<bool>,
        username: Option<&str>,
    ) -> Result<()> {
        let c = self.c();
        if let Some(v) = display_name {
            c.execute("UPDATE users SET display_name = ?2 WHERE id = ?1", params![id, v])?;
        }
        if let Some(v) = role {
            c.execute("UPDATE users SET role = ?2 WHERE id = ?1", params![id, v])?;
        }
        if let Some(v) = quota_bytes {
            c.execute("UPDATE users SET quota_bytes = ?2 WHERE id = ?1", params![id, v.max(0)])?;
        }
        if let Some(v) = disabled {
            c.execute("UPDATE users SET disabled = ?2 WHERE id = ?1", params![id, v])?;
            if v {
                c.execute("DELETE FROM sessions WHERE user_id = ?1", [id])?;
            }
        }
        if let Some(v) = username {
            c.execute("UPDATE users SET username = ?2 WHERE id = ?1", params![id, v])?;
        }
        Ok(())
    }

    pub fn delete_user(&self, id: i64) -> Result<()> {
        let c = self.c();
        let admins: i64 =
            c.query_row("SELECT COUNT(*) FROM users WHERE role = 'admin' AND id != ?1", [id], |r| r.get(0))?;
        let is_admin: bool = c
            .query_row("SELECT role = 'admin' FROM users WHERE id = ?1", [id], |r| r.get(0))
            .optional()?
            .unwrap_or(false);
        if is_admin && admins == 0 {
            return Err(Error::Conflict("the last admin cannot be removed".into()));
        }
        c.execute("DELETE FROM tokens WHERE user_id = ?1", [id])?;
        c.execute("DELETE FROM devices WHERE user_id = ?1 AND is_local = 0", [id])?;
        c.execute("DELETE FROM users WHERE id = ?1", [id])?;
        Ok(())
    }

    pub fn user_prefs(&self, id: i64) -> Result<Value> {
        let s: String = self.c().query_row("SELECT prefs FROM users WHERE id = ?1", [id], |r| r.get(0))?;
        Ok(serde_json::from_str(&s).unwrap_or(Value::Object(Default::default())))
    }

    pub fn set_user_prefs(&self, id: i64, prefs: &Value) -> Result<()> {
        self.c().execute("UPDATE users SET prefs = ?2 WHERE id = ?1", params![id, prefs.to_string()])?;
        Ok(())
    }

    /// Bytes of backups a user's games take (quota accounting).
    pub fn user_usage(&self, id: i64) -> Result<(i64, i64)> {
        Ok(self.c().query_row(
            "SELECT (SELECT COALESCE(SUM(b.size), 0) FROM backups b JOIN games g ON g.id = b.game_id WHERE g.user_id = ?1),
                    (SELECT quota_bytes FROM users WHERE id = ?1)",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    }

    pub fn set_password(&self, user_id: i64, password_hash: &str) -> Result<()> {
        let c = self.c();
        c.execute("UPDATE users SET password_hash = ?2 WHERE id = ?1", params![user_id, password_hash])?;
        c.execute("DELETE FROM sessions WHERE user_id = ?1", [user_id])?;
        Ok(())
    }

    pub fn create_session(&self, id: &str, user_id: i64, expires_at: &str) -> Result<()> {
        self.c().execute(
            "INSERT INTO sessions(id, user_id, created_at, expires_at) VALUES (?1, ?2, ?3, ?4)",
            params![id, user_id, now_iso(), expires_at],
        )?;
        Ok(())
    }

    /// `(user id, role)` of a live session of an enabled user.
    pub fn session_user(&self, id: &str) -> Result<Option<(i64, String)>> {
        let c = self.c();
        c.execute("DELETE FROM sessions WHERE expires_at < ?1", [now_iso()])?;
        Ok(c.query_row(
            "SELECT u.id, u.role FROM sessions s JOIN users u ON u.id = s.user_id WHERE s.id = ?1 AND u.disabled = 0",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
    }

    pub fn create_invite(&self, code: &str, role: &str, created_by: i64, expires_at: &str) -> Result<()> {
        self.c().execute(
            "INSERT INTO invites(code, role, created_by, created_at, expires_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![code, role, created_by, now_iso(), expires_at],
        )?;
        Ok(())
    }

    /// The role an unused, unexpired invite grants.
    pub fn invite_role(&self, code: &str) -> Result<Option<String>> {
        Ok(self
            .c()
            .query_row(
                "SELECT role FROM invites WHERE code = ?1 AND used_by IS NULL AND expires_at >= ?2",
                params![code, now_iso()],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn use_invite(&self, code: &str, user_id: i64) -> Result<()> {
        self.c().execute("UPDATE invites SET used_by = ?2 WHERE code = ?1", params![code, user_id])?;
        Ok(())
    }

    pub fn invites(&self) -> Result<Vec<Value>> {
        let c = self.c();
        let mut st = c.prepare(
            "SELECT code, role, created_at, expires_at FROM invites WHERE used_by IS NULL AND expires_at >= ?1 ORDER BY created_at DESC",
        )?;
        let rows = st.query_map([now_iso()], |r| {
            Ok(serde_json::json!({"code": r.get::<_, String>(0)?, "role": r.get::<_, String>(1)?,
                "created_at": r.get::<_, String>(2)?, "expires_at": r.get::<_, String>(3)?}))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn delete_invite(&self, code: &str) -> Result<()> {
        self.c().execute("DELETE FROM invites WHERE code = ?1", [code])?;
        Ok(())
    }

    pub fn delete_session(&self, id: &str) -> Result<()> {
        self.c().execute("DELETE FROM sessions WHERE id = ?1", [id])?;
        Ok(())
    }

    pub fn create_token(
        &self,
        user_id: i64,
        name: &str,
        prefix: &str,
        hash: &str,
        device_id: Option<&str>,
    ) -> Result<i64> {
        let c = self.c();
        c.execute(
            "INSERT INTO tokens(name, prefix, hash, device_id, created_at, user_id) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![name, prefix, hash, device_id, now_iso(), user_id],
        )?;
        Ok(c.last_insert_rowid())
    }

    /// Look a token up by its hash (enabled owners only); returns
    /// `(id, device_id, user_id, role)` and stamps last use.
    pub fn token_by_hash(&self, hash: &str) -> Result<Option<TokenOwner>> {
        let c = self.c();
        let row: Option<TokenOwner> = c
            .query_row(
                "SELECT t.id, t.device_id, u.id, u.role FROM tokens t JOIN users u ON u.id = t.user_id
                 WHERE t.hash = ?1 AND u.disabled = 0",
                [hash],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        if let Some((id, device, _, _)) = &row {
            c.execute("UPDATE tokens SET last_used_at = ?2 WHERE id = ?1", params![id, now_iso()])?;
            if let Some(d) = device {
                c.execute("UPDATE devices SET last_seen_at = ?2 WHERE id = ?1", params![d, now_iso()])?;
            }
        }
        Ok(row)
    }

    pub fn tokens(&self, user_id: i64) -> Result<Vec<Value>> {
        let c = self.c();
        let mut st = c.prepare(
            "SELECT id, name, prefix, device_id, created_at, last_used_at FROM tokens WHERE user_id = ?1 ORDER BY created_at DESC",
        )?;
        let rows = st.query_map([user_id], |r| {
            Ok(serde_json::json!({
                "id": r.get::<_, i64>(0)?, "name": r.get::<_, String>(1)?, "prefix": r.get::<_, String>(2)?,
                "device_id": r.get::<_, Option<String>>(3)?, "created_at": r.get::<_, String>(4)?,
                "last_used_at": r.get::<_, Option<String>>(5)?,
            }))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn delete_token(&self, user_id: i64, id: i64) -> Result<()> {
        self.c().execute("DELETE FROM tokens WHERE id = ?1 AND user_id = ?2", params![id, user_id])?;
        Ok(())
    }

    pub fn create_pairing_code(&self, code: &str, user_id: i64, expires_at: &str) -> Result<()> {
        let c = self.c();
        c.execute("DELETE FROM pairing_codes WHERE expires_at < ?1", [now_iso()])?;
        c.execute(
            "INSERT INTO pairing_codes(code, created_at, expires_at, user_id) VALUES (?1, ?2, ?3, ?4)",
            params![code, now_iso(), expires_at, user_id],
        )?;
        Ok(())
    }

    /// Consume a pairing code; the user the device will belong to.
    pub fn take_pairing_code(&self, code: &str) -> Result<Option<i64>> {
        let c = self.c();
        let user: Option<Option<i64>> = c
            .query_row(
                "SELECT user_id FROM pairing_codes WHERE code = ?1 AND expires_at >= ?2",
                params![code, now_iso()],
                |r| r.get(0),
            )
            .optional()?;
        c.execute("DELETE FROM pairing_codes WHERE code = ?1", [code])?;
        Ok(match user {
            Some(Some(u)) => Some(u),
            Some(None) => Some(c.query_row("SELECT MIN(id) FROM users WHERE role = 'admin'", [], |r| r.get(0))?),
            None => None,
        })
    }

    // ---- backup manifests, sessions, metadata ------------------------------

    pub fn insert_backup_files(&self, backup_id: i64, files: &[FileRecord]) -> Result<()> {
        let mut c = self.c();
        let tx = c.transaction()?;
        {
            let mut st = tx.prepare(
                "INSERT OR REPLACE INTO backup_files(backup_id, path, size, mtime, sha256) VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for f in files {
                st.execute(params![backup_id, f.path, f.size, f.mtime, f.sha256])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn backup_files(&self, backup_id: i64) -> Result<Vec<FileRecord>> {
        let c = self.c();
        let mut st =
            c.prepare("SELECT path, size, mtime, sha256 FROM backup_files WHERE backup_id = ?1 ORDER BY path")?;
        let rows = st.query_map([backup_id], |r| {
            Ok(FileRecord { path: r.get(0)?, size: r.get(1)?, mtime: r.get(2)?, sha256: r.get(3)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn start_session(&self, game_id: i64, device_id: &str) -> Result<i64> {
        let c = self.c();
        c.execute(
            "INSERT INTO play_sessions(game_id, device_id, started_at) VALUES (?1, ?2, ?3)",
            params![game_id, device_id, now_iso()],
        )?;
        Ok(c.last_insert_rowid())
    }

    /// Close a session; returns its length in seconds.
    pub fn end_session(&self, id: i64) -> Result<i64> {
        let c = self.c();
        let started: String = c.query_row("SELECT started_at FROM play_sessions WHERE id = ?1", [id], |r| r.get(0))?;
        let secs = crate::util::parse_iso(&started)
            .map_or(0, |t| (time::OffsetDateTime::now_utc() - t).whole_seconds().max(0));
        c.execute("UPDATE play_sessions SET ended_at = ?2, seconds = ?3 WHERE id = ?1", params![id, now_iso(), secs])?;
        Ok(secs)
    }

    /// Sessions left open by a crash or shutdown are closed at their start time.
    pub fn close_stale_sessions(&self) -> Result<()> {
        self.c().execute("UPDATE play_sessions SET ended_at = started_at WHERE ended_at IS NULL", [])?;
        Ok(())
    }

    pub fn sessions(&self, game_id: i64, limit: i64) -> Result<Vec<PlaySession>> {
        let c = self.c();
        let mut st = c.prepare(
            "SELECT id, game_id, device_id, started_at, ended_at, seconds FROM play_sessions
             WHERE game_id = ?1 ORDER BY started_at DESC LIMIT ?2",
        )?;
        let rows = st.query_map(params![game_id, limit], |r| {
            Ok(PlaySession {
                id: r.get(0)?,
                game_id: r.get(1)?,
                device_id: r.get(2)?,
                started_at: r.get(3)?,
                ended_at: r.get(4)?,
                seconds: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn meta_cache(&self, key: &str) -> Result<Option<(Value, String)>> {
        Ok(self
            .c()
            .query_row("SELECT data, fetched_at FROM meta_cache WHERE key = ?1", [key], |r| {
                Ok((serde_json::from_str(&r.get::<_, String>(0)?).unwrap_or(Value::Null), r.get(1)?))
            })
            .optional()?)
    }

    pub fn set_meta_cache(&self, key: &str, data: &Value) -> Result<()> {
        self.c().execute(
            "INSERT INTO meta_cache(key, data, fetched_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET data = excluded.data, fetched_at = excluded.fetched_at",
            params![key, data.to_string(), now_iso()],
        )?;
        Ok(())
    }

    /// Backups per day for a user (activity heatmap), last `days` days.
    pub fn backup_activity(&self, user_id: i64, days: i64) -> Result<Vec<(String, i64, i64)>> {
        let c = self.c();
        let mut st = c.prepare(
            "SELECT substr(b.created_at, 1, 10) AS day, COUNT(*), COALESCE(SUM(b.size), 0)
             FROM backups b JOIN games g ON g.id = b.game_id
             WHERE g.user_id = ?1 AND b.created_at >= strftime('%Y-%m-%dT00:00:00Z', 'now', ?2)
             GROUP BY day ORDER BY day",
        )?;
        let rows =
            st.query_map(params![user_id, format!("-{days} days")], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// `(title, game id, bytes, count)` of a user's backups by game, largest first.
    pub fn storage_by_game(&self, user_id: i64, limit: i64) -> Result<Vec<(String, i64, i64, i64)>> {
        let c = self.c();
        let mut st = c.prepare(
            "SELECT COALESCE(g.title_override, g.title), g.id, COALESCE(SUM(b.size), 0), COUNT(b.id)
             FROM games g JOIN backups b ON b.game_id = g.id WHERE g.user_id = ?1
             GROUP BY g.id ORDER BY 3 DESC LIMIT ?2",
        )?;
        let rows = st.query_map(params![user_id, limit], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    // ---- art -------------------------------------------------------------

    pub fn set_art(&self, game_id: i64, kind: &str, path: &str, source_url: &str) -> Result<()> {
        self.c().execute(
            "INSERT INTO art(game_id, kind, path, source_url, updated_at) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(game_id, kind) DO UPDATE SET path = excluded.path, source_url = excluded.source_url, updated_at = excluded.updated_at
             WHERE excluded.source_url LIKE 'picked:%' OR excluded.source_url = 'upload'
             OR (art.source_url NOT LIKE 'picked:%' AND art.source_url <> 'upload')",
            params![game_id, kind, path, source_url, now_iso()],
        )?;
        Ok(())
    }

    pub fn art(&self, game_id: i64, kind: &str) -> Result<Option<String>> {
        Ok(self
            .c()
            .query_row("SELECT path FROM art WHERE game_id = ?1 AND kind = ?2", params![game_id, kind], |r| r.get(0))
            .optional()?)
    }

    pub fn art_kinds(&self, game_id: i64) -> Result<Vec<String>> {
        let c = self.c();
        let mut st = c.prepare("SELECT kind FROM art WHERE game_id = ?1")?;
        let rows = st.query_map([game_id], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn picked_art(&self, game_id: i64, kind: &str) -> Result<bool> {
        Ok(self.c().query_row(
            "SELECT EXISTS(SELECT 1 FROM art WHERE game_id=?1 AND kind=?2
            AND (source_url='upload' OR source_url LIKE 'picked:%'))",
            params![game_id, kind],
            |r| r.get(0),
        )?)
    }

    pub fn clear_art(&self, game_id: i64) -> Result<()> {
        self.c().execute("DELETE FROM art WHERE game_id = ?1", [game_id])?;
        Ok(())
    }

    pub fn stats(&self, user_id: i64) -> Result<Value> {
        let c = self.c();
        let q = |sql: &str| -> rusqlite::Result<i64> { c.query_row(sql, [user_id], |r| r.get(0)) };
        let b = "FROM backups b JOIN games g ON g.id = b.game_id WHERE g.user_id = ?1";
        Ok(serde_json::json!({
            "games": q("SELECT COUNT(*) FROM games WHERE user_id = ?1 AND hidden = 0 AND (installed = 1 OR custom = 1)")?,
            "tracked": q("SELECT COUNT(*) FROM games WHERE user_id = ?1 AND hidden = 0 AND tracked = 1 AND (installed = 1 OR custom = 1)")?,
            "backups": q(&format!("SELECT COUNT(*) {b} AND b.status != 'missing'"))?,
            "backup_bytes": q(&format!("SELECT COALESCE(SUM(b.size), 0) {b} AND b.status != 'missing'"))?,
            "original_bytes": q(&format!("SELECT COALESCE(SUM(b.original_size), 0) {b} AND b.status != 'missing'"))?,
            "devices": q("SELECT COUNT(*) FROM devices WHERE user_id = ?1")?,
            "corrupt": q(&format!("SELECT COUNT(*) {b} AND b.status = 'corrupt'"))?,
            "played_seconds": q("SELECT COALESCE(SUM(p.seconds), 0) FROM play_sessions p JOIN games g ON g.id = p.game_id WHERE g.user_id = ?1")?,
        }))
    }
}

/// Status from the fingerprint of the latest local backup vs. the current saves.
fn refine_status(mut g: Game, last_fingerprint: Option<String>, paths: Option<String>) -> Game {
    if (g.status == "changed" || g.status == "protected")
        && let (Some(fp), Some(paths)) = (last_fingerprint, paths)
    {
        let mut roots: Vec<std::path::PathBuf> = paths.split('\u{1e}').map(std::path::PathBuf::from).collect();
        roots.sort();
        roots.dedup();
        let now = crate::util::fingerprint_filtered(&roots, &g.include, &g.exclude);
        g.status = if now == fp { "protected" } else { "changed" }.into();
    }
    g
}
