//! Domain types shared by the engine, the API and the UI (serialized as JSON).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Where a game comes from. The string form is stable (stored in the DB and game keys).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Launcher {
    Steam,
    Heroic,
    Lutris,
    Bottles,
    Legendary,
    Epic,
    Gog,
    Itch,
    Recomp,
    Emulator,
    Minecraft,
    Wine,
    Custom,
}

impl Launcher {
    pub const ALL: [Launcher; 13] = [
        Launcher::Steam,
        Launcher::Heroic,
        Launcher::Lutris,
        Launcher::Bottles,
        Launcher::Legendary,
        Launcher::Epic,
        Launcher::Gog,
        Launcher::Itch,
        Launcher::Recomp,
        Launcher::Emulator,
        Launcher::Minecraft,
        Launcher::Wine,
        Launcher::Custom,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Launcher::Steam => "steam",
            Launcher::Heroic => "heroic",
            Launcher::Lutris => "lutris",
            Launcher::Bottles => "bottles",
            Launcher::Legendary => "legendary",
            Launcher::Epic => "epic",
            Launcher::Gog => "gog",
            Launcher::Itch => "itch",
            Launcher::Recomp => "recomp",
            Launcher::Emulator => "emulator",
            Launcher::Minecraft => "minecraft",
            Launcher::Wine => "wine",
            Launcher::Custom => "custom",
        }
    }

    pub fn parse(s: &str) -> Option<Launcher> {
        Launcher::ALL.into_iter().find(|l| l.as_str() == s)
    }

    pub fn label(self) -> &'static str {
        match self {
            Launcher::Steam => "Steam",
            Launcher::Heroic => "Heroic",
            Launcher::Lutris => "Lutris",
            Launcher::Bottles => "Bottles",
            Launcher::Legendary => "Legendary",
            Launcher::Epic => "Epic Games",
            Launcher::Gog => "GOG Galaxy",
            Launcher::Itch => "itch.io",
            Launcher::Recomp => "RecompLauncher",
            Launcher::Emulator => "Emulator",
            Launcher::Minecraft => "Minecraft",
            Launcher::Wine => "Wine prefix",
            Launcher::Custom => "Custom",
        }
    }
}

/// How Bonfire found a save location.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    /// Ludusavi manifest rule.
    Manifest,
    /// The launcher's own metadata (Heroic cloud-save folder, RecompLauncher, emulator preset).
    Launcher,
    /// Steam Cloud: the local mirror (`userdata/<user>/<appid>/remote`) and Steam's own
    /// Auto-Cloud save rules from `appinfo.vdf`.
    SteamCloud,
    /// Steam's own Auto-Cloud save rule for the game (`appinfo.vdf` `ufs/savefiles`).
    SteamAutoCloud,
    /// Added by the user.
    User,
    /// Windows registry keys (Ludusavi `registry` rules), exported to a file.
    Registry,
}

impl Origin {
    pub fn as_str(self) -> &'static str {
        match self {
            Origin::Manifest => "manifest",
            Origin::Launcher => "launcher",
            Origin::SteamCloud => "steam_cloud",
            Origin::SteamAutoCloud => "steam_autocloud",
            Origin::User => "user",
            Origin::Registry => "registry",
        }
    }
    pub fn parse(s: &str) -> Origin {
        match s {
            "manifest" => Origin::Manifest,
            "steam_cloud" => Origin::SteamCloud,
            "steam_autocloud" => Origin::SteamAutoCloud,
            "user" => Origin::User,
            "registry" => Origin::Registry,
            _ => Origin::Launcher,
        }
    }
}

/// A save location found for a game on this device.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SaveCandidate {
    pub path: PathBuf,
    pub origin: Origin,
    /// Ludusavi tags (`save`, `config`).
    #[serde(default)]
    pub tags: Vec<String>,
}

/// One game (or emulator / custom source) as a scanner reports it.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Detected {
    /// Stable identity: `steam:374320`, `heroic:Fortnite`, `emu:dolphin`, `custom:my-saves`.
    pub key: String,
    pub title: String,
    pub launcher: Option<Launcher>,
    pub store_id: String,
    pub steam_app_id: Option<u64>,
    pub install_dir: Option<PathBuf>,
    pub wine_prefix: Option<PathBuf>,
    /// `windows`, `linux` or `mac`: what the game binary is built for.
    pub platform: String,
    pub saves: Vec<SaveCandidate>,
    /// The Ludusavi entry the game matched, if any.
    pub manifest_name: Option<String>,
    /// Launcher roots for Ludusavi's `<root>` (Steam: the library root and the Steam root
    /// that holds `userdata`). Empty = the install folder's parent.
    #[serde(default)]
    pub roots: Vec<PathBuf>,
    /// Include / exclude globs (custom sources, per-title emulator saves).
    #[serde(default)]
    pub include: Vec<String>,
    #[serde(default)]
    pub exclude: Vec<String>,
    /// Windows registry keys to back up (`HKEY_CURRENT_USER/Software/...`), from Ludusavi.
    #[serde(default)]
    pub registry: Vec<String>,
}

