//! `bonfire` — one binary for every role: the agent that discovers and backs up saves, the
//! hub other devices sync to, and the web UI. Run with no arguments to serve.

#[cfg(windows)]
mod windows_service;

use std::io::Write;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use bonfire_core::engine::RestoreOptions;
use bonfire_core::{Bonfire, Game, Paths, archive, util};
use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "bonfire",
    version,
    about = "Back up and restore game saves from Steam, Heroic, Lutris, emulators, RecompLauncher and more"
)]
struct Cli {
    /// Start under Windows Service Control Manager (requires an absolute --home).
    #[cfg(windows)]
    #[arg(long)]
    service: bool,
    /// Keep config, database and backups under this folder (portable mode).
    #[arg(long, global = true, env = "BONFIRE_HOME")]
    home: Option<PathBuf>,
    /// Log verbosity (error, warn, info, debug, trace).
    #[arg(long, global = true, env = "BONFIRE_LOG", default_value = "info")]
    log: String,
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Run the web UI/API, the file watcher and automatic backups (the default).
    Serve {
        /// Address to bind (default from config: 127.0.0.1).
        #[arg(long, env = "BONFIRE_BIND")]
        bind: Option<String>,
        #[arg(long, env = "BONFIRE_PORT")]
        port: Option<u16>,
        /// Accept backups from other devices (hub role).
        #[arg(long)]
        hub: bool,
        /// Do not watch saves or back up automatically.
        #[arg(long)]
        no_watch: bool,
        /// Skip the startup scan.
        #[arg(long)]
        no_scan: bool,
    },
    /// Find games and save locations.
    Scan {
        /// Re-download the Ludusavi manifest now.
        #[arg(long)]
        refresh_manifest: bool,
    },
    /// List games and their protection status.
    List {
        /// Include games without saves and hidden ones.
        #[arg(long)]
        all: bool,
        #[arg(long)]
        json: bool,
    },
    /// Back up games (by id, key or part of the title).
    Backup {
        game: Option<String>,
        /// Every tracked game.
        #[arg(long)]
        all: bool,
        /// Even when nothing changed.
        #[arg(long)]
        force: bool,
    },
    /// List backups (optionally of one game).
    Backups { game: Option<String> },
    /// Restore a backup.
    Restore {
        backup_id: i64,
        /// Extract into this folder instead of the original locations.
        #[arg(long)]
        to: Option<String>,
        /// Skip the safety backup of the current saves.
        #[arg(long)]
        no_safety: bool,
    },
    /// Recompress existing backups with the configured codec and level.
    Optimize,
    /// Deep-verify backups.
    Verify {
        backup_id: Option<i64>,
        #[arg(long)]
        all: bool,
    },
    /// Show what is inside any .bfr archive (also old ones).
    Inspect { file: PathBuf },
    /// Extract any .bfr archive into a folder.
    Extract { file: PathBuf, dir: PathBuf },
    /// Pair this device with a hub.
    Pair { url: String, code: String },
    /// Forget the hub.
    Unpair,
    /// Upload backups the hub does not have yet.
    Sync,
    /// Create an API token for scripts.
    Token { name: String },
    /// Set the admin password (creates the admin when there is none).
    ResetPassword {
        #[arg(default_value = "admin")]
        username: String,
    },
    /// List the users of this Bonfire (hub accounts) and their storage.
    Users,
    /// Add a user (asks for the password).
    UserAdd {
        username: String,
        /// Give them admin rights (settings, users, this machine's files).
        #[arg(long)]
        admin: bool,
        /// Shown in the UI ("Mom").
        #[arg(long)]
        display_name: Option<String>,
    },
    /// What changed in a game's saves since its last backup, file by file.
    Changes { game: String },
    /// SteamDB-style facts about a game: store data, Steam Cloud, play time, save sources.
    Info { game: String },
    /// Take a database snapshot now (kept with the daily ones).
    Snapshot,
    /// A checkpoint you name: always made, pinned. Without a game, the one running now
    /// (bind it to a key: `bonfire checkpoint --note "before the boss"`).
    Checkpoint {
        game: Option<String>,
        #[arg(long, short)]
        note: Option<String>,
    },
    /// Move every backup to a new folder and use it from now on.
    MoveBackups { dir: String },
    /// Games with a newer save on another of your devices, and conflicts.
    Conflicts,
    /// Settle a conflict: keep this device's save (`mine`), take the other's (`theirs`), or
    /// keep this one and the other as a pinned backup (`both`).
    Resolve {
        game: String,
        #[arg(value_parser = ["mine", "theirs", "both"])]
        how: String,
    },
    /// Saves that need attention (changed and not backed up, never backed up...).
    Reminders,
    /// End-to-end encrypt uploads to the hub with a passphrase (the same on every device).
    E2e {
        /// Turn it off for new uploads.
        #[arg(long)]
        off: bool,
    },
    /// Hubs this hub replicates with.
    Peers,
    /// Replicate with another hub (an admin API token made there: `bonfire token`).
    PeerAdd {
        name: String,
        url: String,
        token: String,
        #[arg(long, default_value = "push", value_parser = ["push", "pull", "both"])]
        direction: String,
        /// Minutes between automatic runs (0 = only by hand).
        #[arg(long, default_value_t = 60)]
        every: i64,
    },
    /// Replicate now (every peer, or the one named).
    Replicate { peer: Option<String> },
    /// Show paths, launchers found and configuration problems.
    Doctor,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_new(format!("{},hyper=warn,reqwest=warn", cli.log)).unwrap_or_default(),
        )
        .with_target(false)
        .init();
    #[cfg(windows)]
    if cli.service {
        return windows_service::dispatch();
    }
    run_cli(cli)
}

