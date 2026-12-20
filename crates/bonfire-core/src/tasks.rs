//! Engine features of the third round: named checkpoints, moving the backup folder,
//! reminders, new-game prompts, and per-game schedules.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Serialize;
use serde_json::json;

use crate::engine::Bonfire;
use crate::events::Live;
use crate::model::{BackupOutcome, Game};
use crate::{Error, Result, util};

/// The trigger of a checkpoint you take yourself (pinned, with a note).
pub const MANUAL_CHECKPOINT: &str = "manual-checkpoint";

/// Something about a game's saves that deserves a nudge.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Reminder {
    pub game_id: i64,
    pub title: String,
    /// `changed` (unsaved changes for hours), `unprotected` (never backed up), `stale`
    /// (played, but no backup for weeks), `conflict`, `remote_newer`.
    pub kind: String,
    pub message: String,
    pub since: Option<String>,
}

/// Result of moving the backup folder.
#[derive(Debug, Clone, Serialize, Default)]
pub struct MoveReport {
    pub from: String,
    pub to: String,
    pub moved: usize,
    pub bytes: u64,
    pub failed: Vec<String>,
    pub switched: bool,
}

fn hours_since(iso: Option<&str>) -> Option<i64> {
    let t = util::parse_iso(iso?)?;
    Some((time::OffsetDateTime::now_utc() - t).whole_hours())
}

impl Bonfire {
    /// Backup folders used before the current one (their archives stay where they are).
    pub fn previous_backup_dirs(&self) -> Vec<PathBuf> {
        self.db
            .meta("previous_backup_dirs")
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
            .unwrap_or_default()
            .into_iter()
            .map(PathBuf::from)
            .collect()
    }

    /// A checkpoint you name yourself: always made (even when nothing changed since the
    /// last backup), pinned so retention never removes it. Without a game: the one running.
    pub async fn checkpoint(self: &Arc<Self>, game_id: Option<i64>, note: &str) -> Result<BackupOutcome> {
        let id = match game_id {
            Some(id) => id,
            None => {
                let running = self.status().running_games;
                match running.as_slice() {
                    [one] => *one,
                    [] => return Err(Error::invalid("no game is running; name the game to checkpoint")),
                    _ => return Err(Error::invalid("several games are running; name the game to checkpoint")),
                }
            }
        };
        let g = self.game(id)?;
        let mut outcome = self.backup_game(id, MANUAL_CHECKPOINT, true).await?;
        if outcome.status != "created" || outcome.backup.is_none() {
            return Err(Error::other(outcome.message));
        }
        if let Some(b) = &outcome.backup {
            let note = note.trim();
            let note = if note.is_empty() {
                format!("Checkpoint {}", util::now_iso()[..16].replace('T', " "))
            } else {
                note.to_string()
            };
            self.db.set_backup_pinned(b.id, true)?;
            self.db.set_backup_note(b.id, &note)?;
            self.log(
                "success",
                "backup",
                Some(id),
                &format!("Checkpoint of {}: \"{note}\" (pinned)", g.title),
                json!({"backup_id": b.id}),
            );
            outcome.backup = Some(self.db.backup(b.id)?);
            self.emit(Live::Game { id });
        }
        Ok(outcome)
    }

    /// Move every archive in the backup folder to `to`, then switch the setting. Archives are
    /// renamed when possible, otherwise copied, checked against their hash and removed.
    pub async fn move_backups(self: &Arc<Self>, to: &str) -> Result<MoveReport> {
        let to = util::expand_tilde(Path::new(to.trim()));
        if !to.is_absolute() {
            return Err(Error::invalid("the new folder must be an absolute path"));
        }
        let from = self.backups_dir();
        if to == from {
            return Err(Error::invalid("that is already the backup folder"));
        }
        if to.starts_with(&from) || from.starts_with(&to) {
            return Err(Error::invalid("the new folder cannot be inside the current one (or the other way round)"));
        }
        std::fs::create_dir_all(&to)?;
        {
            let s = self.status();
            if s.moving.is_some() {
                return Err(Error::Conflict("backups are already being moved".into()));
            }
            if !s.backing_up.is_empty() || !s.restoring.is_empty() {
                return Err(Error::Conflict("wait for running backups and restores to finish".into()));
            }
        }
        let rows = self.db.backups_under(&from.to_string_lossy())?;
        self.status_mut(|s| s.moving = Some((0, rows.len())));
        let me = self.clone();
        let (from2, to2) = (from.clone(), to.clone());
        let result = tokio::task::spawn_blocking(move || me.move_blocking(&rows, &from2, &to2)).await;
        self.status_mut(|s| s.moving = None);
        let mut report = result??;
        if report.failed.is_empty() {
            let mut prev = self.previous_backup_dirs();
            prev.push(from.clone());
            prev.dedup();
            self.db.set_meta(
                "previous_backup_dirs",
                &serde_json::to_string(&prev.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>())?,
            )?;
            let mut c = self.config();
            c.backup.dir = to.to_string_lossy().into_owned();
            self.set_config(c)?;
            report.switched = true;
            remove_empty_dirs(&from);
        }
        self.log(
            if report.failed.is_empty() { "success" } else { "warning" },
            "system",
            None,
            &if report.failed.is_empty() {
                format!("Moved {} backups ({}) to {}", report.moved, util::human_bytes(report.bytes), report.to)
            } else {
                format!(
                    "Moved {} backups to {}; {} could not be moved, so the backup folder was not changed",
                    report.moved,
                    report.to,
                    report.failed.len()
                )
            },
            serde_json::to_value(&report)?,
        );
        self.emit(Live::Library);
        Ok(report)
    }

