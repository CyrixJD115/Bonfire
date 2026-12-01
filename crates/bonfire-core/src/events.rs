//! Live messages for the UI (WebSocket) and the tray: log events and status changes.

use serde::Serialize;

use crate::model::Event;

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Live {
    /// A new activity-log entry.
    Event(Event),
    /// Engine status changed (scan running, backups in flight...).
    Status(Status),
    /// Something about a game changed; the UI refetches it.
    Game { id: i64 },
    /// The game list changed (after a scan).
    Library,
    /// A game's save files just changed on disk (live diff view refreshes).
    Changes { id: i64 },
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Status {
    pub scanning: bool,
    pub backing_up: Vec<i64>,
    pub restoring: Vec<i64>,
    pub last_scan_at: Option<String>,
    pub watching: usize,
    pub running_games: Vec<i64>,
    /// Games with changes waiting for a backup (quiet period, game running or cooldown).
    pub pending_games: Vec<i64>,
    pub paused: bool,
    pub hub_connected: Option<bool>,
}