fn run_cli(cli: Cli) -> Result<()> {
    let paths = cli.home.as_deref().map_or_else(Paths::resolve, Paths::rooted);
    let rt = tokio::runtime::Runtime::new()?;
    rt.block_on(run(
        cli.cmd.unwrap_or(Cmd::Serve { bind: None, port: None, hub: false, no_watch: false, no_scan: false }),
        paths,
    ))
}

fn find_game(engine: &Bonfire, q: &str) -> Result<Game> {
    let games = engine.games()?;
    if let Ok(id) = q.parse::<i64>()
        && let Some(g) = games.iter().find(|g| g.id == id)
    {
        return Ok(g.clone());
    }
    if let Some(g) = games.iter().find(|g| g.key == q) {
        return Ok(g.clone());
    }
    let needle = q.to_lowercase();
    let live = |g: &&Game| !g.hidden && (g.installed || g.custom || g.backup_count > 0);
    let exact: Vec<&Game> = games.iter().filter(live).filter(|g| g.title.to_lowercase() == needle).collect();
    if let [one] = exact.as_slice() {
        return Ok((*one).clone());
    }
    let hits: Vec<&Game> = games.iter().filter(live).filter(|g| g.title.to_lowercase().contains(&needle)).collect();
    match hits.as_slice() {
        [one] => Ok((*one).clone()),
        [] => bail!("no game matches \"{q}\" (try `bonfire list --all`)"),
        many => bail!(
            "\"{q}\" matches {} games: {}",
            many.len(),
            many.iter().take(6).map(|g| format!("{} (#{})", g.title, g.id)).collect::<Vec<_>>().join(", ")
        ),
    }
}