    fn move_blocking(&self, rows: &[(i64, String)], from: &Path, to: &Path) -> Result<MoveReport> {
        let mut report = MoveReport {
            from: from.to_string_lossy().into_owned(),
            to: to.to_string_lossy().into_owned(),
            ..MoveReport::default()
        };
        for (i, (id, path)) in rows.iter().enumerate() {
            let src = PathBuf::from(path);
            let rel = src.strip_prefix(from).unwrap_or(&src).to_path_buf();
            let dst = to.join(&rel);
            let moved = (|| -> Result<u64> {
                if !src.exists() {
                    return Err(Error::NotFound("missing".into()));
                }
                if let Some(p) = dst.parent() {
                    std::fs::create_dir_all(p)?;
                }
                let size = std::fs::metadata(&src)?.len();
                if std::fs::rename(&src, &dst).is_err() {
                    // Another disk: copy, check, then remove the original.
                    let tmp = dst.with_extension("bfr.moving");
                    std::fs::copy(&src, &tmp)?;
                    if crate::archive::file_hash(&tmp)? != crate::archive::file_hash(&src)? {
                        let _ = std::fs::remove_file(&tmp);
                        return Err(Error::other("the copy does not match"));
                    }
                    std::fs::rename(&tmp, &dst)?;
                    std::fs::remove_file(&src)?;
                }
                self.db.set_backup_path(*id, &dst.to_string_lossy())?;
                Ok(size)
            })();
            match moved {
                Ok(size) => {
                    report.moved += 1;
                    report.bytes += size;
                }
                Err(Error::NotFound(_)) => {}
                Err(e) => report.failed.push(format!("{}: {e}", rel.display())),
            }
            self.status_mut(|s| s.moving = Some((i + 1, rows.len())));
        }
        Ok(report)
    }

    /// What deserves a reminder now (snoozed games excluded).
    pub fn reminders(&self, user_id: i64) -> Result<Vec<Reminder>> {
        let cfg = self.config().reminders;
        let mut out = Vec::new();
        for s in self.db.sync_issues(user_id)? {
            let Ok(g) = self.game(s.game_id) else { continue };
            let from = s.remote.as_ref().map_or_else(|| "another device".to_string(), |r| r.device_name.clone());
            out.push(Reminder {
                game_id: g.id,
                title: g.title.clone(),
                kind: s.state.clone(),
                message: if s.state == "conflict" {
                    format!("{} changed here and on {from}: choose which save to keep", g.title)
                } else {
                    format!("{from} has a newer save of {}", g.title)
                },
                since: s.remote.map(|r| r.created_at),
            });
        }
        if !cfg.enabled {
            return Ok(out);
        }
        let now = util::now_iso();
        let games = if user_id == self.owner { self.games()? } else { self.games_of(user_id)? };
        for g in games.iter().filter(|g| g.tracked && !g.hidden && g.save_count > 0) {
            if g.snoozed_until.as_deref().is_some_and(|u| u > now.as_str()) {
                continue;
            }
            if let Some(r) = reminder_for(g, &cfg) {
                out.push(r);
            }
        }
        Ok(out)
    }

    /// Mute reminders about a game for some hours (0 = unmute).
    pub fn snooze(&self, game_id: i64, hours: u64) -> Result<()> {
        let until = (hours > 0).then(|| {
            let t = time::OffsetDateTime::now_utc() + time::Duration::hours(hours.min(24 * 365) as i64);
            util::iso(t)
        });
        self.db.snooze_game(game_id, until.as_deref())?;
        self.emit(Live::Game { id: game_id });
        Ok(())
    }