/// A game row (API shape).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Game {
    pub id: i64,
    pub key: String,
    pub title: String,
    pub launcher: String,
    pub store_id: String,
    pub steam_app_id: Option<i64>,
    pub install_dir: Option<String>,
    pub wine_prefix: Option<String>,
    pub platform: String,
    pub manifest_name: Option<String>,
    pub tracked: bool,
    pub favorite: bool,
    pub hidden: bool,
    pub installed: bool,
    pub custom: bool,
    pub include: Vec<String>,
    pub exclude: Vec<String>,
    pub first_seen: String,
    pub last_seen: String,
    /// Derived: save locations on this device that exist.
    pub save_count: i64,
    pub save_bytes: i64,
    pub save_files: i64,
    pub saves_modified_at: Option<String>,
    pub backup_count: i64,
    pub last_backup_at: Option<String>,
    pub last_backup_id: Option<i64>,
    pub backups_bytes: i64,
    /// `protected` (backed up, no newer changes), `changed` (saves newer than the last
    /// backup), `unprotected` (saves, no backup), `no_saves` (nothing found).
    pub status: String,
    pub has_art: bool,
    #[serde(default)]
    pub artwork: Vec<String>,
    pub user_id: i64,
    /// Time played (Bonfire's process monitor), and when the game last ran.
    pub played_seconds: i64,
    pub last_played_at: Option<String>,
    /// Own backup interval (minutes; `None` = the global interval, `0` = none).
    pub schedule_minutes: Option<i64>,
    /// Backed up whenever Bonfire starts.
    pub on_startup: bool,
    /// Reminders about this game are muted until then.
    pub snoozed_until: Option<String>,
    /// Between this person's devices: `in_sync`, `remote_newer` or `conflict`.
    pub sync_state: String,
}

/// A save location row.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SaveLocation {
    pub id: i64,
    pub game_id: i64,
    pub path: String,
    pub origin: String,
    pub tags: Vec<String>,
    pub exists: bool,
    pub is_dir: bool,
    pub files: i64,
    pub bytes: i64,
    pub modified_at: Option<String>,
    pub enabled: bool,
    #[serde(default)]
    pub pair_key: String,
}

/// A backup row.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Backup {
    pub id: i64,
    pub game_id: i64,
    pub game_title: String,
    pub game_key: String,
    pub device_id: String,
    pub device_name: String,
    pub generation: i64,
    pub created_at: String,
    pub path: String,
    pub size: i64,
    pub original_size: i64,
    pub file_count: i64,
    pub compression: String,
    pub level: i64,
    pub content_hash: String,
    pub file_hash: String,
    pub fingerprint: String,
    pub status: String,
    pub trigger: String,
    pub note: String,
    pub pinned: bool,
    pub verified_at: Option<String>,
    pub hub_id: Option<i64>,
    pub source: String,
    /// SHA-256 over every file's path and content hash: equal = identical saves.
    pub data_hash: String,
    pub user_id: i64,
    /// End-to-end encrypted by the device that uploaded it (the hub cannot read it).
    pub encrypted: bool,
    /// Replicated from another hub (that hub's device id), empty when it is our own.
    pub origin_hub: String,
    /// The saves' identity on any device (relative paths + content): equal = same saves.
    pub sync_hash: String,
    /// The saves it was made from (its device's sync base then): the history between devices.
    pub parent_hash: String,
}

/// An activity-log entry (also pushed over the WebSocket).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Event {
    pub id: i64,
    pub ts: String,
    /// `info`, `success`, `warning`, `error`.
    pub level: String,
    /// `scan`, `backup`, `restore`, `verify`, `hub`, `watch`, `system`, ...
    pub kind: String,
    pub game_id: Option<i64>,
    pub message: String,
    pub data: serde_json::Value,
    pub user_id: Option<i64>,
}

/// A paired device (hub role) or this device.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub platform: String,
    pub is_local: bool,
    pub last_seen_at: Option<String>,
    pub created_at: String,
    pub backup_count: i64,
    pub backup_bytes: i64,
}

/// What a backup run did.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupOutcome {
    pub game_id: i64,
    pub title: String,
    /// `created`, `unchanged`, `no_saves`, `error`.
    pub status: String,
    pub backup: Option<Backup>,
    pub message: String,
}

/// A summary of a scan.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ScanReport {
    pub games: usize,
    pub new_games: usize,
    pub with_saves: usize,
    pub launchers: Vec<LauncherStatus>,
    pub manifest_entries: usize,
    pub manifest_error: Option<String>,
    pub duration_ms: u128,
}

/// What a scanner found for one launcher.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LauncherStatus {
    pub launcher: Launcher,
    pub label: String,
    pub enabled: bool,
    pub detected: bool,
    pub roots: Vec<String>,
    pub games: usize,
    pub with_saves: usize,
    pub error: Option<String>,
}
