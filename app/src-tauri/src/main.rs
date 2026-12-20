//! Bonfire desktop. Svelte renders both windows. Native actions use the same
//! authenticated API and event stream as the dashboard, even in service mode.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod host;
mod tray;

use bonfire_core::Paths;
use host::{Desktop, Host};
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_notification::NotificationExt as _;

fn window_url(base: &str, panel: bool) -> anyhow::Result<tauri::Url> {
    let url = tauri::Url::parse(base)?;
    Ok(url.join(if panel { "/notifications?panel=1" } else { "/" })?)
}

// Only the active engine origin receives title-bar IPC. Keep native decorations
// until Svelte successfully connects, including during startup and on older hosts.
fn allow_frame(app: &AppHandle, base: &str) {
    if cfg!(target_os = "macos") || std::env::args().any(|a| a == "--native-frame") {
        return;
    }
    let Ok(url) = tauri::Url::parse(base) else { return };
    if url.scheme() != "http" || !matches!(url.host_str(), Some("127.0.0.1" | "[::1]")) {
        return;
    }
    let mut frame = tauri::ipc::CapabilityBuilder::new(format!(
        "bonfire-frame-{}",
        url.port_or_known_default().unwrap_or_default()
    ))
    .windows(["main", "panel"])
    .local(false)
    .remote(format!("{}/*", url.origin().ascii_serialization()));
    for action in ["start-dragging", "is-maximized", "set-decorations", "toggle-maximize", "minimize", "close"] {
        frame = frame.permission(format!("core:window:allow-{action}"));
    }
    if let Err(e) = app.add_capability(frame) {
        tracing::warn!("Using native title bar: {e}");
    }
}

fn show(app: &AppHandle, panel: bool) {
    let label = if panel { "panel" } else { "main" };
    if let Some(w) = app.get_webview_window(label) {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        return;
    }
    let Some(desktop) = app.try_state::<Desktop>() else { return };
    let Ok(url) = window_url(&desktop.url(), panel) else { return };
    let handle = app.clone();
    let builder = WebviewWindowBuilder::new(app, label, WebviewUrl::External(url)).on_navigation(move |next| {
        tauri::Url::parse(&handle.state::<Desktop>().url()).is_ok_and(|local| local.origin() == next.origin())
    });
    let built = if panel {
        builder.title("Bonfire notifications").inner_size(520., 680.).min_inner_size(380., 400.).build()
    } else {
        builder.title("Bonfire").inner_size(1280., 820.).min_inner_size(900., 600.).build()
    };
    if let Err(err) = built {
        tracing::error!("Cannot open {label}: {err}");
        notify(app, "Couldn't open Bonfire", &err.to_string());
    }
}

fn notify(app: &AppHandle, title: &str, body: &str) {
    if let Err(err) = app.notification().builder().title(title).body(body).show() {
        tracing::warn!("Desktop notification unavailable: {err}");
    }
}

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt().with_env_filter("info,hyper=warn,reqwest=warn").with_target(false).init();
    let args: Vec<_> = std::env::args().collect();
    let has = |flag: &str| args.iter().any(|a| a == flag);
    let minimized = has("--minimized");
    let panel = has("--panel");
    let client_only = has("--client");
    let runtime = tokio::runtime::Runtime::new()?;
    tauri::async_runtime::set(runtime.handle().clone());
    let app = tauri::Builder::default()
        // Claim the GUI instance before attempting to acquire the engine lock.
        .plugin(tauri_plugin_single_instance::init(|app, args, _| {
            if !args.iter().any(|a| a == "--minimized") {
                show(app, args.iter().any(|a| a == "--panel"));
            }
        }))
        .plugin(
            tauri_plugin_autostart::Builder::new()
                .app_name("Bonfire")
                .args(if client_only { vec!["--minimized", "--client"] } else { vec!["--minimized"] })
                .build(),
        )
        .plugin(tauri_plugin_notification::init())
        .setup(move |app| {
            let paths = Paths::resolve();
            let host = tauri::async_runtime::block_on(Host::connect(&paths, client_only))?;
            tracing::info!("Bonfire is running at {}", host.url);
            allow_frame(app.handle(), &host.url);
            app.manage(Desktop::new(host, paths, client_only)?);
            tray::install(app)?;
            if !minimized {
                show(app.handle(), panel);
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                // The small window can be discarded to free its webview and socket.
                if window.label() == "main" {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .build(tauri::generate_context!())?;
    app.run(|_, event| {
        if let tauri::RunEvent::ExitRequested { api, code: None, .. } = event {
            api.prevent_exit();
        }
    });
    Ok(())
}
