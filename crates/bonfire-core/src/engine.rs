//! The engine: one `Bonfire` per install, shared by the HTTP server, the CLI and the tray.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::broadcast;

use crate::archive::{self, ArchiveInfo, BuildSpec, Root, VerifyInfo};
use crate::config::Config;
use crate::events::{Live, Status};
use crate::ludusavi::Manifest;
use crate::manifest::{self, Diff, FileRecord, HashCache};
use crate::model::{Backup, BackupOutcome, Detected, Game, Launcher, Origin, SaveCandidate, ScanReport};
use crate::paths::Paths;
use crate::store::{Db, GamePatch, NewBackup};
use crate::{Error, Result, util};

/// Parsed `appinfo.vdf`: app id -> app data.
pub type SteamApps = Arc<HashMap<u64, Value>>;

pub struct Bonfire {
    pub paths: Paths,
    pub db: Db,
    pub device_id: String,
    /// The install's owner: the local agent scans and backs up as this user.
    pub owner: i64,
    config: RwLock<Config>,
    manifest: RwLock<Arc<Manifest>>,
    bus: broadcast::Sender<Live>,
    status: Mutex<Status>,
    /// Serializes backup/restore per game.
    busy: Mutex<HashSet<i64>>,
    /// Games running right now: `game -> (play session id, started)`.
    running: Mutex<HashMap<i64, (i64, std::time::Instant)>>,
    hash_cache: HashCache,
    /// Parsed `appinfo.vdf`, reloaded when Steam rewrites it.
    steam_info: Mutex<Option<(std::time::SystemTime, SteamApps)>>,
}

/// What changed on disk since a game's last backup.
#[derive(Debug, Clone, Serialize)]
pub struct Changes {
    pub game_id: i64,
    pub base_backup_id: Option<i64>,
    pub base_created_at: Option<String>,
    /// The base backup predates per-file hashes: compared by size and time only.
    pub approximate: bool,
    pub diff: Diff,
    pub running: bool,
    /// Why an automatic backup is waiting, if it is.
    pub held: Option<String>,
}

/// How to restore.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct RestoreOptions {
    /// Extract into this folder instead of the original locations.
    pub target: Option<String>,
    /// Override the safety-backup setting for this restore.
    pub safety_backup: Option<bool>,
    /// Only these archive members (paths as listed in the backup).
    pub files: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RestoreOutcome {
    pub backup_id: i64,
    pub restored_files: usize,
    pub destinations: Vec<String>,
    pub safety_backup_id: Option<i64>,
    pub message: String,
}

/// A user-defined backup source.
#[derive(Debug, Clone, Deserialize)]
pub struct CustomSource {
    pub name: String,
    pub path: String,
    #[serde(default)]
    pub include: Vec<String>,
    #[serde(default)]
    pub exclude: Vec<String>,
}

impl Bonfire {
    /// Open (or create) an install's state.
    pub fn open(paths: Paths) -> Result<Arc<Bonfire>> {
        paths.ensure()?;
        let config = Config::load(&paths);
        let db = Db::open(&paths.db_file())?;
        match db.integrity_check() {
            Ok(s) if s == "ok" => {}
            Ok(s) => {
                tracing::error!("database integrity check failed: {s}; snapshots are in {:?}", paths.db_snapshots_dir())
            }
            Err(e) => tracing::error!("database integrity check failed: {e}"),
        }
        db.close_stale_sessions()?;
        let device_id = db.local_device(&config.general.device_name)?;
        let owner = db.owner_id()?;
        let manifest = Manifest::load_cached(&paths.manifest_file(), &paths.manifest_index_file()).unwrap_or_default();
        let (bus, _) = broadcast::channel(256);
        let me = Arc::new(Bonfire {
            paths,
            db,
            device_id,
            owner,
            config: RwLock::new(config),
            manifest: RwLock::new(Arc::new(manifest)),
            bus,
            status: Mutex::new(Status::default()),
            busy: Mutex::new(HashSet::new()),
            running: Mutex::new(HashMap::new()),
            hash_cache: HashCache::default(),
            steam_info: Mutex::new(None),
        });
        let issues = me.db.sync_issues(me.owner).unwrap_or_default();
        let conflicts = issues.iter().filter(|i| i.state == "conflict").count();
        me.status_mut(|s| {
            s.last_scan_at = me.db.meta("last_scan_at").ok().flatten();
            s.conflicts = conflicts;
            s.remote_newer = issues.len() - conflicts;
        });
        Ok(me)
    }

    // ---- config / status / events ---------------------------------------------

