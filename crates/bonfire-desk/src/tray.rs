//! The system tray: the most summarized view of Bonfire, and the way into everything else.
//!
//! Linux: a StatusNotifierItem over D-Bus (`ksni`) — works on KDE, GNOME (AppIndicator
//! extension), and Wayland bars (Waybar, Quickshell, …) without GTK. Windows and macOS: the
//! native tray through `tray-icon`. Both send [`Action`]s to the iced app.

use tokio::sync::mpsc::UnboundedSender;

use crate::api::TraySummary;

/// What the tray asks the app to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Panel,
    /// The tray icon was clicked here (screen pixels; `0, 0` when the system doesn't say).
    PanelAt(i32, i32),
    ToggleAutostart,
    Dashboard,
    DashboardBrowser,
    BackupAll,
    Checkpoint,
    TogglePause,
    Scan,
    Conflicts,
    NewGames,
    Quit,
}

const ICON_PNG: &[u8] = include_bytes!("../../../app/src-tauri/icons/tray.png");

/// The tray icon as RGBA pixels.
pub fn icon_rgba() -> Option<(u32, u32, Vec<u8>)> {
    let img = image::load_from_memory_with_format(ICON_PNG, image::ImageFormat::Png).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    Some((w, h, img.into_raw()))
}

pub fn status_line(s: &TraySummary) -> String {
    if s.line.is_empty() { "Bonfire".into() } else { s.line.clone() }
}

#[cfg(target_os = "linux")]
mod imp {
    use ksni::menu::{CheckmarkItem, StandardItem};
    use ksni::{MenuItem, TrayMethods};

    use super::*;

    struct BonfireTray {
        tx: UnboundedSender<Action>,
        summary: TraySummary,
        icon: Vec<ksni::Icon>,
    }

    impl BonfireTray {
        fn item(&self, label: impl Into<String>, action: Action) -> MenuItem<Self> {
            StandardItem {
                label: label.into(),
                activate: Box::new(move |t: &mut Self| {
                    let _ = t.tx.send(action);
                }),
                ..Default::default()
            }
            .into()
        }
    }

    impl ksni::Tray for BonfireTray {
        fn id(&self) -> String {
            "bonfire".into()
        }
        fn title(&self) -> String {
            "Bonfire".into()
        }
        fn icon_name(&self) -> String {
            String::new()
        }
        fn icon_pixmap(&self) -> Vec<ksni::Icon> {
            self.icon.clone()
        }
        fn status(&self) -> ksni::Status {
            if self.summary.conflicts > 0 { ksni::Status::NeedsAttention } else { ksni::Status::Active }
        }
        fn tool_tip(&self) -> ksni::ToolTip {
            ksni::ToolTip { title: "Bonfire".into(), description: status_line(&self.summary), ..Default::default() }
        }
        fn activate(&mut self, x: i32, y: i32) {
            let _ = self.tx.send(Action::PanelAt(x, y));
        }
        fn menu(&self) -> Vec<MenuItem<Self>> {
            let s = &self.summary;
            let mut m: Vec<MenuItem<Self>> = vec![
                StandardItem { label: status_line(s), enabled: false, ..Default::default() }.into(),
                MenuItem::Separator,
                self.item("Open quick panel", Action::Panel),
                self.item("Open dashboard", Action::Dashboard),
                self.item("Open dashboard in the browser", Action::DashboardBrowser),
                MenuItem::Separator,
            ];
            if let [one] = s.running.as_slice() {
                m.push(self.item(format!("Checkpoint {one} now"), Action::Checkpoint));
            }
            m.push(self.item("Back up all now", Action::BackupAll));
            m.push(
                CheckmarkItem {
                    label: "Pause automatic backups".into(),
                    checked: s.paused,
                    activate: Box::new(|t: &mut Self| {
                        let _ = t.tx.send(Action::TogglePause);
                    }),
                    ..Default::default()
                }
                .into(),
            );
            m.push(self.item("Scan for games", Action::Scan));
            m.push(
                CheckmarkItem {
                    label: "Start with the system".into(),
                    checked: s.autostart,
                    activate: Box::new(|t: &mut Self| {
                        let _ = t.tx.send(Action::ToggleAutostart);
                    }),
                    ..Default::default()
                }
                .into(),
            );
            if s.conflicts + s.remote_newer > 0 {
                m.push(MenuItem::Separator);
                m.push(self.item(
                    match (s.conflicts, s.remote_newer) {
                        (0, n) => format!("{n} newer save(s) on other devices…"),
                        (c, 0) => format!("Resolve {c} conflict(s)…"),
                        (c, n) => format!("Resolve {c} conflict(s), {n} newer save(s)…"),
                    },
                    Action::Conflicts,
                ));
            }
            if s.new_games > 0 {
                m.push(self.item(format!("{} new game(s) found…", s.new_games), Action::NewGames));
            }
            m.push(MenuItem::Separator);
            m.push(self.item("Quit Bonfire", Action::Quit));
            m
        }
    }

