use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

use crate::{Desktop, notify, show};
use anyhow::Result;
use bonfire_core::config::Desktop as Preferences;
use bonfire_core::events::{Live, Status};
use futures_util::StreamExt;
use reqwest::Method;
use serde_json::{Value, json};
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager};
use tauri_plugin_autostart::ManagerExt as _;
use tokio_tungstenite::tungstenite::Message;

fn summary(s: &Status) -> String {
    if let Some((done, total)) = s.moving {
        format!("Moving backups {done}/{total}")
    } else if !s.restoring.is_empty() {
        "Restoring saves…".into()
    } else if !s.backing_up.is_empty() {
        "Backing up saves…".into()
    } else if s.scanning {
        "Scanning for games…".into()
    } else if s.paused {
        "Automatic backups paused".into()
    } else if !s.pending_games.is_empty() {
        format!("{} waiting for backup", s.pending_games.len())
    } else {
        format!("Watching {} location{}", s.watching, if s.watching == 1 { "" } else { "s" })
    }
}

fn popup(p: &Preferences, ev: &bonfire_core::Event) -> Option<&'static str> {
    match (ev.kind.as_str(), ev.level.as_str()) {
        ("sync", "warning" | "info") if p.notify_conflicts => Some("Check your saves"),
        (_, "error") | ("disk" | "watch" | "scan", "warning") if p.notify_errors => Some("Bonfire needs attention"),
        ("restore", "success") if p.notify_restores => Some("Saves restored"),
        ("backup", "success")
            if p.notify_backups && ev.data["trigger"] != "manual-checkpoint" && ev.data["trigger"] != "pre-restore" =>
        {
            Some("Backup complete")
        }
        ("play", "info") if p.notify_game_start && ev.data.get("seconds").is_none() => Some("Game started"),
        _ => None,
    }
}

struct Items {
    status: MenuItem<tauri::Wry>,
    attention: MenuItem<tauri::Wry>,
    pause: CheckMenuItem<tauri::Wry>,
    browser: Arc<AtomicBool>,
}

impl Items {
    fn update(&self, app: &AppHandle, s: &Status, unread: u64) {
        let text = summary(s);
        let _ = self.pause.set_checked(s.paused);
        let _ = self.status.set_text(&text);
        let issues = s.conflicts + s.remote_newer;
        let mut badges = Vec::new();
        if unread > 0 {
            badges.push(format!("{unread} unread"));
        }
        if issues > 0 {
            badges.push(format!("{issues} sync issue{}", if issues == 1 { "" } else { "s" }));
        }
        let description = badges.join(", ");
        let label =
            if badges.is_empty() { "Notifications".to_string() } else { format!("Notifications ({description})") };
        let _ = self.attention.set_text(label);
        if let Some(tray) = app.tray_by_id("bonfire") {
            let detail = if !badges.is_empty() { format!(" · {description}") } else { String::new() };
            let _ = tray.set_tooltip(Some(format!("Bonfire · {text}{detail}")));
        }
    }

    async fn listen(&self, app: &AppHandle, last_reminder: &mut Vec<i64>) -> Result<()> {
        let desktop = app.state::<Desktop>();
        let url = desktop.url().replacen("http://", "ws://", 1);
        let (mut ws, _) = tokio_tungstenite::connect_async(format!("{url}/api/v1/ws")).await?;
        let mut prefs = bonfire_core::Config::load(&desktop.paths).desktop;
        self.browser.store(prefs.dashboard == "browser", Ordering::Relaxed);
        let mut status = None;
        let mut unread = 0;
        let mut refresh = true;
        let mut updates = tokio::time::interval(Duration::from_secs(1));
        updates.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut reminders =
            tokio::time::interval_at(tokio::time::Instant::now() + Duration::from_secs(15), Duration::from_secs(1800));
        loop {
            tokio::select! {
                _ = updates.tick(), if refresh => {
                    refresh = false;
                    if let Ok(data) = desktop.request(Method::GET, "notifications?count_only=true", Value::Null).await {
                        unread = data["unread"].as_u64().unwrap_or(0);
                        if let Some(s) = &status {
                            self.update(app,s,unread);
                        }
                    }
                }
                _ = reminders.tick(), if prefs.notify_reminders => {
                    if let Ok(v) = desktop.request(Method::GET,"reminders",Value::Null).await {
                        let mut ids = v.as_array().into_iter().flatten()
                            .filter(|r| !matches!(r["kind"].as_str(),Some("conflict"|"remote_newer")))
                            .filter_map(|r| r["game_id"].as_i64()).collect::<Vec<_>>();
                        ids.sort_unstable();
                        if !ids.is_empty() && *last_reminder != ids {
                            notify(app,"Bonfire reminders",&format!("{} saves need attention. Open Notifications to review them.",ids.len()));
                        }
                        *last_reminder = ids;
                    }
                }
                message = ws.next() => {
                    let Some(message) = message else {break};
                    let Message::Text(text) = message? else { continue };
                    match serde_json::from_str::<Live>(&text) {
                        Ok(Live::Status(s)) => {
                            self.update(app, &s, unread);
                            status = Some(s);
                        }
                        Ok(Live::NotificationsRead { .. }) => refresh = true,
                        Ok(Live::Event(ev)) => {
                            refresh = true;
                            if ev.kind == "system" {
                                prefs = bonfire_core::Config::load(&desktop.paths).desktop;
                                self.browser.store(prefs.dashboard == "browser",Ordering::Relaxed);
                            }
                            if let Some(title) = popup(&prefs,&ev) {
                                if ev.kind=="play" && let (Some(game),Some(status),Some(action))=(ev.data["title"].as_str(),ev.data["protection"].as_str(),ev.data["action"].as_str()) {
                                    notify(app,&format!("Now playing · {game}"),&format!("{status}\n{action}"));
                                } else {notify(app,title,&ev.message);}
                            }
                        }
                        Ok(Live::NewGames { ids }) if prefs.notify_new_games => {
                            notify(app,"New games found",&format!("Review {} games in Bonfire notifications.",ids.len()));
                        }
                        _ => {}
                    }
                }
            }
        }
        Ok(())
    }

