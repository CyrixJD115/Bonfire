//! Storage for the v3 features: sync state between devices, device commands, replication
//! peers, per-game schedules and reminder snoozes, moving backups, new-game prompts.

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::model::Backup;
use crate::store::{BACKUP_SELECT, Db, backup_from_row};
use crate::util::now_iso;
use crate::{Error, Result};

/// Where a game stands between this device and the person's other devices.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SyncState {
    pub game_id: i64,
    /// The saves both sides last agreed on (a backup's `data_hash`).
    pub base_hash: String,
    pub base_at: Option<String>,
    /// `in_sync`, `remote_newer` or `conflict`.
    pub state: String,
    /// The other device's newest backup when it differs ([`RemoteBackup`]).
    pub remote: Option<RemoteBackup>,
    /// A remote save the person decided against (not offered again).
    pub dismissed: String,
    pub updated_at: String,
}

/// The newest backup of a game made on another device.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RemoteBackup {
    /// The backup id where it lives: on the hub (`source = "hub"`) or in this database.
    pub id: i64,
    pub source: String,
    pub game_key: String,
    pub device_id: String,
    pub device_name: String,
    pub created_at: String,
    /// The saves' identity (`manifest::sync_hash`), comparable across devices.
    pub sync_hash: String,
    /// The saves it was made from, and further back (newest first): its history.
    #[serde(default)]
    pub parent_hash: String,
    #[serde(default)]
    pub ancestors: Vec<String>,
    pub size: i64,
    pub file_count: i64,
    #[serde(default)]
    pub encrypted: bool,
}

/// A request for a device, queued on the hub ("restore this backup").
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceCommand {
    pub id: i64,
    pub device_id: String,
    pub device_name: String,
    pub user_id: i64,
    pub kind: String,
    pub backup_id: i64,
    pub game_title: String,
    pub backup_created_at: String,
    pub status: String,
    pub message: String,
    pub created_at: String,
    pub updated_at: String,
}

/// A hub this hub replicates with.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Peer {
    pub id: i64,
    pub name: String,
    pub url: String,
    #[serde(skip_serializing)]
    pub token: String,
    /// `push`, `pull` or `both`.
    pub direction: String,
    pub interval_minutes: i64,
    pub enabled: bool,
    pub last_sync_at: Option<String>,
    pub last_result: Value,
    pub created_at: String,
}

fn sync_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<SyncState> {
    Ok(SyncState {
        game_id: r.get(0)?,
        base_hash: r.get(1)?,
        base_at: r.get(2)?,
        state: r.get(3)?,
        remote: serde_json::from_str(&r.get::<_, String>(4)?).ok().flatten(),
        dismissed: r.get(5)?,
        updated_at: r.get(6)?,
    })
}

const COMMAND_SELECT: &str = "SELECT c.id, c.device_id, COALESCE(d.name, c.device_id), c.user_id, c.kind, c.backup_id,
       COALESCE(COALESCE(g.title_override, g.title), ''), COALESCE(b.created_at, ''), c.status, c.message, c.created_at, c.updated_at
FROM device_commands c LEFT JOIN devices d ON d.id = c.device_id
LEFT JOIN backups b ON b.id = c.backup_id LEFT JOIN games g ON g.id = b.game_id";

fn command_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<DeviceCommand> {
    Ok(DeviceCommand {
        id: r.get(0)?,
        device_id: r.get(1)?,
        device_name: r.get(2)?,
        user_id: r.get(3)?,
        kind: r.get(4)?,
        backup_id: r.get(5)?,
        game_title: r.get(6)?,
        backup_created_at: r.get(7)?,
        status: r.get(8)?,
        message: r.get(9)?,
        created_at: r.get(10)?,
        updated_at: r.get(11)?,
    })
}

const PEER_SELECT: &str = "SELECT id, name, url, token, direction, interval_minutes, enabled, last_sync_at, last_result, created_at FROM peers";

fn peer_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Peer> {
    Ok(Peer {
        id: r.get(0)?,
        name: r.get(1)?,
        url: r.get(2)?,
        token: r.get(3)?,
        direction: r.get(4)?,
        interval_minutes: r.get(5)?,
        enabled: r.get(6)?,
        last_sync_at: r.get(7)?,
        last_result: serde_json::from_str(&r.get::<_, String>(8)?).unwrap_or(Value::Null),
        created_at: r.get(9)?,
    })
}

impl Db {
    // ---- sync state ------------------------------------------------------

