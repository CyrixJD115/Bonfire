//! `bonfire-desk` — Bonfire's native desktop companion (iced).
//!
//! It lives in the system tray and keeps the engine running: when no other Bonfire runs on
//! this machine it hosts the engine, the API and the web UI itself; when one does (the
//! desktop window, `bonfire serve`) it connects to that one, and takes over if it goes
//! away (ADR-018). It shows what needs you — conflicts between your devices, newer saves
//! elsewhere, new games, reminders, failures — as notifications and small native windows,
//! and opens the full dashboard (desktop window or browser) for everything else.
//!
//! `bonfire-desk [--panel | --minimized]`

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod api;
mod app;
mod autostart;
mod dashboard;
mod notify;
mod theme;
mod tray;

use std::net::SocketAddr;
use std::sync::{Arc, Mutex, OnceLock};

use bonfire_core::{Bonfire, Paths};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

/// Tray actions waiting for the iced app (handed to its subscription once).
static TRAY_RX: Mutex<Option<UnboundedReceiver<tray::Action>>> = Mutex::new(None);
/// The runtime the engine (when hosted here) runs on.
static RT: OnceLock<tokio::runtime::Handle> = OnceLock::new();
/// The engine and the instance lock, when this process hosts them.
static HOSTED: Mutex<Option<(bonfire_core::instance::Guard, Arc<Bonfire>)>> = Mutex::new(None);

/// The tray's actions as a stream (the iced subscription).
pub fn tray_actions() -> impl futures_util::Stream<Item = tray::Action> {
    let rx = TRAY_RX.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
    futures_util::stream::unfold(rx, |rx| async move {
        let mut rx = rx?;
        let a = rx.recv().await?;
        Some((a, Some(rx)))
    })
}

/// Start the engine, the API/UI and automatic backups in this process.
async fn host(paths: Paths) -> anyhow::Result<String> {
    let guard =
        bonfire_core::instance::acquire(&paths)?.ok_or_else(|| anyhow::anyhow!("another Bonfire is running"))?;
    let engine = Bonfire::open(paths)?;
    let cfg = engine.config();
    let preferred: SocketAddr = format!("{}:{}", cfg.server.bind, cfg.server.port)
        .parse()
        .unwrap_or_else(|_| SocketAddr::from(([127, 0, 0, 1], cfg.server.port)));
    let (addr, _server) = match bonfire_server::bind(engine.clone(), preferred).await {
        Ok(ok) => ok,
        Err(_) => bonfire_server::bind(engine.clone(), SocketAddr::from(([127, 0, 0, 1], 0))).await?,
    };
    let url = format!("http://127.0.0.1:{}", addr.port());
    guard.publish(&url, "desk")?;
    bonfire_core::watch::start(engine.clone());
    if cfg.scan.on_startup {
        let e = engine.clone();
        tokio::spawn(async move {
            if let Ok(r) = e.scan(false).await {
                let _ = e.db.set_meta("last_scan_report", &serde_json::to_string(&r).unwrap_or_default());
            }
            bonfire_core::art::fetch_missing(&e).await;
        });
    }
    tracing::info!("Bonfire is running at {url}");
    *HOSTED.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some((guard, engine));
    Ok(url)
}

/// The engine we were connected to went away: host it here, at the same address when free.
pub async fn takeover(api: api::Api) -> Result<String, String> {
    tokio::time::sleep(std::time::Duration::from_secs(4)).await;
    let paths = Paths::resolve();
    if bonfire_core::instance::running(&paths).is_some() {
        return Ok(String::new());
    }
    let rt = RT.get().cloned().ok_or("no runtime")?;
    let url = rt.spawn(host(paths)).await.map_err(|e| e.to_string())?.map_err(|e| e.to_string())?;
    if url != api.base {
        // A different port: the live connection keeps retrying the old one; restart to follow.
        return Err(format!("Bonfire moved to {url}; restart the companion to follow it"));
    }
    Ok("Bonfire keeps running here".into())
}

fn main() -> iced::Result {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_env("BONFIRE_LOG").unwrap_or_else(|_| {
                tracing_subscriber::EnvFilter::new("info,hyper=warn,reqwest=warn,wgpu=warn,iced=warn")
            }),
        )
        .with_target(false)
        .init();
    let args: Vec<String> = std::env::args().collect();
    let open_panel = args.iter().any(|a| a == "--panel");

    let rt = match tokio::runtime::Runtime::new() {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("Bonfire cannot start: {e}");
            std::process::exit(1);
        }
    };
    let _ = RT.set(rt.handle().clone());
    let paths = Paths::resolve();

    // One companion per user session.
    let desk_lock = paths.data_dir.join("desk.lock");
    let _ = std::fs::create_dir_all(&paths.data_dir);
    let lock = std::fs::File::options().create(true).truncate(false).write(true).open(&desk_lock);
    let _desk_guard = match lock {
        Ok(f) if f.try_lock().is_ok() => f,
        _ => {
            eprintln!("The Bonfire companion is already running (look for it in the system tray).");
            return Ok(());
        }
    };

    let (url, hosted) = match bonfire_core::instance::running(&paths) {
        Some(r) => {
            tracing::info!("connecting to the Bonfire at {} ({})", r.url, r.host);
            (r.url, false)
        }
        None => match rt.block_on(host(paths)) {
            Ok(url) => (url, true),
            Err(e) => {
                eprintln!("Bonfire cannot start: {e}");
                std::process::exit(1);
            }
        },
    };

    let (tx, rx) = unbounded_channel();
    *TRAY_RX.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(rx);
    // Linux: the D-Bus tray runs on the async runtime and can start right away.
    #[cfg(target_os = "linux")]
    let tray = Some(tray::Tray::start(rt.handle(), tx.clone()));
    #[cfg(not(target_os = "linux"))]
    let tray: Option<tray::Tray> = None;
    let tray = Mutex::new(tray);

    let handle = rt.handle().clone();
    let result = iced::daemon(
        move || {
            app::Desk::new(app::Boot {
                api: api::Api::new(&url),
                hosted,
                open_panel,
                tx: tx.clone(),
                tray: tray.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take(),
                rt: handle.clone(),
            })
        },
        app::Desk::update,
        app::Desk::view,
    )
    .title(app::Desk::title)
    .theme(app::Desk::theme)
    .subscription(app::Desk::subscription)
    .run();

    // Quitting stops the engine hosted here (automatic backups stop with it).
    HOSTED.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
    drop(rt);
    result
}