    pub struct Tray {
        handle: Option<ksni::Handle<BonfireTray>>,
        rt: tokio::runtime::Handle,
    }

    impl Tray {
        pub fn start(rt: &tokio::runtime::Handle, tx: UnboundedSender<Action>) -> Tray {
            let icon = icon_rgba()
                .map(|(w, h, rgba)| {
                    // ksni wants ARGB32 in network byte order.
                    let data = rgba.as_chunks::<4>().0.iter().flat_map(|p| [p[3], p[0], p[1], p[2]]).collect();
                    vec![ksni::Icon { width: w as i32, height: h as i32, data }]
                })
                .unwrap_or_default();
            let tray = BonfireTray { tx, summary: TraySummary::default(), icon };
            let handle = match rt.block_on(tray.spawn()) {
                Ok(h) => Some(h),
                Err(e) => {
                    tracing::warn!("no system tray available ({e}); use the quick panel window instead");
                    None
                }
            };
            Tray { handle, rt: rt.clone() }
        }

        pub fn available(&self) -> bool {
            self.handle.is_some()
        }

        pub fn update(&self, s: TraySummary) {
            if let Some(h) = self.handle.clone() {
                self.rt.spawn(async move {
                    h.update(move |t| t.summary = s).await;
                });
            }
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod imp {
    use std::cell::RefCell;

    use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

    use super::*;

    struct Native {
        icon: TrayIcon,
        status: MenuItem,
        checkpoint: MenuItem,
        pause: CheckMenuItem,
        autostart: CheckMenuItem,
        conflicts: MenuItem,
        new_games: MenuItem,
    }

    // tray-icon objects live on the main thread (where iced runs its event loop).
    thread_local! {
        static NATIVE: RefCell<Option<Native>> = const { RefCell::new(None) };
    }

    pub struct Tray;

    fn id(a: Action) -> &'static str {
        match a {
            Action::Panel => "panel",
            Action::PanelAt(..) => "panel-at",
            Action::ToggleAutostart => "autostart",
            Action::Dashboard => "dashboard",
            Action::DashboardBrowser => "browser",
            Action::BackupAll => "backup",
            Action::Checkpoint => "checkpoint",
            Action::TogglePause => "pause",
            Action::Scan => "scan",
            Action::Conflicts => "conflicts",
            Action::NewGames => "new",
            Action::Quit => "quit",
        }
    }

    fn from_id(s: &str) -> Option<Action> {
        [
            Action::Panel,
            Action::Dashboard,
            Action::DashboardBrowser,
            Action::BackupAll,
            Action::Checkpoint,
            Action::TogglePause,
            Action::ToggleAutostart,
            Action::Scan,
            Action::Conflicts,
            Action::NewGames,
            Action::Quit,
        ]
        .into_iter()
        .find(|a| id(*a) == s)
    }

    impl Tray {
        /// Must run on the main thread.
        pub fn start(_rt: &tokio::runtime::Handle, tx: UnboundedSender<Action>) -> Tray {
            let item = |a: Action, label: &str| MenuItem::with_id(id(a), label, true, None);
            let status = MenuItem::new("Bonfire", false, None);
            let checkpoint = item(Action::Checkpoint, "Checkpoint the running game");
            let pause = CheckMenuItem::with_id(id(Action::TogglePause), "Pause automatic backups", true, false, None);
            let autostart =
                CheckMenuItem::with_id(id(Action::ToggleAutostart), "Start with the system", true, false, None);
            let conflicts = item(Action::Conflicts, "Resolve sync issues…");
            let new_games = item(Action::NewGames, "New games found…");
            let menu = Menu::new();
            let sep = PredefinedMenuItem::separator();
            let _ = menu.append_items(&[
                &status,
                &sep,
                &item(Action::Panel, "Open quick panel"),
                &item(Action::Dashboard, "Open dashboard"),
                &item(Action::DashboardBrowser, "Open dashboard in the browser"),
                &PredefinedMenuItem::separator(),
                &checkpoint,
                &item(Action::BackupAll, "Back up all now"),
                &pause,
                &item(Action::Scan, "Scan for games"),
                &autostart,
                &conflicts,
                &new_games,
                &PredefinedMenuItem::separator(),
                &item(Action::Quit, "Quit Bonfire"),
            ]);
            let tx2 = tx.clone();
            MenuEvent::set_event_handler(Some(move |e: MenuEvent| {
                if let Some(a) = from_id(e.id.0.as_str()) {
                    let _ = tx2.send(a);
                }
            }));
            TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
                if let TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    position,
                    ..
                } = e
                {
                    let _ = tx.send(Action::PanelAt(position.x as i32, position.y as i32));
                }
            }));
            let mut b =
                TrayIconBuilder::new().with_menu(Box::new(menu)).with_tooltip("Bonfire").with_menu_on_left_click(false);
            if let Some((w, h, rgba)) = icon_rgba()
                && let Ok(i) = tray_icon::Icon::from_rgba(rgba, w, h)
            {
                b = b.with_icon(i);
            }
            match b.build() {
                Ok(icon) => {
                    checkpoint.set_enabled(false);
                    conflicts.set_enabled(false);
                    new_games.set_enabled(false);
                    NATIVE.with(|n| {
                        *n.borrow_mut() =
                            Some(Native { icon, status, checkpoint, pause, autostart, conflicts, new_games })
                    });
                }
                Err(e) => tracing::warn!("no system tray available ({e})"),
            }
            Tray
        }

        pub fn available(&self) -> bool {
            NATIVE.with(|n| n.borrow().is_some())
        }

        pub fn update(&self, s: TraySummary) {
            NATIVE.with(|n| {
                let n = n.borrow();
                let Some(n) = n.as_ref() else { return };
                let line = status_line(&s);
                n.status.set_text(&line);
                let _ = n.icon.set_tooltip(Some(format!("Bonfire — {line}")));
                n.pause.set_checked(s.paused);
                n.autostart.set_checked(s.autostart);
                match s.running.as_slice() {
                    [one] => {
                        n.checkpoint.set_text(format!("Checkpoint {one} now"));
                        n.checkpoint.set_enabled(true);
                    }
                    _ => {
                        n.checkpoint.set_text("Checkpoint the running game");
                        n.checkpoint.set_enabled(false);
                    }
                }
                let issues = s.conflicts + s.remote_newer;
                n.conflicts.set_text(if issues > 0 {
                    format!("Resolve {issues} sync issue(s)…")
                } else {
                    "No sync issues".into()
                });
                n.conflicts.set_enabled(issues > 0);
                n.new_games.set_text(if s.new_games > 0 {
                    format!("{} new game(s) found…", s.new_games)
                } else {
                    "No new games".into()
                });
                n.new_games.set_enabled(s.new_games > 0);
            });
        }
    }
}

pub use imp::Tray;