    async fn run(self, app: AppHandle) {
        let mut last_reminder = Vec::new();
        loop {
            if let Err(e) = self.listen(&app, &mut last_reminder).await {
                tracing::debug!("Tray disconnected: {e}");
            }
            let _ = self.status.set_text("Disconnected · open Bonfire");
            tokio::time::sleep(Duration::from_secs(4)).await;
            if let Err(e) = app.state::<Desktop>().reconnect(&app).await {
                tracing::warn!("Cannot reattach to Bonfire: {e}");
            }
        }
    }
}

async fn action(app: &AppHandle, id: &str) -> Result<()> {
    let d = app.state::<Desktop>();
    let (method, path, body) = match id {
        "backup" => (Method::POST, "backup-all", json!({})),
        "checkpoint" => (Method::POST, "checkpoint", json!({})),
        "scan" => (Method::POST, "scan", json!({})),
        "pause" => {
            let status = d.request(Method::GET, "status", Value::Null).await?;
            (Method::PUT, "watch", json!({"paused":status["paused"] != true}))
        }
        _ => return Ok(()),
    };
    let result = d.request(method, path, body).await?;
    if id == "checkpoint" {
        notify(app, "Checkpoint pinned", result["title"].as_str().unwrap_or("Game saves backed up"));
    }
    Ok(())
}

pub fn install(app: &tauri::App) -> Result<()> {
    let item = |id: &str, text: &str| MenuItem::with_id(app, id, text, true, None::<&str>);
    let open = item("open", "Open Bonfire")?;
    let attention = item("panel", "Notifications")?;
    let status = MenuItem::with_id(app, "status", "Connecting…", false, None::<&str>)?;
    let backup = item("backup", "Back up all now")?;
    let checkpoint = item("checkpoint", "Checkpoint running game")?;
    let scan = item("scan", "Scan for games")?;
    let pause = CheckMenuItem::with_id(app, "pause", "Pause automatic backups", true, false, None::<&str>)?;
    let autostart = CheckMenuItem::with_id(
        app,
        "autostart",
        "Start at sign-in",
        true,
        app.autolaunch().is_enabled().unwrap_or(false),
        None::<&str>,
    )?;
    let quit = item("quit", "Quit Bonfire desktop")?;
    let sep = || PredefinedMenuItem::separator(app);
    let menu = Menu::with_items(
        app,
        &[&status, &attention, &open, &sep()?, &backup, &checkpoint, &scan, &pause, &sep()?, &autostart, &quit],
    )?;
    let browser = Arc::new(AtomicBool::new(false));
    let items = Items { status, attention, pause: pause.clone(), browser: browser.clone() };
    TrayIconBuilder::with_id("bonfire")
        .icon(tauri::image::Image::from_bytes(include_bytes!("../icons/tray.png"))?)
        .tooltip("Bonfire")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(move |app, event| match event.id.as_ref() {
            "open" => {
                if !browser.load(Ordering::Relaxed) || open::that_detached(app.state::<Desktop>().url()).is_err() {
                    show(app, false);
                }
            }
            "panel" => show(app, true),
            "autostart" => {
                let al = app.autolaunch();
                let result = if al.is_enabled().unwrap_or(false) { al.disable() } else { al.enable() };
                if let Err(e) = result {
                    notify(app, "Couldn't change startup settings", &e.to_string());
                }
                let _ = autostart.set_checked(al.is_enabled().unwrap_or(false));
            }
            "quit" => app.exit(0),
            id => {
                let (app, id, pause) = (app.clone(), id.to_owned(), pause.clone());
                tauri::async_runtime::spawn(async move {
                    if let Err(e) = action(&app, &id).await {
                        if id == "pause" {
                            let _ = pause.set_checked(!pause.is_checked().unwrap_or(false));
                        }
                        notify(&app, "Bonfire couldn't finish", &e.to_string());
                    }
                });
            }
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                let app = tray.app_handle();
                if let Some(w) = app.get_webview_window("panel") {
                    let _ = w.close();
                } else {
                    show(app, true);
                }
            }
        })
        .build(app)?;
    tauri::async_runtime::spawn(items.run(app.handle().clone()));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn status_and_popup_preferences() {
        let mut s = Status { paused: true, ..Default::default() };
        assert!(summary(&s).contains("paused"));
        s.restoring.push(1);
        assert!(summary(&s).contains("Restoring"));
        let mut p = Preferences::default();
        let ev = bonfire_core::Event {
            id: 1,
            kind: "backup".into(),
            level: "success".into(),
            game_id: Some(1),
            user_id: None,
            ts: String::new(),
            message: String::new(),
            data: json!({}),
        };
        assert!(popup(&p, &ev).is_none());
        p.notify_backups = true;
        assert!(popup(&p, &ev).is_some());
    }
}