async fn run(cmd: Cmd, paths: Paths) -> Result<()> {
    if let Cmd::Inspect { file } = &cmd {
        let info = archive::read(file)?;
        println!("{}", serde_json::to_string_pretty(&info)?);
        return Ok(());
    }
    if let Cmd::Extract { file, dir } = &cmd {
        let files = archive::extract(file, dir, None)?;
        println!("Extracted {} files into {}", files.len(), dir.display());
        return Ok(());
    }
    // One engine per install: `serve` refuses to start next to the desktop app (ADR-018).
    let guard = if matches!(cmd, Cmd::Serve { .. }) {
        match bonfire_core::instance::acquire(&paths)? {
            Some(g) => Some(g),
            None => {
                let at = bonfire_core::instance::running(&paths)
                    .map(|r| format!(" at {} ({})", r.url, r.host))
                    .unwrap_or_default();
                bail!("Bonfire is already running{at}; open that one instead");
            }
        }
    } else {
        None
    };
    let running = bonfire_core::instance::running(&paths);
    let engine = Bonfire::open(paths).context("cannot open the Bonfire data directory")?;
    match cmd {
        Cmd::Serve { bind, port, hub, no_watch, no_scan } => {
            serve(engine, bind, port, hub, no_watch, no_scan, guard).await?;
        }
        Cmd::Checkpoint { game, note } => {
            let game_id = game.map(|g| find_game(&engine, &g)).transpose()?.map(|g| g.id);
            let note = note.unwrap_or_default();
            // The running Bonfire takes it (it knows which game is running, and notifies).
            let out: serde_json::Value = if let Some(rt) = &running {
                reqwest_post(&rt.url, "/api/v1/checkpoint", serde_json::json!({"game_id": game_id, "note": note}))
                    .await?
            } else {
                serde_json::to_value(engine.checkpoint(game_id, &note).await?)?
            };
            println!(
                "Checkpoint of {}: {}",
                out["title"].as_str().unwrap_or("?"),
                out["backup"]["note"].as_str().unwrap_or("saved")
            );
        }
        Cmd::MoveBackups { dir } => {
            if running.is_some() {
                bail!("stop the running Bonfire first, or move the backups from Settings → Backups");
            }
            let r = engine.move_backups(&dir).await?;
            println!(
                "Moved {} backups ({}) to {}.{}",
                r.moved,
                util::human_bytes(r.bytes),
                r.to,
                if r.failed.is_empty() {
                    String::new()
                } else {
                    format!(
                        "\n{} could not be moved (the folder setting was kept):\n  {}",
                        r.failed.len(),
                        r.failed.join("\n  ")
                    )
                }
            );
        }
        Cmd::Conflicts => {
            if !bonfire_core::sync::active(&engine) {
                println!("Sync is off: pair this device with a hub (or turn on hub mode) to compare devices.");
                return Ok(());
            }
            let (newer, conflicts) = bonfire_core::sync::check(&engine).await?;
            for i in bonfire_core::sync::issues(&engine, engine.owner)? {
                println!(
                    "  {:<13} {}  (other: {} at {})",
                    i["state"].as_str().unwrap_or(""),
                    i["title"].as_str().unwrap_or(""),
                    i["remote"]["device_name"].as_str().unwrap_or("?"),
                    i["remote"]["created_at"].as_str().unwrap_or("?")
                );
            }
            println!(
                "{newer} newer save(s) elsewhere, {conflicts} conflict(s). Settle one with `bonfire resolve <game> mine|theirs|both`."
            );
        }
        Cmd::Resolve { game, how } => {
            let g = find_game(&engine, &game)?;
            let how = match how.as_str() {
                "mine" => bonfire_core::sync::Resolution::KeepLocal,
                "theirs" => bonfire_core::sync::Resolution::UseRemote,
                _ => bonfire_core::sync::Resolution::KeepBoth,
            };
            bonfire_core::sync::resolve(&engine, g.id, how).await?;
            println!("{} is settled.", g.title);
        }
        Cmd::Reminders => {
            let r = engine.reminders(engine.owner)?;
            if r.is_empty() {
                println!("Nothing needs attention.");
            }
            for x in r {
                println!("  {:<12} {}", x.kind, x.message);
            }
        }
        Cmd::E2e { off } => {
            if off {
                bonfire_core::hub::set_passphrase(&engine, "").await?;
                println!("End-to-end encryption is off for new uploads.");
            } else {
                print!("Passphrase (the same on every device of yours, at least 8 characters): ");
                std::io::stdout().flush()?;
                let mut pw = String::new();
                std::io::stdin().read_line(&mut pw)?;
                bonfire_core::hub::set_passphrase(&engine, pw.trim_end_matches(['\r', '\n'])).await?;
                println!(
                    "Uploads now leave this device encrypted. Keep the passphrase safe: without it, the hub copies cannot be opened."
                );
            }
        }
        Cmd::Peers => {
            for p in engine.db.peers()? {
                println!(
                    "{:<4} {:<16} {:<40} {:<5} every {:>4} min  last: {}",
                    p.id,
                    p.name,
                    p.url,
                    p.direction,
                    p.interval_minutes,
                    p.last_sync_at.unwrap_or_else(|| "never".into())
                );
            }
        }
        Cmd::PeerAdd { name, url, token, direction, every } => {
            let (name, url) = bonfire_core::replicate::validate(&name, &url, &direction)?;
            let id = engine.db.create_peer(&name, &url, token.trim(), &direction, every.max(0))?;
            println!("Added peer #{id} {name}; run `bonfire replicate {name}` to sync now.");
        }
        Cmd::Replicate { peer } => {
            for p in engine
                .db
                .peers()?
                .into_iter()
                .filter(|p| peer.as_ref().is_none_or(|n| &p.name == n || p.id.to_string() == *n))
            {
                let r = bonfire_core::replicate::sync_peer(&engine, &p).await?;
                println!("{}: {} sent, {} received", p.name, r["pushed"], r["pulled"]);
            }
        }
        Cmd::Scan { refresh_manifest } => {
            let r = engine.scan(refresh_manifest).await?;
            for l in r.launchers.iter().filter(|l| l.enabled) {
                let state = match (&l.error, l.detected) {
                    (Some(e), _) => format!("error: {e}"),
                    (None, true) => format!("{} games, {} with saves", l.games, l.with_saves),
                    (None, false) => "not found".into(),
                };
                println!("  {:<16} {state}", l.label);
            }
            println!(
                "{} games ({} new, {} with saves) in {:.1}s",
                r.games,
                r.new_games,
                r.with_saves,
                r.duration_ms as f64 / 1000.0
            );
            if let Some(e) = r.manifest_error {
                println!("warning: {e}");
            }
        }
        Cmd::List { all, json } => {
            let games: Vec<Game> =
                engine.games()?.into_iter().filter(|g| all || (!g.hidden && g.save_count > 0)).collect();
            if json {
                println!("{}", serde_json::to_string_pretty(&games)?);
            } else {
                for g in games {
                    println!(
                        "#{:<4} {:<12} {:<11} {:>9}  {}",
                        g.id,
                        g.status,
                        g.launcher,
                        util::human_bytes(g.save_bytes as u64),
                        g.title
                    );
                }
            }
        }
        Cmd::Backup { game, all, force } => {
            // Hand live writes to the host so they share its backup/restore claims
            // and the tray receives the same events as it does for dashboard actions.
            let single = game.is_some() && !all;
            let games = match game.filter(|_| !all) {
                Some(q) => vec![find_game(&engine, &q)?.id],
                None => engine.db.watched_games(engine.owner)?.into_iter().map(|g| g.id).collect(),
            };
            let mut failed = 0;
            for id in games {
                let o: bonfire_core::BackupOutcome = if let Some(rt) = &running {
                    let path = format!("/api/v1/games/{id}/backup");
                    serde_json::from_value(reqwest_post(&rt.url, &path, serde_json::json!({"force":force})).await?)?
                } else {
                    engine.backup_game(id, "cli", force).await?
                };
                println!("{:<10} {}: {}", o.status, o.title, o.message);
                failed += usize::from(o.status == "error" || (single && o.status == "no_saves"));
            }
            if failed != 0 {
                bail!("{failed} backup(s) failed");
            }
        }
        Cmd::Backups { game } => {
            let gid = match game {
                Some(q) => Some(find_game(&engine, &q)?.id),
                None => None,
            };
            for b in engine.db.backups(Some(engine.owner), gid, 500)? {
                println!(
                    "#{:<5} {}  {:<28} gen {:<3} {:>9}  {:<8} {}{}{}",
                    b.id,
                    b.created_at,
                    b.game_title.chars().take(28).collect::<String>(),
                    b.generation,
                    util::human_bytes(b.size as u64),
                    b.status,
                    if b.pinned { "📌 " } else { "" },
                    if b.device_id == engine.device_id { String::new() } else { format!("from {} ", b.device_name) },
                    if b.note.is_empty() { String::new() } else { format!("\"{}\"", b.note) }
                );
            }
        }
        Cmd::Restore { backup_id, to, no_safety } => {
            let opts = RestoreOptions { target: to, safety_backup: no_safety.then_some(false), files: None };
            let o: bonfire_core::engine::RestoreOutcome = if let Some(rt) = &running {
                let path = format!("/api/v1/backups/{backup_id}/restore");
                serde_json::from_value(reqwest_post(&rt.url, &path, serde_json::to_value(&opts)?).await?)?
            } else {
                engine.restore(backup_id, opts).await?
            };
            println!("{} into {}", o.message, o.destinations.join(", "));
            if let Some(id) = o.safety_backup_id {
                println!("The previous saves were kept as backup #{id}.");
            }
        }
        Cmd::Verify { backup_id, all } => {
            let ids: Vec<i64> = match (backup_id, all) {
                (Some(id), _) => vec![id],
                (None, true) => engine.db.backups(None, None, 100_000)?.into_iter().map(|b| b.id).collect(),
                _ => bail!("give a backup id or --all"),
            };
            let mut bad = 0;
            for id in ids {
                match engine.verify_backup(id).await {
                    Ok(v) if v.ok => println!("#{id}: ok"),
                    Ok(v) => {
                        bad += 1;
                        println!("#{id}: CORRUPT — {}", v.message);
                    }
                    Err(e) => {
                        bad += 1;
                        println!("#{id}: {e}");
                    }
                }
            }
            if bad > 0 {
                bail!("{bad} backup(s) failed verification");
            }
        }
        Cmd::Optimize => {
            let (n, saved) = engine.optimize_all().await?;
            println!("Recompressed {n} backups, saved {}.", util::human_bytes(saved.max(0) as u64));
        }
        Cmd::Pair { url, code } => {
            bonfire_core::hub::pair(&engine, &url, &code).await?;
            println!("Paired with {url}; new backups will be uploaded there.");
        }
        Cmd::Unpair => bonfire_core::hub::unpair(&engine)?,
        Cmd::Sync => println!("Uploaded {} backups.", bonfire_core::hub::sync_pending(&engine).await?),
        Cmd::Token { name } => {
            let (token, prefix) = bonfire_server::new_token();
            engine.db.create_token(engine.owner, &name, &prefix, &bonfire_server::sha256_hex(&token), None)?;
            println!("{token}\n(shown once; send it as `Authorization: Bearer <token>`)");
        }
        Cmd::ResetPassword { username } => {
            print!("New password for {username}: ");
            std::io::stdout().flush()?;
            let mut pw = String::new();
            std::io::stdin().read_line(&mut pw)?;
            let pw = pw.trim_end_matches(['\r', '\n']);
            if pw.len() < 8 {
                bail!("use at least 8 characters");
            }
            let hash = bonfire_server::hash_password(pw).map_err(|e| anyhow::anyhow!(e.1))?;
            match engine.db.user_by_name(&username)? {
                Some((id, ..)) => engine.db.set_password(id, &hash)?,
                // No such user: name the owner account (first setup), or add an admin.
                None if !engine.db.admin_has_password()? => {
                    engine.db.update_user(engine.owner, Some(&username), None, None, Some(false), Some(&username))?;
                    engine.db.set_password(engine.owner, &hash)?;
                }
                None => {
                    engine.db.create_user(&username, &hash, "admin", &username)?;
                }
            }
            println!("Password set for {username}.");
        }
        Cmd::Users => {
            for u in engine.db.users()? {
                println!(
                    "{:<4} {:<16} {:<20} {:<7} {:>4} games {:>3} devices {:>10}{}{}",
                    u.id,
                    u.username,
                    u.display_name,
                    u.role,
                    u.games,
                    u.devices,
                    util::human_bytes(u.used_bytes as u64),
                    if u.quota_bytes > 0 {
                        format!(" / {}", util::human_bytes(u.quota_bytes as u64))
                    } else {
                        String::new()
                    },
                    if u.disabled { "  (disabled)" } else { "" }
                );
            }
        }
        Cmd::UserAdd { username, admin, display_name } => {
            print!("Password for {username}: ");
            std::io::stdout().flush()?;
            let mut pw = String::new();
            std::io::stdin().read_line(&mut pw)?;
            let pw = pw.trim_end_matches(['\r', '\n']);
            if pw.len() < 8 {
                bail!("use at least 8 characters");
            }
            let hash = bonfire_server::hash_password(pw).map_err(|e| anyhow::anyhow!(e.1))?;
            let display = display_name.unwrap_or_else(|| username.clone());
            let id = engine.db.create_user(&username, &hash, if admin { "admin" } else { "member" }, &display)?;
            println!("Added {display} (user #{id}). They can now log in to this Bonfire and pair their devices.");
        }
        Cmd::Changes { game } => {
            let g = find_game(&engine, &game)?;
            let c = engine.changes(g.id)?;
            match &c.base_created_at {
                Some(at) => println!("{} — changes since the backup of {at}:", g.title),
                None => println!("{} has no backup yet; everything is new:", g.title),
            }
            for f in &c.diff.changes {
                let size = |s: Option<i64>| s.map_or("-".to_string(), |s| util::human_bytes(s as u64));
                println!("  {:<9} {:>10} -> {:<10} {}", f.change, size(f.old_size), size(f.new_size), f.path);
            }
            println!(
                "{} added, {} modified, {} removed, {} unchanged ({} only touched){}",
                c.diff.added,
                c.diff.modified,
                c.diff.removed,
                c.diff.unchanged,
                c.diff.touched,
                c.held.map(|h| format!("\nAutomatic backup waiting: {h}")).unwrap_or_default()
            );
        }
        Cmd::Info { game } => {
            let g = find_game(&engine, &game)?;
            println!("{}", serde_json::to_string_pretty(&engine.game_info(g.id).await?)?);
        }
        Cmd::Snapshot => {
            let keep = engine.config().maintenance.db_snapshots_keep.max(1) as usize;
            match bonfire_core::watch::db_snapshot(&engine, keep)? {
                Some(p) => println!("Snapshot written to {}", p.display()),
                None => println!("Today's snapshot already exists in {}", engine.paths.db_snapshots_dir().display()),
            }
        }
        Cmd::Doctor => doctor(&engine).await?,
        Cmd::Inspect { .. } | Cmd::Extract { .. } => {}
    }
    Ok(())
}