    /// Games found since the person last looked at the new-games prompt.
    pub fn new_games(&self) -> Result<Vec<Game>> {
        let since = self.db.meta("new_games_seen_at")?.unwrap_or_else(|| "9999".into());
        let ids = self.db.games_first_seen_after(self.owner, &since)?;
        Ok(ids.into_iter().filter_map(|id| self.game(id).ok()).filter(|g| g.save_count > 0).collect())
    }

    /// The new-games prompt was answered.
    pub fn ack_new_games(&self) -> Result<()> {
        self.db.set_meta("new_games_seen_at", &util::now_iso())
    }

    /// Back up the games set to "on startup".
    pub async fn startup_backups(self: &Arc<Self>) {
        let Ok(games) = self.games() else { return };
        for g in games.into_iter().filter(|g| g.on_startup && g.tracked && g.save_count > 0) {
            let _ = self.backup_game(g.id, "startup", false).await;
        }
    }
}

fn reminder_for(g: &Game, cfg: &crate::config::Reminders) -> Option<Reminder> {
    let r = |kind: &str, message: String, since: Option<String>| {
        Some(Reminder { game_id: g.id, title: g.title.clone(), kind: kind.into(), message, since })
    };
    if g.backup_count == 0 {
        let age = hours_since(Some(&g.first_seen))?;
        if cfg.unprotected_hours > 0 && age >= cfg.unprotected_hours as i64 {
            return r("unprotected", format!("{} has never been backed up", g.title), Some(g.first_seen.clone()));
        }
        return None;
    }
    if g.status == "changed"
        && cfg.changed_hours > 0
        && let Some(h) = hours_since(g.saves_modified_at.as_deref())
        && h >= cfg.changed_hours as i64
    {
        return r(
            "changed",
            format!("{}'s saves changed {} ago and are not backed up", g.title, util::human_duration(h * 3600)),
            g.saves_modified_at.clone(),
        );
    }
    if cfg.stale_days > 0
        && let (Some(played), Some(backed)) = (g.last_played_at.as_deref(), g.last_backup_at.as_deref())
        && played > backed
        && hours_since(Some(backed)).is_some_and(|h| h >= cfg.stale_days as i64 * 24)
    {
        return r(
            "stale",
            format!(
                "{} was played since its last backup {} ago",
                g.title,
                util::human_duration(hours_since(Some(backed))? * 3600)
            ),
            Some(backed.to_string()),
        );
    }
    None
}

fn remove_empty_dirs(root: &Path) {
    let mut dirs: Vec<PathBuf> = walkdir::WalkDir::new(root)
        .into_iter()
        .filter_map(std::result::Result::ok)
        .filter(|e| e.file_type().is_dir())
        .map(|e| e.path().to_path_buf())
        .collect();
    dirs.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
    for d in dirs {
        let _ = std::fs::remove_dir(d);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game() -> Game {
        serde_json::from_value(json!({
            "id": 1, "key": "k", "title": "Elden Ring", "launcher": "steam", "store_id": "", "steam_app_id": null,
            "install_dir": null, "wine_prefix": null, "platform": "linux", "manifest_name": null, "tracked": true,
            "favorite": false, "hidden": false, "installed": true, "custom": false, "include": [], "exclude": [],
            "first_seen": "2020-01-01T00:00:00Z", "last_seen": "2020-01-01T00:00:00Z", "save_count": 1,
            "save_bytes": 1, "save_files": 1, "saves_modified_at": "2020-01-02T00:00:00Z", "backup_count": 1,
            "last_backup_at": "2020-01-01T00:00:00Z", "last_backup_id": 1, "backups_bytes": 1, "status": "changed",
            "has_art": false, "user_id": 1, "played_seconds": 0, "last_played_at": null, "schedule_minutes": null,
            "on_startup": false, "snoozed_until": null, "sync_state": "in_sync"
        }))
        .unwrap()
    }

    #[test]
    fn reminder_kinds() {
        let cfg = crate::config::Reminders::default();
        assert_eq!(reminder_for(&game(), &cfg).unwrap().kind, "changed");
        let mut g = game();
        g.backup_count = 0;
        assert_eq!(reminder_for(&g, &cfg).unwrap().kind, "unprotected");
        let mut g = game();
        g.status = "protected".into();
        g.last_played_at = Some("2020-03-01T00:00:00Z".into());
        assert_eq!(reminder_for(&g, &cfg).unwrap().kind, "stale");
        g.last_played_at = None;
        assert!(reminder_for(&g, &cfg).is_none());
    }
}
