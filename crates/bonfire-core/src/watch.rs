//! Automatic backups: a file watcher on every tracked save location (debounced), a game
//! process monitor (back up when a game exits — Proton/Wine games included), the interval
//! schedule, the hub retry loop and maintenance (database snapshots, archive re-verification).
//!
//! Backup policy while playing: games rewrite their saves constantly (Elden Ring every
//! minute or so). A change only marks the game *pending*; while it runs, Bonfire waits and
//! backs up once when it exits, plus an optional checkpoint every N minutes. Outside play, a
//! per-game cooldown spaces automatic backups, and identical bytes never make a new backup.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use notify::{RecursiveMode, Watcher};
use serde_json::json;

use crate::engine::Bonfire;

/// Start the background loops. Returns immediately; the tasks live as long as the runtime.
pub fn start(engine: Arc<Bonfire>) {
    let pending: Arc<Mutex<HashMap<i64, Instant>>> = Arc::new(Mutex::new(HashMap::new()));
    tokio::spawn(file_watch(engine.clone(), pending.clone()));
    tokio::spawn(debounce_loop(engine.clone(), pending));
    tokio::spawn(process_loop(engine.clone()));
    tokio::spawn(schedule_loop(engine.clone()));
    tokio::spawn(maintenance_loop(engine.clone()));
    tokio::spawn(sync_loop(engine.clone()));
    tokio::spawn(command_loop(engine.clone()));
    tokio::spawn(peer_loop(engine.clone()));
    tokio::spawn(hub_loop(engine.clone()));
    tokio::spawn(async move {
        // Games set to "back up on startup", once the first scan had a moment.
        tokio::time::sleep(Duration::from_secs(20)).await;
        if !paused(&engine) {
            engine.startup_backups().await;
        }
    });
}

fn paused(engine: &Bonfire) -> bool {
    engine.status().paused
}

/// Most directories belong to a single game. A shared RetroArch folder may hold
/// thousands of games, and a change to one save should queue only its title.
#[derive(Default)]
struct WatchRoot {
    games: Vec<i64>,
    retroarch: HashMap<String, i64>,
}

impl WatchRoot {
    fn insert(&mut self, id: i64, key: &str) {
        if let Some(title) = key.strip_prefix("emu:retroarch:") {
            self.retroarch.insert(title.to_string(), id);
        } else {
            self.games.push(id);
        }
    }

    fn affected(&self, name: &str) -> impl Iterator<Item = i64> + '_ {
        let title = if self.retroarch.is_empty() {
            None
        } else {
            crate::scan::emusplit::retroarch_stem(name)
                .and_then(|stem| self.retroarch.get(&crate::util::slug(&stem)).copied())
        };
        self.games.iter().copied().chain(title)
    }
}

/// Watch every tracked location. Rebuild the watch set when the library changes.
async fn file_watch(engine: Arc<Bonfire>, pending: Arc<Mutex<HashMap<i64, Instant>>>) {
    loop {
        // Subscribe before querying. One refresh absorbs any burst of tracking changes.
        let mut rx = engine.subscribe();
        let mut roots = HashMap::<PathBuf, WatchRoot>::new();
        for (game, path, key) in engine.db.watch_locations().unwrap_or_default() {
            roots.entry(path.into()).or_default().insert(game, &key);
        }
        let map = Arc::new(roots);
        let watcher = if engine.config().backup.auto_on_change {
            let (m, p, e2) = (map.clone(), pending.clone(), engine.clone());
            let w = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
                let Ok(ev) = res else { return };
                if matches!(ev.kind, notify::EventKind::Access(_)) {
                    return;
                }
                let mut changed = Vec::new();
                {
                    let mut pend = p.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                    for path in &ev.paths {
                        let name = path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default();
                        if name.ends_with(".bonfire-tmp") {
                            continue;
                        }
                        for root in path.ancestors().filter_map(|p| m.get(p)) {
                            for g in root.affected(&name) {
                                if pend.insert(g, Instant::now()).is_none() {
                                    changed.push(g);
                                }
                            }
                        }
                    }
                }
                for g in changed {
                    e2.emit(crate::events::Live::Changes { id: g });
                }
            });
            match w {
                Ok(mut w) => {
                    // Watch a file's parent so an atomic replace does not lose the watch.
                    // A shared emulator directory needs one OS watch for all of its games.
                    let mut watches = HashMap::new();
                    for p in map.keys() {
                        if p.is_dir() {
                            watches.insert(p, RecursiveMode::Recursive);
                        }
                    }
                    let mut parents = HashSet::new();
                    for p in map.keys().filter(|p| !p.is_dir()) {
                        if let Some(parent) = p.parent().filter(|dir| dir.is_dir()) {
                            parents.insert(parent.to_path_buf());
                        }
                    }
                    for p in &parents {
                        watches.entry(p).or_insert(RecursiveMode::NonRecursive);
                    }
                    let mut n = 0;
                    for (p, mode) in watches {
                        match w.watch(p, mode) {
                            Ok(()) => n += 1,
                            Err(err) => engine.log(
                                "warning",
                                "watch",
                                None,
                                &format!("Can't watch {}: {err}", p.display()),
                                json!({}),
                            ),
                        }
                    }
                    engine.status_mut(|s| s.watching = n);
                    Some(w)
                }
                Err(e) => {
                    engine.log("warning", "watch", None, &format!("File watching unavailable: {e}"), json!({}));
                    None
                }
            }
        } else {
            engine.status_mut(|s| s.watching = 0);
            None
        };
        // Revisit missing paths on removable drives, and directories created since setup.
        let retry_missing = map.keys().any(|p| !p.exists());
        let retry = tokio::time::sleep(Duration::from_secs(60));
        tokio::pin!(retry);
        loop {
            let event = tokio::select! {
                _ = &mut retry, if retry_missing => break,
                msg = rx.recv() => msg,
            };
            match event {
                Ok(crate::events::Live::Library) => break,
                Ok(crate::events::Live::Event(e)) if e.kind == "system" || e.kind == "source" => break,
                Ok(_) => {}
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => break,
                Err(_) => return,
            }
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
        drop(watcher);
    }
}