/// SIGTERM (`docker stop`, `systemctl stop`, `kill`); never on other systems.
async fn terminated() {
    #[cfg(unix)]
    if let Ok(mut s) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
        s.recv().await;
        return;
    }
    #[cfg(windows)]
    windows_service::shutdown().await;
    #[cfg(not(windows))]
    std::future::pending::<()>().await;
}

/// POST to the running Bonfire (this machine: trusted without a login).
async fn reqwest_post(base: &str, path: &str, body: serde_json::Value) -> Result<serde_json::Value> {
    let resp = bonfire_core::hub::client()?
        .post(format!("{base}{path}"))
        .header("x-bonfire", "1")
        .json(&body)
        .send()
        .await
        .context("the running Bonfire did not answer")?;
    let ok = resp.status().is_success();
    let v: serde_json::Value = resp.json().await.unwrap_or_default();
    if !ok {
        bail!("{}", v["error"].as_str().unwrap_or("the request failed"));
    }
    Ok(v)
}

async fn serve(
    engine: Arc<Bonfire>,
    bind: Option<String>,
    port: Option<u16>,
    hub: bool,
    no_watch: bool,
    no_scan: bool,
    guard: Option<bonfire_core::instance::Guard>,
) -> Result<()> {
    let mut cfg = engine.config();
    if hub && !cfg.server.hub_enabled {
        cfg.server.hub_enabled = true;
        engine.set_config(cfg.clone())?;
    }
    let host = bind.unwrap_or(cfg.server.bind.clone());
    let addr: SocketAddr = format!(
        "{}:{}",
        if host.contains(':') && !host.starts_with('[') { format!("[{host}]") } else { host },
        port.unwrap_or(cfg.server.port)
    )
    .parse()
    .context("invalid bind address")?;
    let (local, handle) =
        bonfire_server::bind(engine.clone(), addr).await.with_context(|| format!("cannot listen on {addr}"))?;
    println!("Bonfire {} is running at http://{local}", bonfire_core::VERSION);
    if let Some(g) = &guard {
        let host = if local.ip().is_unspecified() {
            if local.is_ipv6() { "::1" } else { "127.0.0.1" }.to_owned()
        } else {
            local.ip().to_string()
        };
        let host = if host.contains(':') { format!("[{host}]") } else { host };
        g.publish(&format!("http://{host}:{}", local.port()), "serve")?;
    }
    if !no_watch {
        bonfire_core::watch::start(engine.clone());
    }
    if !no_scan && cfg.scan.on_startup {
        let e = engine.clone();
        tokio::spawn(async move {
            if let Ok(r) = e.scan(false).await {
                let _ = e.db.set_meta("last_scan_report", &serde_json::to_string(&r).unwrap_or_default());
            }
            bonfire_core::art::fetch_missing(&e).await;
        });
    }
    #[cfg(windows)]
    windows_service::ready()?;
    tokio::select! {
        _ = handle => {}
        Ok(()) = tokio::signal::ctrl_c() => println!("\nStopping."),
        _ = terminated() => println!("Stopping."),
    }
    // Leaving normally releases the instance lock and removes runtime.json.
    drop(guard);
    Ok(())
}