    pub fn sync_state(&self, game_id: i64) -> Result<Option<SyncState>> {
        Ok(self
            .c()
            .query_row(
                "SELECT game_id, base_hash, base_at, state, remote, dismissed, updated_at FROM sync_state WHERE game_id = ?1",
                [game_id],
                sync_from_row,
            )
            .optional()?)
    }

    /// Every game of a user that is not in step with the other devices.
    pub fn sync_issues(&self, user_id: i64) -> Result<Vec<SyncState>> {
        let c = self.c();
        let mut st = c.prepare(
            "SELECT y.game_id, y.base_hash, y.base_at, y.state, y.remote, y.dismissed, y.updated_at
             FROM sync_state y JOIN games g ON g.id = y.game_id
             WHERE g.user_id = ?1 AND y.state != 'in_sync' ORDER BY y.updated_at DESC",
        )?;
        let rows = st.query_map([user_id], sync_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn set_sync_state(&self, s: &SyncState) -> Result<()> {
        self.c().execute(
            "INSERT INTO sync_state(game_id, base_hash, base_at, state, remote, dismissed, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(game_id) DO UPDATE SET base_hash = excluded.base_hash, base_at = excluded.base_at,
                state = excluded.state, remote = excluded.remote, dismissed = excluded.dismissed,
                updated_at = excluded.updated_at",
            params![
                s.game_id,
                s.base_hash,
                s.base_at,
                s.state,
                serde_json::to_string(&s.remote)?,
                s.dismissed,
                now_iso()
            ],
        )?;
        Ok(())
    }

    /// Per game of a user: the newest backup made on any device other than `device_id`.
    pub fn latest_from_other_devices(&self, user_id: i64, device_id: &str) -> Result<Vec<RemoteBackup>> {
        self.latest_from_other_devices_for(user_id, device_id, None)
    }

    /// [`Db::latest_from_other_devices`], optionally for one game key only.
    pub fn latest_from_other_devices_for(
        &self,
        user_id: i64,
        device_id: &str,
        game_key: Option<&str>,
    ) -> Result<Vec<RemoteBackup>> {
        let c = self.c();
        let mut st = c.prepare(
            "SELECT b.id, g.key, b.device_id, COALESCE(d.name, b.device_id), b.created_at, b.sync_hash, b.size,
                    b.file_count, b.encrypted, b.parent_hash, b.game_id
             FROM backups b JOIN games g ON g.id = b.game_id LEFT JOIN devices d ON d.id = b.device_id
             WHERE g.user_id = ?1 AND b.device_id != ?2 AND b.status NOT IN ('missing', 'corrupt')
               AND (?3 IS NULL OR g.key = ?3)
               AND b.trigger != 'pre-restore' AND b.origin_hub = ''
               AND b.id = (SELECT b2.id FROM backups b2 WHERE b2.game_id = b.game_id AND b2.device_id != ?2
                           AND b2.status NOT IN ('missing', 'corrupt') AND b2.trigger != 'pre-restore'
                           AND b2.origin_hub = '' AND b2.source != 'hub'
                           ORDER BY b2.created_at DESC, b2.id DESC LIMIT 1)",
        )?;
        let rows = st.query_map(params![user_id, device_id, game_key], |r| {
            Ok((
                r.get::<_, i64>(10)?,
                RemoteBackup {
                    id: r.get(0)?,
                    source: "local".into(),
                    game_key: r.get(1)?,
                    device_id: r.get(2)?,
                    device_name: r.get(3)?,
                    created_at: r.get(4)?,
                    sync_hash: r.get(5)?,
                    size: r.get(6)?,
                    file_count: r.get(7)?,
                    encrypted: r.get(8)?,
                    parent_hash: r.get(9)?,
                    ancestors: Vec::new(),
                },
            ))
        })?;
        let rows: Vec<(i64, RemoteBackup)> = rows.collect::<rusqlite::Result<_>>()?;
        drop(st);
        // Follow each save's parents through the game's backups (any device).
        let mut out = Vec::with_capacity(rows.len());
        for (game_id, mut r) in rows {
            let mut st =
                c.prepare("SELECT sync_hash, parent_hash FROM backups WHERE game_id = ?1 AND sync_hash != ''")?;
            let links: std::collections::HashMap<String, String> = st
                .query_map([game_id], |x| Ok((x.get::<_, String>(0)?, x.get::<_, String>(1)?)))?
                .filter_map(std::result::Result::ok)
                .collect();
            let mut next = r.parent_hash.clone();
            while !next.is_empty() && r.ancestors.len() < 200 && !r.ancestors.contains(&next) {
                r.ancestors.push(next.clone());
                next = links.get(&next).cloned().unwrap_or_default();
            }
            out.push(r);
        }
        Ok(out)
    }

    pub fn backup_by_hub_id(&self, hub_id: i64) -> Result<Option<i64>> {
        Ok(self.c().query_row("SELECT id FROM backups WHERE hub_id = ?1", [hub_id], |r| r.get(0)).optional()?)
    }

    /// Remember another device's name (backups downloaded from the hub show it).
    pub fn upsert_device_name(&self, id: &str, name: &str, user_id: i64) -> Result<()> {
        let now = now_iso();
        self.c().execute(
            "INSERT INTO devices(id, name, platform, is_local, last_seen_at, created_at, user_id) VALUES (?1, ?2, '', 0, NULL, ?3, ?4)
             ON CONFLICT(id) DO UPDATE SET name = excluded.name WHERE devices.is_local = 0",
            params![id, name, now, user_id],
        )?;
        Ok(())
    }

    // ---- device commands --------------------------------------------------

    pub fn create_command(&self, device_id: &str, user_id: i64, kind: &str, backup_id: i64) -> Result<i64> {
        let c = self.c();
        let now = now_iso();
        // One pending request per device and backup.
        c.execute(
            "UPDATE device_commands SET status = 'cancelled', updated_at = ?3
             WHERE device_id = ?1 AND backup_id = ?2 AND status = 'pending'",
            params![device_id, backup_id, now],
        )?;
        c.execute(
            "INSERT INTO device_commands(device_id, user_id, kind, backup_id, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
            params![device_id, user_id, kind, backup_id, now],
        )?;
        Ok(c.last_insert_rowid())
    }

    pub fn command(&self, id: i64) -> Result<DeviceCommand> {
        self.c()
            .query_row(&format!("{COMMAND_SELECT} WHERE c.id = ?1"), [id], command_from_row)
            .optional()?
            .ok_or_else(|| Error::not_found(format!("command {id}")))
    }

    /// Commands of a user (all users: `None`), newest first.
    pub fn commands(&self, user_id: Option<i64>, limit: i64) -> Result<Vec<DeviceCommand>> {
        let c = self.c();
        let mut st =
            c.prepare(&format!("{COMMAND_SELECT} WHERE (?1 IS NULL OR c.user_id = ?1) ORDER BY c.id DESC LIMIT ?2"))?;
        let rows = st.query_map(params![user_id, limit], command_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// What a device should do now (pending, oldest first). Requests older than a day lapse.
    pub fn pending_commands(&self, device_id: &str) -> Result<Vec<DeviceCommand>> {
        let c = self.c();
        c.execute(
            "UPDATE device_commands SET status = 'expired', updated_at = ?1
             WHERE status = 'pending' AND created_at < strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '-1 day')",
            [now_iso()],
        )?;
        let mut st =
            c.prepare(&format!("{COMMAND_SELECT} WHERE c.device_id = ?1 AND c.status = 'pending' ORDER BY c.id"))?;
        let rows = st.query_map([device_id], command_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn set_command_status(&self, id: i64, status: &str, message: &str) -> Result<()> {
        self.c().execute(
            "UPDATE device_commands SET status = ?2, message = ?3, updated_at = ?4 WHERE id = ?1",
            params![id, status, message, now_iso()],
        )?;
        Ok(())
    }

    // ---- replication peers ------------------------------------------------

    pub fn peers(&self) -> Result<Vec<Peer>> {
        let c = self.c();
        let mut st = c.prepare(&format!("{PEER_SELECT} ORDER BY name"))?;
        let rows = st.query_map([], peer_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn peer(&self, id: i64) -> Result<Peer> {
        self.c()
            .query_row(&format!("{PEER_SELECT} WHERE id = ?1"), [id], peer_from_row)
            .optional()?
            .ok_or_else(|| Error::not_found(format!("peer {id}")))
    }

    pub fn create_peer(&self, name: &str, url: &str, token: &str, direction: &str, interval: i64) -> Result<i64> {
        let c = self.c();
        c.execute(
            "INSERT INTO peers(name, url, token, direction, interval_minutes, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![name, url, token, direction, interval, now_iso()],
        )?;
        Ok(c.last_insert_rowid())
    }

    pub fn update_peer(&self, p: &Peer) -> Result<()> {
        self.c().execute(
            "UPDATE peers SET name = ?2, url = ?3, token = ?4, direction = ?5, interval_minutes = ?6, enabled = ?7 WHERE id = ?1",
            params![p.id, p.name, p.url, p.token, p.direction, p.interval_minutes, p.enabled],
        )?;
        Ok(())
    }

    pub fn set_peer_result(&self, id: i64, result: &Value) -> Result<()> {
        self.c().execute(
            "UPDATE peers SET last_sync_at = ?2, last_result = ?3 WHERE id = ?1",
            params![id, now_iso(), result.to_string()],
        )?;
        Ok(())
    }

    pub fn delete_peer(&self, id: i64) -> Result<()> {
        self.c().execute("DELETE FROM peers WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Every backup on this install (all users), for a replication peer: `(backup, username)`.
    pub fn replication_index(&self) -> Result<Vec<(Backup, String, String)>> {
        let c = self.c();
        let mut st = c.prepare(&format!(
            "{BACKUP_SELECT} WHERE b.status NOT IN ('missing')
             ORDER BY b.created_at"
        ))?;
        let rows: Vec<Backup> = st.query_map([], backup_from_row)?.collect::<rusqlite::Result<_>>()?;
        drop(st);
        let mut out = Vec::with_capacity(rows.len());
        for b in rows {
            let (user, launcher): (String, String) = c.query_row(
                "SELECT u.username, g.launcher FROM games g JOIN users u ON u.id = g.user_id WHERE g.id = ?1",
                [b.game_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            out.push((b, user, launcher));
        }
        Ok(out)
    }

    /// A user by name, created (as a member without a password) when missing: replicated
    /// backups keep their owner on the other hub.
    pub fn ensure_user(&self, username: &str) -> Result<i64> {
        let c = self.c();
        if let Some(id) =
            c.query_row("SELECT id FROM users WHERE username = ?1", [username], |r| r.get(0)).optional()?
        {
            return Ok(id);
        }
        c.execute(
            "INSERT INTO users(username, password_hash, created_at, role, display_name) VALUES (?1, '', ?2, 'member', ?1)",
            params![username, now_iso()],
        )?;
        Ok(c.last_insert_rowid())
    }

    /// A backup with this exact archive already here (replication dedupe).
    pub fn backup_by_file_hash(&self, file_hash: &str) -> Result<Option<i64>> {
        Ok(self
            .c()
            .query_row("SELECT id FROM backups WHERE file_hash = ?1 LIMIT 1", [file_hash], |r| r.get(0))
            .optional()?)
    }

    // ---- users: end-to-end salt --------------------------------------------

    /// The salt a user's devices derive their end-to-end key with (made on first use).
    pub fn e2e_salt(&self, user_id: i64) -> Result<String> {
        let c = self.c();
        let salt: String = c.query_row("SELECT e2e_salt FROM users WHERE id = ?1", [user_id], |r| r.get(0))?;
        if !salt.is_empty() {
            return Ok(salt);
        }
        let salt = hex::encode(rand::random::<[u8; 16]>());
        c.execute("UPDATE users SET e2e_salt = ?2 WHERE id = ?1", params![user_id, salt])?;
        Ok(salt)
    }

    // ---- reminders, new games, schedules -------------------------------------

    pub fn snooze_game(&self, game_id: i64, until: Option<&str>) -> Result<()> {
        self.c().execute("UPDATE games SET snoozed_until = ?2 WHERE id = ?1", params![game_id, until])?;
        Ok(())
    }

    /// Ids of the owner's games first seen after `since` (new games a scan found).
    pub fn games_first_seen_after(&self, user_id: i64, since: &str) -> Result<Vec<i64>> {
        let c = self.c();
        let mut st = c.prepare(
            "SELECT id FROM games WHERE user_id = ?1 AND first_seen > ?2 AND custom = 0 AND hidden = 0 ORDER BY first_seen",
        )?;
        let rows = st.query_map(params![user_id, since], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    // ---- moving backups ----------------------------------------------------

    /// Local backups whose archive lives under `dir`.
    pub fn backups_under(&self, dir: &str) -> Result<Vec<(i64, String)>> {
        let c = self.c();
        let mut st = c.prepare("SELECT id, path FROM backups WHERE substr(path, 1, length(?1)) = ?1")?;
        let rows = st.query_map([dir], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn set_backup_path(&self, id: i64, path: &str) -> Result<()> {
        self.c().execute("UPDATE backups SET path = ?2 WHERE id = ?1", params![id, path])?;
        Ok(())
    }
}

impl Db {
    /// A paired device was heard from.
    pub fn upsert_device_seen(&self, id: &str) -> Result<()> {
        self.c().execute("UPDATE devices SET last_seen_at = ?2 WHERE id = ?1", params![id, now_iso()])?;
        Ok(())
    }
}