/// Back up a game once its saves have been quiet for the debounce period and the play
/// policy allows it (see the module docs). Held games stay pending and are retried.
async fn debounce_loop(engine: Arc<Bonfire>, pending: Arc<Mutex<HashMap<i64, Instant>>>) {
    let mut tick = tokio::time::interval(Duration::from_secs(5));
    let mut last_pending: Vec<i64> = Vec::new();
    loop {
        tick.tick().await;
        let quiet = Duration::from_secs(engine.config().backup.debounce_secs);
        let quiet_games: Vec<i64> = {
            let p = pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            p.iter().filter(|(_, t)| t.elapsed() >= quiet).map(|(g, _)| *g).collect()
        };
        let mut due = Vec::new();
        if !paused(&engine) {
            for g in quiet_games {
                if engine.hold_reason(g, "change").is_none() {
                    due.push(g);
                }
            }
        }
        {
            let mut p = pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            due.retain(|g| p.get(g).is_some_and(|last| last.elapsed() >= quiet));
            for g in &due {
                p.remove(g);
            }
            let mut now: Vec<i64> = p.keys().copied().collect();
            now.sort_unstable();
            if now != last_pending {
                last_pending = now.clone();
                engine.status_mut(|s| s.pending_games = now);
            }
        }
        for g in due {
            if engine.config().backup.auto_on_change && engine.game(g).is_ok_and(|g| g.tracked && !g.hidden) {
                // Allowed while the game runs only when an in-game checkpoint is due.
                let trigger = if engine.is_running(g) { "checkpoint" } else { "change" };
                if matches!(engine.backup_game(g, trigger, false).await, Err(crate::Error::Conflict(_))) {
                    pending
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .entry(g)
                        .or_insert_with(Instant::now);
                }
            }
        }
    }
}

/// Match only a shared emulator record. One executable may run hundreds of titles.
fn emulator_process(key: &str, exe: &str) -> bool {
    let name = exe.rsplit('/').next().unwrap_or("").to_ascii_lowercase();
    let name = name.strip_suffix(".exe").or_else(|| name.strip_suffix(".appimage")).unwrap_or(&name);
    match key {
        "emu:pcsx2" => {
            matches!(name, "pcsx2" | "pcsx2-qt" | "pcsx2x64" | "pcsx2-qtx64" | "pcsx2-qtx64-avx2")
                || name.starts_with("pcsx2-v")
        }
        "emu:retroarch" => name == "retroarch",
        "emu:ryujinx" => matches!(name, "ryujinx" | "ryujinx.ava"),
        "emu:duckstation" => name == "duckstation-qt" || name == "duckstation",
        "emu:dolphin" => matches!(name, "dolphin-emu" | "dolphin-emu-qt"),
        "emu:mgba" => name == "mgba-qt" || name == "mgba",
        "emu:melonds" => name == "melonds",
        "emu:rpcs3" => name == "rpcs3",
        _ => false,
    }
}

fn steam_app_id(cmd: &[String]) -> Option<i64> {
    cmd.iter().find_map(|a| a.strip_prefix("AppId=")?.parse().ok())
}