async fn doctor(engine: &Arc<Bonfire>) -> Result<()> {
    let c = engine.config();
    println!("Bonfire {}", bonfire_core::VERSION);
    println!("  device      {} ({})", c.general.device_name, engine.device_id);
    println!("  config      {}", engine.paths.config_file().display());
    println!("  database    {}", engine.paths.db_file().display());
    println!("  backups     {}", engine.backups_dir().display());
    if let Some(free) = util::free_space(&engine.backups_dir()) {
        println!("  free space  {}", util::human_bytes(free));
    }
    println!("  manifest    {} entries", engine.manifest().len());
    println!(
        "  server      {}:{} (hub mode {})",
        c.server.bind,
        c.server.port,
        if c.server.hub_enabled { "on" } else { "off" }
    );
    if !c.hub.url.is_empty() {
        match bonfire_core::hub::status(engine).await {
            Ok(_) => println!("  hub         {} (online)", c.hub.url),
            Err(e) => println!("  hub         {} (unreachable: {e})", c.hub.url),
        }
    }
    let manifest = engine.manifest();
    let found = tokio::task::spawn_blocking({
        let scan = c.scan.clone();
        move || bonfire_core::scan::scan_all(&scan, &manifest, true)
    })
    .await?;
    println!("Launchers:");
    for f in found.iter().filter(|f| f.status.enabled) {
        let s = &f.status;
        println!(
            "  {:<16} {}",
            s.label,
            if let Some(e) = &s.error {
                format!("error: {e}")
            } else if s.detected {
                format!("{} games, {} with saves — {}", s.games, s.with_saves, s.roots.join(", "))
            } else {
                "not found".into()
            }
        );
    }
    Ok(())
}
