//! Bonfire desktop: the engine, the API and the UI of `bonfire serve`, in a native window,
//! with a system tray. Closing the window keeps Bonfire running in the tray so automatic
//! backups (on game exit, on save changes, on schedule) keep working.
//!
//! One engine per install (ADR-018): when the native companion (`bonfire-desk`) or
//! `bonfire serve` already runs it, this app is only the dashboard window onto that one
//! (`--dashboard`, or automatically) and quits when the window closes.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::net::SocketAddr;
use std::sync::Arc;

use bonfire_core::events::Live;
use bonfire_core::{Bonfire, Paths};
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_autostart::ManagerExt as _;
use tauri_plugin_notification::NotificationExt as _;

struct Ui {
    url: String,
}

fn show_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        return;
    }
    let url = app.state::<Ui>().url.clone();
    let Ok(parsed) = url.parse() else { return };
    let built = WebviewWindowBuilder::new(app, "main", WebviewUrl::External(parsed))
        .title("Bonfire")
        .inner_size(1360.0, 880.0)
        .min_inner_size(960.0, 620.0)
        .build();
    if let Err(e) = built {
        tracing::error!("cannot open the window: {e}");
    }
}

fn notify(app: &AppHandle, title: &str, body: &str) {
    let _ = app.notification().builder().title(title).body(body).show();
}