/// Detect running games by Steam's launch wrapper (`AppId=`), or by their install folder in
/// the executable path or command line (native, Wine and Proton games).
async fn process_loop(engine: Arc<Bonfire>) {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, UpdateKind};
    let Ok(mut sys) = sysinfo::System::new() else {
        tracing::warn!("process monitoring unavailable");
        return;
    };
    // The default refresh loads neither command lines nor (always) executables: without
    // them Proton games are never seen running.
    let kind = ProcessRefreshKind::nothing().with_cmd(UpdateKind::OnlyIfNotSet).with_exe(UpdateKind::OnlyIfNotSet);
    let mut running: HashSet<i64> = HashSet::new();
    let mut tick = tokio::time::interval(Duration::from_secs(4));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tick.tick().await;
        let games: Vec<_> = engine
            .db
            .watched_games(engine.owner)
            .unwrap_or_default()
            .into_iter()
            .filter(|g| g.installed)
            .filter_map(|g| {
                let dir = g.install_dir.filter(|d| d.len() > 3).map(|d| d.replace('\\', "/"));
                (dir.is_some() || g.steam_app_id.is_some())
                    .then(|| (g.id, g.steam_app_id, dir.unwrap_or_default(), g.key))
            })
            .collect();
        if games.is_empty() && running.is_empty() {
            continue;
        }
        sys.refresh_processes_specifics(ProcessesToUpdate::All, true, kind);
        let mut now = HashSet::new();
        for p in sys.processes().values() {
            let exe = p.exe().map(|e| e.to_string_lossy().replace('\\', "/")).unwrap_or_default();
            let args: Vec<String> = p.cmd().iter().map(|a| a.to_string_lossy().replace('\\', "/")).collect();

            let steam_id = steam_app_id(&args);
            for (id, app_id, dir, key) in &games {
                let inside = |s: &str| s.strip_prefix(dir).is_some_and(|rest| rest.starts_with('/'));
                let by_dir = !dir.is_empty() && (inside(&exe) || args.iter().any(|a| inside(a.trim_matches('"'))));
                if by_dir
                    || (app_id.is_some() && *app_id == steam_id)
                    || (key.starts_with("emu:") && emulator_process(key, &exe))
                {
                    now.insert(*id);
                }
            }
        }
        let exited: Vec<i64> = running.difference(&now).copied().collect();
        let started: Vec<i64> = now.difference(&running).copied().collect();
        running = now;
        for id in started {
            engine.game_started(id);
        }
        for id in &exited {
            engine.game_stopped(*id);
        }
        if paused(&engine) || !engine.config().backup.auto_on_exit {
            continue;
        }
        for id in exited {
            // Give the game a moment to flush its last save.
            let e = engine.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(8)).await;
                if !paused(&e)
                    && e.config().backup.auto_on_exit
                    && !e.is_running(id)
                    && e.game(id).is_ok_and(|g| g.tracked && !g.hidden)
                {
                    let _ = e.backup_game(id, "exit", false).await;
                }
            });
        }
    }
}

/// The global interval (for games without their own), and each game's own interval.
async fn schedule_loop(engine: Arc<Bonfire>) {
    let mut last = Instant::now();
    let mut own: HashMap<i64, Instant> = HashMap::new();
    let mut tick = tokio::time::interval(Duration::from_secs(60));
    loop {
        tick.tick().await;
        if paused(&engine) {
            continue;
        }
        let games = engine.db.watched_games(engine.owner).unwrap_or_default();
        let minutes = engine.config().backup.interval_minutes;
        if minutes > 0 && last.elapsed() >= Duration::from_secs(minutes * 60) {
            last = Instant::now();
            let mut created = 0;
            for g in games.iter().filter(|g| g.schedule_minutes.is_none()) {
                if engine.hold_reason(g.id, "schedule").is_none()
                    && let Ok(o) = engine.backup_game(g.id, "schedule", false).await
                {
                    created += usize::from(o.status == "created");
                }
            }
            if created > 0 {
                engine.log(
                    "info",
                    "backup",
                    None,
                    &format!("Scheduled backup: {created} games had changes"),
                    json!({}),
                );
            }
        }
        for g in &games {
            let Some(m) = g.schedule_minutes.filter(|m| *m > 0) else { continue };
            let since = own.entry(g.id).or_insert_with(Instant::now);
            if since.elapsed() >= Duration::from_secs(m as u64 * 60) && engine.hold_reason(g.id, "schedule").is_none() {
                *since = Instant::now();
                let _ = engine.backup_game(g.id, "schedule", false).await;
            }
        }
    }
}

/// Compare with the person's other devices (newer saves, conflicts).
async fn sync_loop(engine: Arc<Bonfire>) {
    tokio::time::sleep(Duration::from_secs(30)).await;
    loop {
        if crate::sync::active(&engine)
            && let Err(e) = crate::sync::check(&engine).await
        {
            tracing::debug!("sync check: {e}");
        }
        let minutes = engine.config().sync.check_minutes.max(1);
        tokio::time::sleep(Duration::from_secs(minutes * 60)).await;
    }
}