    pub fn config(&self) -> Config {
        self.config.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    pub fn set_config(&self, mut c: Config) -> Result<Config> {
        c.validate()?;
        c.save(&self.paths)?;
        self.db.upsert_device(&self.device_id, &c.general.device_name, util::os_name(), true, self.owner)?;
        *self.config.write().unwrap_or_else(std::sync::PoisonError::into_inner) = c.clone();
        self.log("info", "system", None, "Settings saved", json!({}));
        Ok(c)
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Live> {
        self.bus.subscribe()
    }

    pub fn emit(&self, msg: Live) {
        let _ = self.bus.send(msg);
    }

    pub fn status(&self) -> Status {
        self.status.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    pub fn status_mut(&self, f: impl FnOnce(&mut Status)) {
        let snapshot = {
            let mut s = self.status.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            f(&mut s);
            s.clone()
        };
        self.emit(Live::Status(snapshot));
    }

    pub fn log(&self, level: &str, kind: &str, game_id: Option<i64>, message: &str, data: Value) {
        match self.db.log(None, level, kind, game_id, message, &data) {
            Ok(ev) => self.emit(Live::Event(ev)),
            Err(e) => tracing::warn!("cannot write event: {e}"),
        }
        crate::notify::maybe_send(self, level, kind, message);
        match level {
            "error" => tracing::error!("{message}"),
            "warning" => tracing::warn!("{message}"),
            _ => tracing::info!("{message}"),
        }
    }

    pub fn manifest(&self) -> Arc<Manifest> {
        self.manifest.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    pub fn backups_dir(&self) -> PathBuf {
        self.config().backups_dir(&self.paths)
    }

    // ---- scanning ------------------------------------------------------------

    /// Refresh the manifest (when stale) and rescan every launcher.
    pub async fn scan(self: &Arc<Self>, refresh_manifest: bool) -> Result<ScanReport> {
        {
            let mut s = self.status.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if s.scanning {
                return Err(Error::Conflict("a scan is already running".into()));
            }
            s.scanning = true;
        }
        self.status_mut(|_| {});
        let result = self.scan_inner(refresh_manifest).await;
        self.status_mut(|s| {
            s.scanning = false;
            if result.is_ok() {
                s.last_scan_at = Some(util::now_iso());
            }
        });
        result
    }

    async fn scan_inner(self: &Arc<Self>, refresh_manifest: bool) -> Result<ScanReport> {
        let started = std::time::Instant::now();
        let cfg = self.config();
        let mut manifest_error = None;
        let yaml = self.paths.manifest_file();
        let refreshed = match Manifest::refresh(&yaml, cfg.scan.manifest_ttl_days, refresh_manifest).await {
            Ok(r) => r,
            Err(e) => {
                manifest_error = Some(format!("manifest download failed: {e}"));
                false
            }
        };
        if yaml.exists() && (refreshed || self.manifest().is_empty()) {
            let (y, i) = (yaml.clone(), self.paths.manifest_index_file());
            match tokio::task::spawn_blocking(move || Manifest::load_cached(&y, &i)).await? {
                Ok(m) => *self.manifest.write().unwrap_or_else(std::sync::PoisonError::into_inner) = Arc::new(m),
                Err(e) => manifest_error = Some(e.to_string()),
            }
        }
        if let Some(e) = &manifest_error {
            self.log("warning", "scan", None, &format!("Ludusavi manifest: {e}"), json!({}));
        }
        let manifest = self.manifest();
        let (scan_cfg, include_config) = (cfg.scan.clone(), cfg.backup.include_config);
        let found =
            tokio::task::spawn_blocking(move || crate::scan::scan_all(&scan_cfg, &manifest, include_config)).await?;

        let mut report =
            ScanReport { manifest_entries: self.manifest().len(), manifest_error, ..ScanReport::default() };
        let mut seen = Vec::new();
        let mut new_ids = Vec::new();
        for f in &found {
            for d in &f.games {
                let (id, new) = self.db.upsert_detected(self.owner, d, cfg.backup.track_new_games)?;
                let mut existing: Vec<SaveCandidate> = d.saves.iter().filter(|s| s.path.exists()).cloned().collect();
                if cfg.scan.registry
                    && let Some(reg) = crate::registry::prepare(self, d)
                {
                    existing.push(reg);
                }
                self.db.set_scanned_locations(id, &existing)?;
                report.games += 1;
                report.new_games += usize::from(new);
                if new && !existing.is_empty() {
                    new_ids.push(id);
                }
                report.with_saves += usize::from(!existing.is_empty());
                seen.push(d.key.clone());
            }
            report.launchers.push(f.status.clone());
        }
        self.db.mark_unseen(self.owner, &seen)?;
        // Custom sources are not scanned; re-measure them.
        for g in self.games()?.into_iter().filter(|g| g.custom) {
            self.db.refresh_locations(g.id)?;
        }
        report.duration_ms = started.elapsed().as_millis();
        self.db.set_meta("last_scan_at", &util::now_iso())?;
        self.log(
            "success",
            "scan",
            None,
            &format!(
                "Scan found {} games ({} new, {} with saves) in {:.1}s",
                report.games,
                report.new_games,
                report.with_saves,
                report.duration_ms as f64 / 1000.0
            ),
            serde_json::to_value(&report)?,
        );
        self.emit(Live::Library);
        // The very first scan finds everything: that is not news.
        if !new_ids.is_empty() && self.db.meta("first_scan_done")?.is_some() {
            self.emit(Live::NewGames { ids: new_ids });
        }
        if self.db.meta("first_scan_done")?.is_none() {
            // Games found from here on are "new" for the new-games prompt.
            self.db.set_meta("new_games_seen_at", &util::now_iso())?;
        }
        self.db.set_meta("first_scan_done", "1")?;
        Ok(report)
    }

    // ---- games -----------------------------------------------------------------

    /// The owner's games (what this machine scans and backs up).
    pub fn games(&self) -> Result<Vec<Game>> {
        self.db.games(self.owner, &self.device_id)
    }

    /// Another user's games (hub users whose devices upload here).
    pub fn games_of(&self, user_id: i64) -> Result<Vec<Game>> {
        self.db.games(user_id, &self.device_id)
    }

    pub fn game(&self, id: i64) -> Result<Game> {
        self.db.game(id, &self.device_id)
    }

    /// A game, if it belongs to `user_id` (otherwise "not found": ids don't leak across users).
    pub fn game_of(&self, user_id: i64, id: i64) -> Result<Game> {
        let g = self.game(id)?;
        if g.user_id != user_id {
            return Err(Error::not_found(format!("game {id}")));
        }
        Ok(g)
    }

    pub fn patch_game(&self, id: i64, p: &GamePatch) -> Result<Game> {
        self.game(id)?;
        self.db.patch_game(id, p)?;
        self.emit(Live::Game { id });
        self.game(id)
    }

    pub fn add_custom_source(&self, src: &CustomSource) -> Result<Game> {
        let name = src.name.trim();
        if name.is_empty() {
            return Err(Error::invalid("a name is required"));
        }
        let path = util::expand_tilde(Path::new(src.path.trim()));
        if !path.is_absolute() {
            return Err(Error::invalid("the path must be absolute"));
        }
        let key = format!("custom:{}", util::slug(name));
        if self.db.game_id_by_key(self.owner, &key)?.is_some() {
            return Err(Error::Conflict(format!("a source named \"{name}\" already exists")));
        }
        let d = Detected {
            key,
            title: name.to_string(),
            launcher: Some(Launcher::Custom),
            platform: util::os_name().into(),
            include: src.include.clone(),
            exclude: src.exclude.clone(),
            ..Detected::default()
        };
        let (id, _) = self.db.upsert_detected(self.owner, &d, true)?;
        self.db.add_user_location(id, &path.to_string_lossy())?;
        self.log("info", "source", Some(id), &format!("Added custom source \"{name}\""), json!({"path": path}));
        self.emit(Live::Library);
        self.game(id)
    }

    pub fn add_location(&self, game_id: i64, path: &str) -> Result<()> {
        let p = util::expand_tilde(Path::new(path.trim()));
        if !p.is_absolute() {
            return Err(Error::invalid("the path must be absolute"));
        }
        self.game(game_id)?;
        self.db.add_user_location(game_id, &p.to_string_lossy())?;
        self.emit(Live::Game { id: game_id });
        Ok(())
    }

    // ---- backup ----------------------------------------------------------------

    fn claim(&self, game_id: i64) -> Result<Claim<'_>> {
        let mut b = self.busy.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if !b.insert(game_id) {
            return Err(Error::Conflict("a backup or restore of this game is already running".into()));
        }
        Ok(Claim { engine: self, game_id })
    }

    /// Back up one game. `trigger`: manual, change, exit, schedule, pre-restore, cli.
    pub async fn backup_game(self: &Arc<Self>, game_id: i64, trigger: &str, force: bool) -> Result<BackupOutcome> {
        let _claim = self.claim(game_id)?;
        self.status_mut(|s| s.backing_up.push(game_id));
        let me = self.clone();
        let trigger = trigger.to_string();
        let result = tokio::task::spawn_blocking(move || me.backup_blocking(game_id, &trigger, force)).await?;
        self.status_mut(|s| s.backing_up.retain(|g| *g != game_id));
        let outcome = match result {
            Ok(o) => o,
            Err(e) => {
                let title = self.game(game_id).map(|g| g.title).unwrap_or_default();
                self.log("error", "backup", Some(game_id), &format!("Backup of {title} failed: {e}"), json!({}));
                BackupOutcome { game_id, title, status: "error".into(), backup: None, message: e.to_string() }
            }
        };
        if outcome.status == "created"
            && let Some(b) = &outcome.backup
        {
            let cfg = self.config();
            if cfg.hub.upload && !cfg.hub.url.is_empty() && !cfg.hub.token.is_empty() {
                let me = self.clone();
                let id = b.id;
                tokio::spawn(async move {
                    if let Err(e) = crate::hub::upload_backup(&me, id).await {
                        me.log("warning", "hub", None, &format!("Upload to hub failed (will retry): {e}"), json!({}));
                    }
                });
            }
        }
        self.emit(Live::Game { id: game_id });
        Ok(outcome)
    }

    fn backup_blocking(&self, game_id: i64, trigger: &str, force: bool) -> Result<BackupOutcome> {
        let cfg = self.config();
        if self.status().moving.is_some() {
            return Err(Error::Conflict("backups are being moved to a new folder; try again when that is done".into()));
        }
        let game = self.game(game_id)?;
        // Registry keys are exported to a file before every backup (only rewritten on change).
        if cfg.scan.registry
            && let Err(e) = crate::registry::refresh_export(self, &game)
        {
            tracing::warn!("registry export of {}: {e}", game.title);
        }
        self.db.refresh_locations(game_id)?;
        let mut roots: Vec<PathBuf> = self
            .db
            .locations(game_id)?
            .into_iter()
            .filter(|l| l.enabled && l.exists)
            .map(|l| PathBuf::from(l.path))
            .collect();
        roots.sort();
        roots.dedup();
        let outcome = |status: &str, backup: Option<Backup>, message: String| BackupOutcome {
            game_id,
            title: game.title.clone(),
            status: status.into(),
            backup,
            message,
        };
        if roots.is_empty() {
            return Ok(outcome("no_saves", None, format!("No save files found for {}", game.title)));
        }
        let fingerprint = util::fingerprint_filtered(&roots, &game.include, &game.exclude);
        let last = self.db.latest_backup(game_id, &self.device_id)?;
        if !force
            && cfg.backup.skip_unchanged
            && let Some(last) = &last
            && last.fingerprint == fingerprint
        {
            return Ok(outcome(
                "unchanged",
                Some(last.clone()),
                format!("{}: no changes since the last backup", game.title),
            ));
        }
        let files = manifest::collect(&roots, &game.include, &game.exclude, &self.hash_cache)?;
        let data_hash = manifest::data_hash(&files);
        let sync_hash = manifest::sync_hash(&files, &roots);
        // Same bytes with new timestamps (games rewrite saves on load/quit): nothing to keep.
        if !force
            && cfg.backup.skip_unchanged
            && let Some(last) = &last
            && last.data_hash == data_hash
        {
            self.db.set_backup_fingerprint(last.id, &fingerprint)?;
            return Ok(outcome(
                "unchanged",
                Some(last.clone()),
                format!("{}: files were rewritten with identical content", game.title),
            ));
        }
        let backups_dir = self.backups_dir();
        if cfg.backup.min_free_mb > 0
            && let Some(free) = util::free_space(&backups_dir)
            && free < cfg.backup.min_free_mb * 1024 * 1024
        {
            return Err(Error::other(format!(
                "only {} free on the backup disk (minimum {} MiB set in Settings)",
                util::human_bytes(free),
                cfg.backup.min_free_mb
            )));
        }
        if let Some((used, quota)) = self.db.user_usage(game.user_id).ok().filter(|(_, q)| *q > 0)
            && used >= quota
        {
            return Err(Error::other(format!(
                "storage quota reached ({} of {})",
                util::human_bytes(used as u64),
                util::human_bytes(quota as u64)
            )));
        }
        let dir = backups_dir.join(util::slug(&game.key.replace(':', "-")));
        std::fs::create_dir_all(&dir)?;
        let out = dir.join(format!("{}.bfr", util::stamp()));
        let (info, _roots) = archive::build(BuildSpec {
            roots: &roots,
            output: &out,
            algorithm: &cfg.backup.compression,
            level: cfg.backup.level,
            source: json!({
                "kind": if game.custom { "custom" } else { "game" },
                "registry_key": game.key,
                "name": game.title,
                "launcher": game.launcher,
                "platform": game.platform,
                "steam_app_id": game.steam_app_id,
            }),
            owner: json!({"machine_id": self.device_id, "machine_name": cfg.general.device_name}),
            include: &game.include,
            exclude: &game.exclude,
            staging: &self.paths.staging_dir(),
        })?;
        let size = std::fs::metadata(&out)?.len() as i64;
        let file_hash = archive::file_hash(&out)?;
        let created_at = util::now_iso();
        let id = self.db.insert_backup(&NewBackup {
            game_id,
            device_id: &self.device_id,
            created_at: &created_at,
            path: &out.to_string_lossy(),
            size,
            original_size: info.original_size,
            file_count: info.file_count,
            compression: &info.algorithm,
            level: info.level,
            content_hash: &info.content_hash,
            file_hash: &file_hash,
            fingerprint: &fingerprint,
            trigger,
            note: "",
            source: "local",
            data_hash: &data_hash,
            encrypted: false,
            origin_hub: "",
            sync_hash: &sync_hash,
            parent_hash: &self.db.sync_state(game_id)?.map(|s| s.base_hash).unwrap_or_default(),
        })?;
        self.db.insert_backup_files(id, &files)?;
        if trigger != "pre-restore" {
            crate::sync::local_backup_made(self, game_id, &sync_hash);
        }
        let pruned = self.apply_retention(game_id)?;
        let b = self.db.backup(id)?;
        let saved = if info.original_size > 0 { 100 - size * 100 / info.original_size.max(1) } else { 0 };
        self.log(
            "success",
            "backup",
            Some(game_id),
            &format!(
                "Backed up {} — {} file{}, {} ({}% smaller){}",
                game.title,
                info.file_count,
                if info.file_count == 1 { "" } else { "s" },
                util::human_bytes(size as u64),
                saved.max(0),
                if pruned > 0 { format!(", pruned {pruned} old") } else { String::new() }
            ),
            json!({
                "backup_id": id,
                "trigger": trigger,
                "changes": last.as_ref().and_then(|l| self.manifest_of(l).ok()).map(|old| {
                    let d = manifest::diff(&old, &files);
                    json!({"added": d.added, "removed": d.removed, "modified": d.modified})
                }),
            }),
        );
        Ok(outcome("created", Some(b), "Backup created".into()))
    }

    /// Back up every tracked game (optionally only those with changes).
    pub async fn backup_all(self: &Arc<Self>, trigger: &str) -> Result<Vec<BackupOutcome>> {
        let games: Vec<Game> =
            self.games()?.into_iter().filter(|g| g.tracked && !g.hidden && g.save_count > 0).collect();
        let mut out = Vec::new();
        for g in games {
            match self.backup_game(g.id, trigger, false).await {
                Ok(o) => out.push(o),
                Err(Error::Conflict(_)) => {}
                Err(e) => return Err(e),
            }
        }
        let created = out.iter().filter(|o| o.status == "created").count();
        if trigger != "schedule" || created > 0 {
            self.log(
                "info",
                "backup",
                None,
                &format!(
                    "Backed up {created} of {} games ({} unchanged)",
                    out.len(),
                    out.iter().filter(|o| o.status == "unchanged").count()
                ),
                json!({}),
            );
        }
        Ok(out)
    }

    /// Drop this device's old unpinned backups of a game beyond the retention policy.
    pub fn apply_retention(&self, game_id: i64) -> Result<usize> {
        let cfg = self.config();
        let backups = self.db.device_backups(game_id, &self.device_id)?;
        let cutoff = (cfg.backup.keep_days > 0)
            .then(|| time::OffsetDateTime::now_utc() - time::Duration::days(i64::from(cfg.backup.keep_days)));
        let mut kept = 0u32;
        let mut removed = 0;
        for b in backups {
            if b.pinned {
                continue;
            }
            kept += 1;
            let too_many = cfg.backup.keep_last > 0 && kept > cfg.backup.keep_last;
            let too_old = cutoff.is_some_and(|c| util::parse_iso(&b.created_at).is_some_and(|t| t < c)) && kept > 1;
            if too_many || too_old {
                self.remove_backup_files(&b);
                self.db.delete_backup_row(b.id)?;
                removed += 1;
            }
        }
        Ok(removed)
    }

    fn remove_backup_files(&self, b: &Backup) {
        let p = Path::new(&b.path);
        // Only delete files inside our backup stores (now and earlier folders, hub uploads).
        if p.starts_with(self.backups_dir())
            || p.starts_with(self.paths.data_dir.join("hub"))
            || self.previous_backup_dirs().iter().any(|d| p.starts_with(d))
        {
            let _ = std::fs::remove_file(p);
            if let Some(parent) = p.parent() {
                let _ = std::fs::remove_dir(parent);
            }
        }
    }

    pub fn delete_backup(&self, id: i64) -> Result<()> {
        let b = self.db.backup(id)?;
        self.remove_backup_files(&b);
        self.db.delete_backup_row(id)?;
        self.log(
            "info",
            "backup",
            Some(b.game_id),
            &format!("Deleted backup #{} of {}", b.generation, b.game_title),
            json!({}),
        );
        self.emit(Live::Game { id: b.game_id });
        Ok(())
    }

    /// Re-encode a backup with another codec/level (the tar payload and its content hash are
    /// kept byte-for-byte). Keeps the smaller file. Returns the bytes saved.
    pub async fn recompress_backup(self: &Arc<Self>, id: i64, algorithm: &str, level: i64) -> Result<i64> {
        let b = self.db.backup(id)?;
        let path = PathBuf::from(&b.path);
        if !path.exists() {
            return Err(Error::NotFound("the archive file is missing".into()));
        }
        if b.encrypted {
            return Err(Error::invalid("an end-to-end encrypted backup cannot be recompressed"));
        }
        let algorithm = algorithm.to_string();
        let tmp = path.with_extension("recompress.bfr");
        let (p2, t2) = (path.clone(), tmp.clone());
        let info = tokio::task::spawn_blocking(move || archive::recompress(&p2, &t2, &algorithm, level)).await??;
        let new_size = std::fs::metadata(&tmp)?.len() as i64;
        if info.content_hash != b.content_hash && !b.content_hash.is_empty() {
            let _ = std::fs::remove_file(&tmp);
            return Err(Error::Archive("recompression changed the content; kept the original".into()));
        }
        if new_size >= b.size {
            let _ = std::fs::remove_file(&tmp);
            return Ok(0);
        }
        std::fs::rename(&tmp, &path)?;
        let hash = archive::file_hash(&path)?;
        self.db.set_backup_archive(id, new_size, &info.algorithm, info.level, &hash)?;
        self.emit(Live::Game { id: b.game_id });
        Ok(b.size - new_size)
    }

    /// Recompress every local backup with the configured codec/level.
    pub async fn optimize_all(self: &Arc<Self>) -> Result<(usize, i64)> {
        let cfg = self.config();
        let (mut n, mut saved) = (0, 0);
        for b in self.db.backups(None, None, 1_000_000)? {
            if b.encrypted || (b.compression == cfg.backup.compression && b.level >= cfg.backup.level) {
                continue;
            }
            if let Ok(s) = self.recompress_backup(b.id, &cfg.backup.compression, cfg.backup.level).await
                && s > 0
            {
                n += 1;
                saved += s;
            }
        }
        self.log(
            "success",
            "system",
            None,
            &format!("Recompressed {n} backups, saved {}", util::human_bytes(saved.max(0) as u64)),
            json!({}),
        );
        Ok((n, saved))
    }

    pub fn backup_info(&self, id: i64) -> Result<(Backup, ArchiveInfo)> {
        let b = self.db.backup(id)?;
        if !Path::new(&b.path).exists() {
            self.db.set_backup_status(id, "missing", false)?;
            return Err(Error::NotFound(format!("the archive file is missing: {}", b.path)));
        }
        let plain = self.open_archive(&b)?;
        let info = archive::read(plain.path())?;
        Ok((b, info))
    }

    /// A readable (plain) copy of a backup's archive: the file itself, or — for an end-to-end
    /// encrypted hub copy — a decrypted temporary file, when this install has the key.
    pub fn open_archive(&self, b: &Backup) -> Result<PlainArchive> {
        let path = PathBuf::from(&b.path);
        if !path.exists() {
            return Err(Error::NotFound("the archive file is missing".into()));
        }
        if !crate::crypto::is_encrypted(&path) {
            return Ok(PlainArchive::Original(path));
        }
        let key = self.config().hub.e2e_key;
        if key.is_empty() {
            return Err(Error::invalid(
                "this backup is end-to-end encrypted; only a device with its passphrase can open it",
            ));
        }
        let key = crate::crypto::key_from_hex(&key)?;
        let tmp = tempfile::Builder::new().prefix("decrypted-").suffix(".bfr").tempfile_in(self.paths.staging_dir())?;
        crate::crypto::decrypt_file(&path, tmp.path(), &key)?;
        Ok(PlainArchive::Decrypted(tmp))
    }

    pub async fn verify_backup(self: &Arc<Self>, id: i64) -> Result<VerifyInfo> {
        let b = self.db.backup(id)?;
        let path = PathBuf::from(&b.path);
        if !path.exists() {
            self.db.set_backup_status(id, "missing", false)?;
            return Err(Error::NotFound("the archive file is missing".into()));
        }
        let expected = b.file_hash.clone();
        let info = tokio::task::spawn_blocking(move || {
            if crate::crypto::is_encrypted(&path) {
                // Unreadable here by design: the file hash is what can be checked.
                let hash = archive::file_hash(&path)?;
                let ok = expected.is_empty() || hash == expected;
                return Ok::<_, Error>(VerifyInfo {
                    ok,
                    file_hash: hash,
                    payload_hash: String::new(),
                    content_hash: String::new(),
                    content_ok: None,
                    message: if ok { "end-to-end encrypted; file intact".into() } else { "file hash mismatch".into() },
                });
            }
            archive::verify(&path, Some(&expected).filter(|e| !e.is_empty()).map(String::as_str), true)
        })
        .await??;
        self.db.set_backup_status(id, if info.ok { "verified" } else { "corrupt" }, info.ok)?;
        self.log(
            if info.ok { "success" } else { "error" },
            "verify",
            Some(b.game_id),
            &format!(
                "Backup #{} of {}: {}",
                b.generation,
                b.game_title,
                if info.ok { "verified" } else { &info.message }
            ),
            json!({"backup_id": id}),
        );
        self.emit(Live::Game { id: b.game_id });
        Ok(info)
    }

    // ---- restore ---------------------------------------------------------------

    pub async fn restore(self: &Arc<Self>, backup_id: i64, opts: RestoreOptions) -> Result<RestoreOutcome> {
        let b = self.db.backup(backup_id)?;
        let cfg = self.config();
        let safety = opts.safety_backup.unwrap_or(cfg.backup.safety_backup_before_restore) && opts.target.is_none();
        let mut safety_id = None;
        if safety {
            let o = self.backup_game(b.game_id, "pre-restore", false).await?;
            if o.status == "error" {
                return Err(Error::other(format!("safety backup failed, nothing was restored: {}", o.message)));
            }
            safety_id = o.backup.map(|x| x.id);
        }
        let _claim = self.claim(b.game_id)?;
        self.status_mut(|s| s.restoring.push(b.game_id));
        let me = self.clone();
        let result = tokio::task::spawn_blocking(move || me.restore_blocking(&b, &opts)).await?;
        let game_id = self.db.backup(backup_id).map(|b| b.game_id).unwrap_or_default();
        self.status_mut(|s| s.restoring.retain(|g| *g != game_id));
        let mut outcome = result?;
        outcome.safety_backup_id = safety_id;
        self.emit(Live::Game { id: game_id });
        Ok(outcome)
    }

    fn restore_blocking(&self, b: &Backup, opts: &RestoreOptions) -> Result<RestoreOutcome> {
        let plain = self.open_archive(b)?;
        let path = plain.path();
        let info = archive::read(path)?;
        let roots = archive::roots(&info);
        let foreign = b.device_id != self.device_id;
        let dests = self.restore_destinations(b.game_id, &roots, opts.target.as_deref(), foreign)?;
        let tmp = tempfile::Builder::new().prefix("restore-").tempdir_in(self.paths.staging_dir())?;
        let files = archive::extract(path, tmp.path(), opts.files.clone())?;
        let mut restored = 0;
        for (root, dest) in roots.iter().zip(&dests) {
            let src = if root.name == "." { tmp.path().to_path_buf() } else { tmp.path().join(&root.name) };
            if root.kind == "file" {
                // A single-file root was staged as `<name>/<file name>`.
                if let Some(f) = std::fs::read_dir(&src).ok().and_then(|mut rd| rd.find_map(|e| e.ok())) {
                    copy_file(&f.path(), dest)?;
                    restored += 1;
                }
                continue;
            }
            for e in walkdir::WalkDir::new(&src).into_iter().filter_map(std::result::Result::ok) {
                if e.file_type().is_file() {
                    let rel = e.path().strip_prefix(&src).unwrap_or(e.path());
                    copy_file(e.path(), &dest.join(rel))?;
                    restored += 1;
                }
            }
        }
        drop(files);
        let registry_keys = crate::registry::import_restored(self, b.game_id, &dests);
        self.db.refresh_locations(b.game_id)?;
        let where_ = dests.iter().map(|d| d.to_string_lossy().into_owned()).collect::<Vec<_>>();
        self.log(
            "success",
            "restore",
            Some(b.game_id),
            &format!(
                "Restored {} files of {} from backup #{} ({})",
                restored, b.game_title, b.generation, b.created_at
            ),
            json!({"backup_id": b.id, "destinations": where_, "registry_keys": registry_keys}),
        );
        Ok(RestoreOutcome {
            backup_id: b.id,
            restored_files: restored,
            destinations: where_,
            safety_backup_id: None,
            message: format!("Restored {restored} files"),
        })
    }

    /// Where each archive root goes on this device. A backup made on another device maps
    /// onto this device's save locations for the game (each root to the location whose path
    /// ends the most like it), so it never writes into that device's folder layout.
    fn restore_destinations(
        &self,
        game_id: i64,
        roots: &[Root],
        target: Option<&str>,
        foreign: bool,
    ) -> Result<Vec<PathBuf>> {
        if let Some(t) = target {
            let t = util::expand_tilde(Path::new(t.trim()));
            if !t.is_absolute() {
                return Err(Error::invalid("the target folder must be an absolute path"));
            }
            return Ok(roots
                .iter()
                .map(|r| match (r.name.as_str(), r.kind.as_str()) {
                    (".", _) => t.clone(),
                    (_, "file") => t.join(Path::new(&r.path).file_name().unwrap_or_default()),
                    (_, _) => t.join(Path::new(&r.path).file_name().unwrap_or_default()),
                })
                .collect());
        }
        let here: Vec<PathBuf> = self
            .db
            .locations(game_id)?
            .into_iter()
            .filter(|l| l.enabled && (l.exists || l.origin == Origin::User.as_str()))
            .map(|l| PathBuf::from(l.path))
            .collect();
        if foreign && !here.is_empty() && roots.len() == here.len() {
            return Ok(match_by_suffix(roots, &here));
        }
        let mut out = Vec::new();
        for (i, r) in roots.iter().enumerate() {
            let original = PathBuf::from(&r.path);
            // Same machine (or same layout): the original path's parent exists.
            if !r.path.is_empty() && original.parent().is_some_and(Path::exists) {
                out.push(original);
                continue;
            }
            // Another device: map onto this device's locations for the game, in order.
            let mapped = if roots.len() == here.len() {
                here.get(i).cloned()
            } else if here.len() == 1 && roots.len() == 1 {
                here.first().cloned()
            } else {
                None
            };
            match mapped {
                Some(p) => out.push(p),
                None => {
                    return Err(Error::invalid(format!(
                        "this backup came from {} which doesn't exist here; choose a folder to restore into",
                        r.path
                    )));
                }
            }
        }
        Ok(out)
    }

    // ---- manifests, live diff, play sessions -----------------------------------

    /// The per-file manifest of a backup (from the database, or the archive for old ones).
    pub fn manifest_of(&self, b: &Backup) -> Result<Vec<FileRecord>> {
        let files = self.db.backup_files(b.id)?;
        if !files.is_empty() || b.file_count == 0 || b.encrypted {
            return Ok(files);
        }
        let p = Path::new(&b.path);
        if !p.exists() {
            return Ok(Vec::new());
        }
        Ok(manifest::from_archive(&archive::read(p)?))
    }

    /// What changed on disk since the game's last backup on this device.
    pub fn changes(&self, game_id: i64) -> Result<Changes> {
        let game = self.game(game_id)?;
        let mut roots: Vec<PathBuf> = self
            .db
            .locations(game_id)?
            .into_iter()
            .filter(|l| l.enabled && Path::new(&l.path).exists())
            .map(|l| PathBuf::from(l.path))
            .collect();
        roots.sort();
        roots.dedup();
        let now = manifest::collect(&roots, &game.include, &game.exclude, &self.hash_cache)?;
        let base = self.db.latest_backup(game_id, &self.device_id)?;
        let old = match &base {
            Some(b) => self.manifest_of(b)?,
            None => Vec::new(),
        };
        let approximate = old.iter().any(|f| f.sha256.is_empty());
        Ok(Changes {
            game_id,
            base_backup_id: base.as_ref().map(|b| b.id),
            base_created_at: base.map(|b| b.created_at),
            approximate,
            diff: manifest::diff(&old, &now),
            running: self.is_running(game_id),
            held: self.hold_reason(game_id, "change"),
        })
    }

    /// File-by-file difference between two backups of the same game (`a` older).
    pub fn compare_backups(&self, a: i64, b: i64) -> Result<Diff> {
        let (ba, bb) = (self.db.backup(a)?, self.db.backup(b)?);
        if ba.game_id != bb.game_id {
            return Err(Error::invalid("both backups must be of the same game"));
        }
        Ok(manifest::diff(&self.manifest_of(&ba)?, &self.manifest_of(&bb)?))
    }

    pub fn is_running(&self, game_id: i64) -> bool {
        self.running.lock().unwrap_or_else(std::sync::PoisonError::into_inner).contains_key(&game_id)
    }

    /// A game process appeared: open a play session.
    pub fn game_started(&self, game_id: i64) {
        let session = self.db.start_session(game_id, &self.device_id).unwrap_or(0);
        self.running
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(game_id, (session, std::time::Instant::now()));
        let list: Vec<i64> =
            self.running.lock().unwrap_or_else(std::sync::PoisonError::into_inner).keys().copied().collect();
        self.status_mut(|s| s.running_games = list);
        if let Ok(g) = self.game(game_id) {
            let hold = self.config().backup.hold_while_playing;
            self.log(
                "info",
                "play",
                Some(game_id),
                &format!("{} started{}", g.title, if hold { " — automatic backups wait until you quit" } else { "" }),
                json!({}),
            );
        }
    }

    /// A game process ended: close its session. Returns the seconds played.
    pub fn game_stopped(&self, game_id: i64) -> i64 {
        let entry = self.running.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&game_id);
        let list: Vec<i64> =
            self.running.lock().unwrap_or_else(std::sync::PoisonError::into_inner).keys().copied().collect();
        self.status_mut(|s| s.running_games = list);
        let secs = entry.and_then(|(sid, _)| self.db.end_session(sid).ok()).unwrap_or(0);
        if let Ok(g) = self.game(game_id) {
            self.log(
                "info",
                "play",
                Some(game_id),
                &format!("{} closed after {}", g.title, util::human_duration(secs)),
                json!({"seconds": secs}),
            );
        }
        secs
    }

    /// Why an automatic backup of a game should wait right now (`None`: go ahead).
    /// `exit` and manual backups are never held.
    pub fn hold_reason(&self, game_id: i64, trigger: &str) -> Option<String> {
        if trigger != "change" && trigger != "schedule" {
            return None;
        }
        let cfg = self.config().backup;
        let last_age = self
            .db
            .latest_backup(game_id, &self.device_id)
            .ok()
            .flatten()
            .and_then(|b| util::parse_iso(&b.created_at))
            .map(|t| (time::OffsetDateTime::now_utc() - t).whole_seconds().max(0) as u64);
        if self.is_running(game_id) && cfg.hold_while_playing {
            let checkpoint = cfg.checkpoint_minutes * 60;
            let started = self
                .running
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get(&game_id)
                .map_or(0, |(_, t)| t.elapsed().as_secs());
            // A checkpoint once the game has run that long and the last backup is that old.
            let due = checkpoint > 0 && started >= checkpoint && last_age.is_none_or(|a| a >= checkpoint);
            if !due {
                return Some(if checkpoint > 0 {
                    format!("game is running — backing up when it closes (or every {} min)", cfg.checkpoint_minutes)
                } else {
                    "game is running — backing up when it closes".into()
                });
            }
            return None;
        }
        let cooldown = cfg.cooldown_minutes * 60;
        if cooldown > 0
            && let Some(age) = last_age
            && age < cooldown
        {
            return Some(format!("cooling down — last backup {} ago", util::human_duration(age as i64)));
        }
        None
    }

    // ---- SteamDB-style metadata -------------------------------------------------

    /// Steam's `appinfo.vdf`, parsed once per change of the file.
    pub fn steam_appinfo(&self) -> Option<SteamApps> {
        let cfg = self.config();
        let path = crate::scan::steam::roots(&cfg.scan)
            .into_iter()
            .map(|r| r.join("appcache/appinfo.vdf"))
            .find(|p| p.is_file())?;
        let mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok()?;
        let mut cache = self.steam_info.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((t, apps)) = cache.as_ref()
            && *t == mtime
        {
            return Some(apps.clone());
        }
        let apps = Arc::new(crate::steamdb::read_appinfo(&path)?);
        *cache = Some((mtime, apps.clone()));
        Some(apps)
    }

    /// Everything Bonfire knows about a game: store facts, cloud status, play time, links.
    pub async fn game_info(self: &Arc<Self>, game_id: i64) -> Result<Value> {
        let g = self.game(game_id)?;
        let me = self.clone();
        let appid = g.steam_app_id;
        let (facts, playtime) = tokio::task::spawn_blocking(move || {
            let facts = appid.and_then(|id| {
                me.steam_appinfo().and_then(|apps| apps.get(&(id as u64)).map(|i| crate::steamdb::facts(id as u64, i)))
            });
            let playtime = appid.and_then(|id| {
                let roots = crate::scan::steam::roots(&me.config().scan);
                crate::steamdb::playtime(&roots).get(&(id as u64)).copied()
            });
            (facts, playtime)
        })
        .await?;
        let entry = g.manifest_name.as_deref().and_then(|n| self.manifest().by_name(n).cloned());
        let protondb = match appid {
            Some(id) if self.config().maintenance.protondb => crate::metadata::protondb(self, id as u64).await,
            _ => None,
        };
        let mut sources: Vec<&str> = Vec::new();
        let locs = self.db.locations(game_id)?;
        for (origin, label) in [
            ("manifest", "Ludusavi manifest"),
            ("steam_autocloud", "Steam Auto-Cloud rules"),
            ("steam_cloud", "Steam Cloud mirror"),
            ("launcher", "Launcher metadata"),
            ("user", "Added by you"),
        ] {
            if locs.iter().any(|l| l.origin == origin) {
                sources.push(label);
            }
        }
        // Steam Cloud coverage: what Steam itself keeps vs. what Bonfire keeps.
        let steam_cloud = facts.as_ref().map(|f| {
            if f.cloud_rules > 0 || f.cloud_quota.is_some_and(|q| q > 0) || f.has_steam_cloud_category {
                "yes"
            } else {
                "no"
            }
        });
        let links = g.steam_app_id.map(|id| {
            json!({
                "steamdb": format!("https://steamdb.info/app/{id}/"),
                "store": format!("https://store.steampowered.com/app/{id}/"),
                "protondb": format!("https://www.protondb.com/app/{id}"),
                "pcgamingwiki": format!("https://www.pcgamingwiki.com/api/appid.php?appid={id}"),
            })
        });
        Ok(json!({
            "game_id": game_id,
            "steam": facts,
            "steam_cloud": steam_cloud,
            "playtime_minutes": playtime.map(|p| p.0),
            "steam_last_played": playtime.map(|p| p.1).filter(|t| *t > 0),
            "bonfire_played_seconds": g.played_seconds,
            "sessions": self.db.sessions(game_id, 20)?,
            "protondb": protondb,
            "manifest": entry.map(|e| json!({
                "name": e.name,
                "steam": e.steam,
                "gog": e.gog,
                "rules": e.files.len(),
                "cloud": e.cloud,
            })),
            "save_sources": sources,
            "links": links,
            "size_history": self.db.backups(None, Some(game_id), 200)?
                .into_iter()
                .rev()
                .map(|b| json!({"at": b.created_at, "original": b.original_size, "stored": b.size}))
                .collect::<Vec<_>>(),
        }))
    }

    // ---- storage ---------------------------------------------------------------

    pub fn storage(&self) -> Result<Value> {
        let dir = self.backups_dir();
        let stats = util::dir_stats(&dir);
        let mut stats_json = self.db.stats(self.owner)?;
        if let Value::Object(m) = &mut stats_json {
            m.insert("backups_dir".into(), json!(dir));
            m.insert("disk_bytes".into(), json!(stats.bytes));
            m.insert("free_bytes".into(), json!(util::free_space(&dir)));
            m.insert("data_dir".into(), json!(self.paths.data_dir));
            m.insert("config_file".into(), json!(self.paths.config_file()));
            m.insert("manifest_entries".into(), json!(self.manifest().len()));
            m.insert("algorithms".into(), json!(archive::supported_algorithms()));
        }
        Ok(stats_json)
    }
}

/// Pair archive roots with this device's locations: greedily by the longest common trailing
/// path (`.../Steam/userdata/1/374320/remote` matches `.../374320/remote`), ties by order.
fn match_by_suffix(roots: &[Root], here: &[PathBuf]) -> Vec<PathBuf> {
    let comps = |s: &str| -> Vec<String> {
        s.replace('\\', "/").split('/').filter(|c| !c.is_empty()).map(str::to_lowercase).collect()
    };
    let common = |a: &[String], b: &[String]| a.iter().rev().zip(b.iter().rev()).take_while(|(x, y)| x == y).count();
    let here_c: Vec<Vec<String>> = here.iter().map(|h| comps(&h.to_string_lossy())).collect();
    let mut pairs: Vec<(usize, usize, usize)> = Vec::new();
    for (i, r) in roots.iter().enumerate() {
        let rc = comps(&r.path);
        for (j, hc) in here_c.iter().enumerate() {
            pairs.push((common(&rc, hc), i, j));
        }
    }
    // Best matches first; equal scores keep the original order.
    pairs.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    let mut out: Vec<Option<PathBuf>> = vec![None; roots.len()];
    let mut used = vec![false; here.len()];
    for (_, i, j) in pairs {
        if out[i].is_none() && !used[j] {
            out[i] = Some(here[j].clone());
            used[j] = true;
        }
    }
    out.into_iter().enumerate().map(|(i, p)| p.unwrap_or_else(|| here[i].clone())).collect()
}

/// A readable archive: the backup file itself, or a decrypted temporary copy.
pub enum PlainArchive {
    Original(PathBuf),
    Decrypted(tempfile::NamedTempFile),
}

impl PlainArchive {
    pub fn path(&self) -> &Path {
        match self {
            PlainArchive::Original(p) => p,
            PlainArchive::Decrypted(t) => t.path(),
        }
    }
}

/// RAII release of a per-game busy flag.
struct Claim<'a> {
    engine: &'a Bonfire,
    game_id: i64,
}

impl Drop for Claim<'_> {
    fn drop(&mut self) {
        self.engine.busy.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&self.game_id);
    }
}

