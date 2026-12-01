//! `config.toml`: every user-facing setting, with defaults that work out of the box.
//!
//! The UI edits this through `PUT /api/v1/settings`; secrets (hub token, SteamGridDB key)
//! are write-only over the API.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::paths::Paths;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct Config {
    pub general: General,
    pub server: Server,
    pub backup: Backup,
    pub scan: Scan,
    pub hub: Hub,
    pub art: Art,
    pub notify: Notify,
    pub maintenance: Maintenance,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct General {
    /// Display name of this device (defaults to the hostname).
    pub device_name: String,
    /// The first-run wizard has been completed.
    pub setup_complete: bool,
}

impl Default for General {
    fn default() -> Self {
        General { device_name: crate::util::hostname(), setup_complete: false }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Server {
    /// Address the web UI/API binds to. Loopback keeps it private to this machine.
    pub bind: String,
    pub port: u16,
    /// Accept backups from other devices (hub role).
    pub hub_enabled: bool,
    /// Require a login even for requests from this machine.
    pub require_auth_local: bool,
}

impl Default for Server {
    fn default() -> Self {
        Server { bind: "127.0.0.1".into(), port: 21465, hub_enabled: false, require_auth_local: false }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Backup {
    /// Where archives are stored; empty = `<data dir>/backups`.
    pub dir: String,
    /// `zstd` (default), `brotli`, `gzip` or `none`.
    pub compression: String,
    pub level: i64,
    /// Backups kept per game (pinned ones are never removed). 0 = keep all.
    pub keep_last: u32,
    /// Also drop unpinned backups older than this many days (0 = never by age).
    pub keep_days: u32,
    /// Back up automatically when saves change (debounced).
    pub auto_on_change: bool,
    /// Back up when a running game's process exits.
    pub auto_on_exit: bool,
    /// Quiet period after the last change before an automatic backup runs.
    pub debounce_secs: u64,
    /// Periodic backup of every tracked game (0 = off).
    pub interval_minutes: u64,
    /// Skip creating a backup when nothing changed since the previous one.
    pub skip_unchanged: bool,
    /// Take a safety backup of the current saves before restoring over them.
    pub safety_backup_before_restore: bool,
    /// Include Ludusavi entries tagged `config` (settings), not only `save`.
    pub include_config: bool,
    /// New games found by a scan are tracked (auto-backed-up) by default.
    pub track_new_games: bool,
    /// While a game runs, hold change-triggered backups and take one when it exits
    /// (games rewrite their saves every few seconds while playing).
    pub hold_while_playing: bool,
    /// While playing, still take a checkpoint backup this often (minutes, 0 = never).
    pub checkpoint_minutes: u64,
    /// Minimum minutes between two automatic backups of one game (exit backups ignore it).
    pub cooldown_minutes: u64,
    /// Don't back up when the backup disk has less free space than this (MiB, 0 = off).
    pub min_free_mb: u64,
}

impl Default for Backup {
    fn default() -> Self {
        Backup {
            dir: String::new(),
            compression: "zstd".into(),
            level: 3,
            keep_last: 10,
            keep_days: 0,
            auto_on_change: true,
            auto_on_exit: true,
            debounce_secs: 30,
            interval_minutes: 0,
            skip_unchanged: true,
            safety_backup_before_restore: true,
            include_config: true,
            track_new_games: true,
            hold_while_playing: true,
            checkpoint_minutes: 30,
            cooldown_minutes: 10,
            min_free_mb: 512,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Scan {
    pub steam: bool,
    pub heroic: bool,
    pub lutris: bool,
    pub bottles: bool,
    pub legendary: bool,
    pub epic_windows: bool,
    pub gog_windows: bool,
    pub itch: bool,
    pub recomp: bool,
    pub emulators: bool,
    /// Rescan launchers on startup.
    pub on_startup: bool,
    /// Ludusavi manifest refresh period.
    pub manifest_ttl_days: u32,
    /// Extra Steam roots / library folders.
    pub extra_steam_roots: Vec<String>,
    /// Extra Heroic config roots.
    pub extra_heroic_roots: Vec<String>,
    /// Extra Wine prefixes to look for Windows saves in (matched by Ludusavi title).
    pub extra_wine_prefixes: Vec<String>,
}

impl Default for Scan {
    fn default() -> Self {
        Scan {
            steam: true,
            heroic: true,
            lutris: true,
            bottles: true,
            legendary: true,
            epic_windows: true,
            gog_windows: true,
            itch: true,
            recomp: true,
            emulators: true,
            on_startup: true,
            manifest_ttl_days: 7,
            extra_steam_roots: Vec::new(),
            extra_heroic_roots: Vec::new(),
            extra_wine_prefixes: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct Hub {
    /// Hub base URL (`http://nas.local:21465`); empty = no hub.
    pub url: String,
    /// Device token issued by the hub at pairing.
    pub token: String,
    /// Upload every new backup to the hub.
    pub upload: bool,
    /// This device's id on the hub.
    pub device_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Art {
    pub enabled: bool,
    /// SteamGridDB API key (optional; Steam games use Steam's CDN without one).
    pub steamgriddb_key: String,
}

impl Default for Art {
    fn default() -> Self {
        Art { enabled: true, steamgriddb_key: String::new() }
    }
}

/// Push notifications (ntfy, Discord, Gotify or any JSON webhook).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Notify {
    /// `ntfy`, `discord`, `gotify` or `webhook`; empty = off.
    pub kind: String,
    /// Topic URL (`https://ntfy.sh/my-topic`), Discord webhook URL, Gotify server URL...
    pub url: String,
    /// Gotify app token or a bearer token for webhooks (write-only over the API).
    pub token: String,
    /// Notify on failed backups, corrupt archives and low disk space.
    pub on_error: bool,
    /// Also notify on every successful backup.
    pub on_backup: bool,
    /// Notify when a restore ran.
    pub on_restore: bool,
}

impl Default for Notify {
    fn default() -> Self {
        Notify {
            kind: String::new(),
            url: String::new(),
            token: String::new(),
            on_error: true,
            on_backup: false,
            on_restore: true,
        }
    }
}

/// Self-care: database snapshots and periodic integrity checks of archives.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Maintenance {
    /// Daily `VACUUM INTO` snapshots of the database kept (0 = off).
    pub db_snapshots_keep: u32,
    /// Re-verify every archive's checksum when its last check is older than this (days, 0 = off).
    pub verify_every_days: u32,
    /// Look up ProtonDB ratings for Steam games (one small request per game, cached a week).
    pub protondb: bool,
}

impl Default for Maintenance {
    fn default() -> Self {
        Maintenance { db_snapshots_keep: 7, verify_every_days: 30, protondb: true }
    }
}

impl Config {
    /// Load `config.toml`, falling back to defaults (a broken file is kept as `.bak`).
    pub fn load(paths: &Paths) -> Config {
        let file = paths.config_file();
        let Ok(text) = std::fs::read_to_string(&file) else {
            return Config::default();
        };
        match toml::from_str::<Config>(&text) {
            Ok(mut c) => {
                if c.general.device_name.trim().is_empty() {
                    c.general.device_name = crate::util::hostname();
                }
                c
            }
            Err(e) => {
                tracing::warn!("config.toml is invalid ({e}); using defaults and keeping a copy");
                let _ = std::fs::copy(&file, file.with_extension("toml.bak"));
                Config::default()
            }
        }
    }

    pub fn save(&self, paths: &Paths) -> std::io::Result<()> {
        std::fs::create_dir_all(&paths.config_dir)?;
        let text = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
        let file = paths.config_file();
        let tmp = file.with_extension("toml.tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(tmp, file)
    }

    pub fn backups_dir(&self, paths: &Paths) -> PathBuf {
        if self.backup.dir.trim().is_empty() {
            paths.default_backups_dir()
        } else {
            crate::util::expand_tilde(Path::new(self.backup.dir.trim()))
        }
    }

    /// Normalize and validate user input (from the API).
    pub fn validate(&mut self) -> crate::Result<()> {
        self.backup.compression = bfr::port::normalize_algorithm(Some(self.backup.compression.clone()))
            .map_err(|e| crate::Error::invalid(e.split_once(": ").map_or(e.as_str(), |x| x.1).to_string()))?;
        self.backup.level =
            bfr::port::normalize_level(self.backup.compression.clone(), Some(self.backup.level)).unwrap_or(3);
        if self.server.port == 0 {
            return Err(crate::Error::invalid("port must be 1-65535"));
        }
        self.hub.url = self.hub.url.trim().trim_end_matches('/').to_string();
        if !self.hub.url.is_empty() && !(self.hub.url.starts_with("http://") || self.hub.url.starts_with("https://")) {
            return Err(crate::Error::invalid("hub URL must start with http:// or https://"));
        }
        self.backup.debounce_secs = self.backup.debounce_secs.clamp(5, 3600);
        self.backup.cooldown_minutes = self.backup.cooldown_minutes.min(24 * 60);
        self.notify.kind = self.notify.kind.trim().to_ascii_lowercase();
        if !["", "ntfy", "discord", "gotify", "webhook"].contains(&self.notify.kind.as_str()) {
            return Err(crate::Error::invalid("notification kind must be ntfy, discord, gotify or webhook"));
        }
        self.notify.url = self.notify.url.trim().to_string();
        if !self.notify.kind.is_empty()
            && !(self.notify.url.starts_with("http://") || self.notify.url.starts_with("https://"))
        {
            return Err(crate::Error::invalid("the notification URL must start with http:// or https://"));
        }
        Ok(())
    }
}