/// Requests from the hub's web UI for this device ("restore to my device").
async fn command_loop(engine: Arc<Bonfire>) {
    let mut tick = tokio::time::interval(Duration::from_secs(60));
    loop {
        tick.tick().await;
        let c = engine.config();
        if c.hub.url.is_empty() || c.hub.token.is_empty() {
            continue;
        }
        if let Err(e) = crate::hub::run_commands(&engine).await {
            tracing::debug!("hub commands: {e}");
        }
    }
}

/// Hub-to-hub replication on each peer's interval.
async fn peer_loop(engine: Arc<Bonfire>) {
    let mut tick = tokio::time::interval(Duration::from_secs(120));
    loop {
        tick.tick().await;
        if !paused(&engine) {
            crate::replicate::sync_due(&engine).await;
        }
    }
}

/// Daily database snapshot (kept N days), and re-verification of archives whose last check
/// is too old (a few per hour, so a large library is never verified all at once).
async fn maintenance_loop(engine: Arc<Bonfire>) {
    let mut tick = tokio::time::interval(Duration::from_secs(3600));
    loop {
        tick.tick().await;
        let m = engine.config().maintenance;
        if m.db_snapshots_keep > 0
            && let Err(e) = db_snapshot(&engine, m.db_snapshots_keep as usize)
        {
            engine.log("warning", "system", None, &format!("Database snapshot failed: {e}"), json!({}));
        }
        if m.verify_every_days > 0 && !paused(&engine) {
            for id in engine.db.backups_to_verify(m.verify_every_days, 6).unwrap_or_default() {
                let _ = engine.verify_backup(id).await;
            }
        }
        let cfg = engine.config();
        let dir = cfg.backups_dir(&engine.paths);
        if cfg.backup.min_free_mb > 0
            && let Some(free) = crate::util::free_space(&dir)
            && free < cfg.backup.min_free_mb * 1024 * 1024
        {
            engine.log(
                "warning",
                "disk",
                None,
                &format!("Low disk space for backups: {} free", crate::util::human_bytes(free)),
                json!({"free_bytes": free}),
            );
        }
    }
}

/// One snapshot per day: `bonfire-YYYY-MM-DD.db`; older ones beyond `keep` are removed.
pub fn db_snapshot(engine: &Bonfire, keep: usize) -> crate::Result<Option<std::path::PathBuf>> {
    let dir = engine.paths.db_snapshots_dir();
    std::fs::create_dir_all(&dir)?;
    let day = crate::util::now_iso()[..10].to_string();
    let path = dir.join(format!("bonfire-{day}.db"));
    let made = if path.exists() {
        None
    } else {
        engine.db.snapshot_to(&path)?;
        Some(path)
    };
    let mut all: Vec<std::path::PathBuf> = std::fs::read_dir(&dir)?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("bonfire-")))
        .collect();
    all.sort();
    while all.len() > keep {
        let _ = std::fs::remove_file(all.remove(0));
    }
    Ok(made)
}

/// Retry uploads that failed (hub offline, laptop away from home).
async fn hub_loop(engine: Arc<Bonfire>) {
    let mut tick = tokio::time::interval(Duration::from_secs(300));
    loop {
        tick.tick().await;
        let c = engine.config();
        if c.hub.url.is_empty() || c.hub.token.is_empty() || !c.hub.upload {
            continue;
        }
        let ok = crate::hub::status(&engine).await.is_ok();
        engine.status_mut(|s| s.hub_connected = Some(ok));
        if ok && let Err(e) = crate::hub::sync_pending(&engine).await {
            tracing::debug!("hub sync: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_the_changed_rom_and_whole_folder_watchers_are_queued() {
        let mut root = super::WatchRoot::default();
        root.insert(3, "emu:retroarch:game-a");
        root.insert(4, "emu:retroarch:game-b");
        root.insert(5, "custom:all");
        assert_eq!(root.affected("Game B.state2.png").collect::<Vec<_>>(), [5, 4]);
        assert_eq!(root.affected("Game A.SRM").collect::<Vec<_>>(), [5, 3]);
        assert_eq!(root.affected("Game C.tmp").collect::<Vec<_>>(), [5]);
    }

    #[test]
    fn steam_app_id_argument() {
        let cmd: Vec<String> = ["reaper", "SteamLaunch", "AppId=1245620", "--", "proton", "waitforexitandrun"]
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        assert_eq!(super::steam_app_id(&cmd), Some(1245620));
        assert!(super::emulator_process("emu:pcsx2", "D:/emu/PCSX2-QT.exe"));
        assert!(!super::emulator_process("emu:pcsx2:slus-20001", "/bin/pcsx2-qt"));
        assert!(!super::emulator_process("emu:dolphin", "/usr/bin/dolphin"));
    }
}