async fn start_server(engine: Arc<Bonfire>) -> std::io::Result<SocketAddr> {
    let cfg = engine.config();
    let preferred: SocketAddr = format!("{}:{}", cfg.server.bind, cfg.server.port)
        .parse()
        .unwrap_or_else(|_| SocketAddr::from(([127, 0, 0, 1], cfg.server.port)));
    let (addr, _handle) = match bonfire_server::bind(engine.clone(), preferred).await {
        Ok(ok) => ok,
        // Port taken (a headless `bonfire serve` already running?): use a free one.
        Err(_) => bonfire_server::bind(engine, SocketAddr::from(([127, 0, 0, 1], 0))).await?,
    };
    Ok(addr)
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_new("info,hyper=warn,reqwest=warn").unwrap_or_default())
        .with_target(false)
        .init();
    let minimized = std::env::args().any(|a| a == "--minimized");
    let paths = Paths::resolve();
    // Another process hosts the engine: be its window, nothing more.
    if let Some(rt) = bonfire_core::instance::running(&paths) {
        dashboard_only(rt.url);
        return;
    }

    let runtime = match tokio::runtime::Runtime::new() {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("Bonfire cannot start: {e}");
            return;
        }
    };
    tauri::async_runtime::set(runtime.handle().clone());

    let guard = match bonfire_core::instance::acquire(&paths) {
        Ok(Some(g)) => g,
        Ok(None) => {
            // Lost a race with another host starting right now.
            std::thread::sleep(std::time::Duration::from_secs(2));
            if let Some(rt) = bonfire_core::instance::running(&paths) {
                dashboard_only(rt.url);
            }
            return;
        }
        Err(e) => {
            eprintln!("Bonfire cannot open its data directory: {e}");
            return;
        }
    };
    let engine = match Bonfire::open(paths) {
        Ok(e) => e,
        Err(e) => {
            eprintln!("Bonfire cannot open its data directory: {e}");
            return;
        }
    };
    let addr = match runtime.block_on(start_server(engine.clone())) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("Bonfire cannot start its server: {e}");
            return;
        }
    };
    let url = format!("http://127.0.0.1:{}", addr.port());
    tracing::info!("Bonfire is running at {url}");
    if let Err(e) = guard.publish(&url, "desktop") {
        tracing::warn!("cannot publish the runtime file: {e}");
    }
    {
        let _guard = runtime.enter();
        bonfire_core::watch::start(engine.clone());
        if engine.config().scan.on_startup {
            let e = engine.clone();
            runtime.spawn(async move {
                if let Ok(r) = e.scan(false).await {
                    let _ = e.db.set_meta("last_scan_report", &serde_json::to_string(&r).unwrap_or_default());
                }
                bonfire_core::art::fetch_missing(&e).await;
            });
        }
    }

    let engine_for_setup = engine.clone();
    let result = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| show_window(app)))
        .plugin(tauri_plugin_autostart::init(tauri_plugin_autostart::MacosLauncher::LaunchAgent, Some(vec!["--minimized"])))
        .plugin(tauri_plugin_notification::init())
        .manage(Ui { url })
        .setup(move |app| {
            let engine = engine_for_setup;
            let handle = app.handle().clone();
            let open = MenuItem::with_id(app, "open", "Open Bonfire", true, None::<&str>)?;
            let backup = MenuItem::with_id(app, "backup", "Back up all now", true, None::<&str>)?;
            let pause = CheckMenuItem::with_id(app, "pause", "Pause automatic backups", true, false, None::<&str>)?;
            let status = MenuItem::with_id(app, "status", "Ready", false, None::<&str>)?;
            let autostart_on = app.autolaunch().is_enabled().unwrap_or(false);
            let autostart = CheckMenuItem::with_id(app, "autostart", "Start with the system", true, autostart_on, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Quit Bonfire", true, None::<&str>)?;
            let sep = || PredefinedMenuItem::separator(app);
            let menu = Menu::with_items(app, &[&open, &backup, &pause, &sep()?, &status, &sep()?, &autostart, &quit])?;

            let tray_icon = tauri::image::Image::from_bytes(include_bytes!("../icons/tray.png"))?;
            let menu_engine = engine.clone();
            let pause_item = pause.clone();
            let autostart_item = autostart.clone();
            TrayIconBuilder::with_id("bonfire")
                .icon(tray_icon)
                .tooltip("Bonfire")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(move |app, event| match event.id.as_ref() {
                    "open" => show_window(app),
                    "backup" => {
                        let e = menu_engine.clone();
                        tauri::async_runtime::spawn(async move {
                            let _ = e.backup_all("manual").await;
                        });
                    }
                    "pause" => {
                        let paused = !menu_engine.status().paused;
                        menu_engine.status_mut(|s| s.paused = paused);
                        let _ = pause_item.set_checked(paused);
                    }
                    "autostart" => {
                        let al = app.autolaunch();
                        let on = al.is_enabled().unwrap_or(false);
                        let _ = if on { al.disable() } else { al.enable() };
                        let _ = autostart_item.set_checked(al.is_enabled().unwrap_or(!on));
                    }
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                        show_window(tray.app_handle());
                    }
                })
                .build(app)?;

            // Mirror engine activity in the tray; notify about what needs attention.
            let mut rx = engine.subscribe();
            let pause_item = pause.clone();
            tauri::async_runtime::spawn(async move {
                loop {
                    match rx.recv().await {
                        Ok(Live::Status(s)) => {
                            let _ = pause_item.set_checked(s.paused);
                            let text = if s.scanning {
                                "Scanning for games…".to_string()
                            } else if !s.restoring.is_empty() {
                                "Restoring saves…".to_string()
                            } else if !s.backing_up.is_empty() {
                                format!("Backing up {} game(s)…", s.backing_up.len())
                            } else if s.paused {
                                "Automatic backups paused".to_string()
                            } else {
                                format!("Watching {} save locations", s.watching)
                            };
                            let _ = status.set_text(&text);
                            if let Some(tray) = handle.tray_by_id("bonfire") {
                                let _ = tray.set_tooltip(Some(format!("Bonfire — {text}")));
                            }
                        }
                        Ok(Live::Event(ev)) => {
                            if ev.level == "error" || (ev.kind == "restore" && ev.level == "success") {
                                notify(&handle, if ev.level == "error" { "Bonfire: something failed" } else { "Bonfire" }, &ev.message);
                            }
                            if ev.kind == "backup" && ev.level == "success" {
                                let _ = status.set_text(&ev.message);
                            }
                        }
                        Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                        Err(_) => break,
                    }
                }
            });

            if !minimized {
                show_window(app.handle());
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing hides to the tray: automatic backups keep running.
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .build(tauri::generate_context!());
    match result {
        Ok(app) => app.run(|_, event| {
            // Keep running in the tray when the last window is hidden.
            if let tauri::RunEvent::ExitRequested { api, code: None, .. } = event {
                api.prevent_exit();
            }
        }),
        Err(e) => eprintln!("Bonfire desktop failed to start: {e}"),
    }
    drop(runtime);
    drop(guard);
}

/// Just the dashboard window onto a Bonfire another process runs; closing it quits.
fn dashboard_only(url: String) {
    let result = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| show_window(app)))
        .manage(Ui { url })
        .setup(|app| {
            show_window(app.handle());
            Ok(())
        })
        .build(tauri::generate_context!());
    match result {
        Ok(app) => app.run(|_, _| {}),
        Err(e) => eprintln!("Bonfire desktop failed to start: {e}"),
    }
}