fn copy_file(src: &Path, dst: &Path) -> Result<()> {
    if let Some(p) = dst.parent() {
        std::fs::create_dir_all(p)?;
    }
    // Write to a temp file first so a crash never leaves a half-written save.
    let tmp = dst.with_extension(format!(
        "{}bonfire-tmp",
        dst.extension().map(|e| format!("{}.", e.to_string_lossy())).unwrap_or_default()
    ));
    std::fs::copy(src, &tmp)?;
    if let Ok(t) = src.metadata().and_then(|m| m.modified()) {
        util::set_mtime(&tmp, t);
    }
    std::fs::rename(&tmp, dst)?;
    Ok(())
}

#[cfg(test)]
mod restore_tests {
    use super::*;

    #[test]
    fn roots_match_by_trailing_path() {
        let roots = vec![
            Root { name: "0".into(), path: "/home/deck/.local/share/Steam/userdata/1/374320/remote".into(), kind: "dir".into() },
            Root { name: "1".into(), path: "/home/deck/.local/share/Steam/steamapps/compatdata/374320/pfx/drive_c/users/steamuser/AppData/Roaming/DarkSoulsIII".into(), kind: "dir".into() },
        ];
        let here = vec![
            PathBuf::from(
                "/home/you/.steam/steam/steamapps/compatdata/374320/pfx/drive_c/users/steamuser/AppData/Roaming/DarkSoulsIII",
            ),
            PathBuf::from("/home/you/.steam/steam/userdata/99/374320/remote"),
        ];
        let got = match_by_suffix(&roots, &here);
        assert_eq!(got, vec![here[1].clone(), here[0].clone()]);
    }
}
