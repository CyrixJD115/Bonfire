//! The iced app: a daemon (no window needed) with the tray as its face, and three small
//! windows — the quick panel, sync issues (conflicts / newer saves elsewhere) and new games.
//! Everything shown comes from the engine's API; live changes arrive over its WebSocket.

use std::collections::{BTreeMap, HashSet};
use std::time::Duration;

use iced::widget::{Space, button, checkbox, column, container, progress_bar, row, rule, scrollable, text};
use iced::{Alignment, Element, Font, Length, Subscription, Task, Theme, window};

use crate::api::{Api, Event, Issue, Live, Reminder, Snapshot, TraySummary};
use crate::theme;
use crate::tray::{Action, Tray};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Win {
    Panel,
    Sync,
    NewGames,
}

#[derive(Debug, Clone)]
pub enum Message {
    Tray(Action),
    Live(Live),
    Loaded(Result<Snapshot, String>),
    Refresh,
    Tick,
    Closed(window::Id),
    Opened,
    Done(Result<String, String>),
    BackupGame(i64),
    Checkpoint(Option<i64>),
    Resolve(i64, &'static str),
    Snooze(i64),
    ToggleNew(i64, bool),
    AnswerNew(bool),
    ClearToast,
    /// `BONFIRE_DESK_SCREENSHOT`: a picture of a window, then quit (docs, checks).
    Shot(window::Screenshot),
}

pub struct Desk {
    api: Api,
    hosted: bool,
    tray: Tray,
    tx: tokio::sync::mpsc::UnboundedSender<Action>,
    snap: Snapshot,
    loaded: bool,
    online: bool,
    windows: BTreeMap<window::Id, Win>,
    toast: Option<(String, bool)>,
    refresh_queued: bool,
    new_choice: BTreeMap<i64, bool>,
    /// Notified this session (reminders, sync issues, new games).
    notified: HashSet<String>,
    ticks: u64,
}

/// What `main` hands over.
pub struct Boot {
    pub api: Api,
    pub hosted: bool,
    pub open_panel: bool,
    pub tx: tokio::sync::mpsc::UnboundedSender<Action>,
    pub tray: Option<Tray>,
    pub rt: tokio::runtime::Handle,
}

impl Desk {
    pub fn new(boot: Boot) -> (Desk, Task<Message>) {
        // Windows/macOS: the tray is made here, on the main thread, inside the event loop.
        let tray = boot.tray.unwrap_or_else(|| Tray::start(&boot.rt, boot.tx.clone()));
        let open_panel = boot.open_panel || !tray.available();
        let mut d = Desk {
            api: boot.api,
            hosted: boot.hosted,
            tray,
            tx: boot.tx,
            snap: Snapshot::default(),
            loaded: false,
            online: true,
            windows: BTreeMap::new(),
            toast: None,
            refresh_queued: false,
            new_choice: BTreeMap::new(),
            notified: HashSet::new(),
            ticks: 0,
        };
        let mut tasks = vec![d.refresh()];
        if open_panel {
            tasks.push(d.open(Win::Panel));
        }
        (d, Task::batch(tasks))
    }

    pub fn title(&self, id: window::Id) -> String {
        match self.windows.get(&id) {
            Some(Win::Sync) => "Bonfire — your other devices".into(),
            Some(Win::NewGames) => "Bonfire — new games".into(),
            _ => "Bonfire".into(),
        }
    }

    pub fn theme(&self, _id: window::Id) -> Theme {
        theme::theme()
    }

    pub fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            Subscription::run_with(self.api.base.clone(), |base| Api::new(base).live()).map(Message::Live),
            Subscription::run(crate::tray_actions).map(Message::Tray),
            iced::time::every(Duration::from_secs(60)).map(|_| Message::Tick),
            window::close_events().map(Message::Closed),
        ])
    }

    fn refresh(&mut self) -> Task<Message> {
        let api = self.api.clone();
        Task::perform(async move { api.snapshot().await }, Message::Loaded)
    }

    /// Refresh soon (several live messages in a row become one fetch).
    fn refresh_soon(&mut self) -> Task<Message> {
        if self.refresh_queued {
            return Task::none();
        }
        self.refresh_queued = true;
        Task::perform(tokio::time::sleep(Duration::from_millis(700)), |_| Message::Refresh)
    }

    fn open(&mut self, w: Win) -> Task<Message> {
        if let Some((id, _)) = self.windows.iter().find(|(_, k)| **k == w) {
            return window::gain_focus(*id);
        }
        let size = match w {
            Win::Panel => iced::Size::new(430.0, 660.0),
            Win::Sync => iced::Size::new(560.0, 560.0),
            Win::NewGames => iced::Size::new(470.0, 540.0),
        };
        let (id, task) = window::open(window::Settings {
            size,
            min_size: Some(iced::Size::new(380.0, 360.0)),
            position: if w == Win::Panel { window::Position::Centered } else { window::Position::default() },
            exit_on_close_request: true,
            platform_specific: platform(),
            ..window::Settings::default()
        });
        self.windows.insert(id, w);
        if w == Win::NewGames {
            self.new_choice = self.snap.new_games.iter().map(|g| (g.id, true)).collect();
        }
        task.map(|_| Message::Opened)
    }

    fn act<F, Fut>(&self, f: F, ok: &'static str) -> Task<Message>
    where
        F: FnOnce(Api) -> Fut,
        Fut: std::future::Future<Output = Result<serde_json::Value, String>> + Send + 'static,
    {
        let fut = f(self.api.clone());
        Task::perform(async move { fut.await.map(|_| ok.to_string()) }, Message::Done)
    }

    fn notify(&self, title: &str, body: &str, button: Option<(&str, Action)>) {
        crate::notify::show(title, body, button, &self.tx);
    }

    fn summary(&self) -> TraySummary {
        let s = &self.snap.status;
        let title = |id: &i64| self.snap.games.iter().find(|g| g.id == *id).map(|g| g.title.clone());
        let running: Vec<String> = s.running_games.iter().filter_map(title).collect();
        let attention = self.snap.reminders.iter().filter(|r| r.kind != "conflict" && r.kind != "remote_newer").count();
        let line = if !self.online {
            "Reconnecting…".to_string()
        } else if s.scanning {
            "Scanning for games…".into()
        } else if let Some((done, total)) = s.moving {
            format!("Moving backups {done}/{total}…")
        } else if !s.restoring.is_empty() {
            "Restoring saves…".into()
        } else if !s.backing_up.is_empty() {
            format!("Backing up {} game(s)…", s.backing_up.len())
        } else if s.paused {
            "Automatic backups paused".into()
        } else if let [one] = running.as_slice() {
            format!("Playing {one} — backs up when you quit")
        } else if s.conflicts > 0 {
            format!("{} sync conflict(s) need you", s.conflicts)
        } else if attention > 0 {
            format!("{attention} game(s) need attention")
        } else {
            format!("All saves protected · watching {}", s.watching)
        };
        TraySummary {
            line,
            paused: s.paused,
            running,
            attention,
            conflicts: s.conflicts,
            remote_newer: s.remote_newer,
            new_games: self.snap.new_games.len(),
        }
    }

    pub fn update(&mut self, msg: Message) -> Task<Message> {
        match msg {
            Message::Tray(a) => return self.on_action(a),
            Message::Refresh => {
                self.refresh_queued = false;
                return self.refresh();
            }
            Message::Loaded(Ok(s)) => {
                let first = !self.loaded;
                self.loaded = true;
                self.online = true;
                let task = self.after_load(&s, first);
                self.snap = s;
                self.tray.update(self.summary());
                if first && std::env::var_os("BONFIRE_DESK_SCREENSHOT").is_some() {
                    let want = match std::env::var("BONFIRE_DESK_WINDOW").as_deref() {
                        Ok("sync") => Win::Sync,
                        Ok("new") => Win::NewGames,
                        _ => Win::Panel,
                    };
                    let open = self.open(want);
                    let id = self.windows.iter().find(|(_, w)| **w == want).map(|(id, _)| *id);
                    let shot = match id {
                        Some(id) => Task::perform(tokio::time::sleep(Duration::from_millis(1500)), |_| ())
                            .then(move |_| window::screenshot(id))
                            .map(Message::Shot),
                        None => Task::none(),
                    };
                    return Task::batch([task, open, shot]);
                }
                return task;
            }
            Message::Loaded(Err(e)) => {
                tracing::debug!("refresh failed: {e}");
                self.online = false;
                self.tray.update(self.summary());
            }
            Message::Live(l) => return self.on_live(l),
            Message::Tick => {
                self.ticks += 1;
                // Reminders and the other devices: every 15 minutes.
                if self.ticks.is_multiple_of(15) {
                    let check = self.act(|api| async move { api.sync_check().await }, "");
                    return Task::batch([check, self.refresh()]);
                }
            }
            Message::Closed(id) => {
                self.windows.remove(&id);
                if self.windows.is_empty() && !self.tray.available() {
                    // No tray to come back through: closing the last window quits.
                    return iced::exit();
                }
            }
            Message::Opened => {}
            Message::Done(r) => {
                match r {
                    Ok(m) if m.is_empty() => {}
                    Ok(m) => self.toast = Some((m, false)),
                    Err(e) => self.toast = Some((e, true)),
                }
                let clear = Task::perform(tokio::time::sleep(Duration::from_secs(5)), |_| Message::ClearToast);
                return Task::batch([self.refresh_soon(), clear]);
            }
            Message::ClearToast => self.toast = None,
            Message::Shot(s) => {
                if let Some(path) = std::env::var_os("BONFIRE_DESK_SCREENSHOT")
                    && let Some(img) = image::RgbaImage::from_raw(s.size.width, s.size.height, s.rgba.to_vec())
                    && let Err(e) = img.save_with_format(&path, image::ImageFormat::Png)
                {
                    eprintln!("screenshot: {e}");
                }
                return iced::exit();
            }
            Message::BackupGame(id) => {
                return self.act(move |api| async move { api.backup_game(id).await }, "Backup started");
            }
            Message::Checkpoint(id) => {
                return self.act(move |api| async move { api.checkpoint(id, "").await }, "Checkpoint saved (pinned)");
            }
            Message::Resolve(id, how) => {
                let ok = match how {
                    "use_remote" => "The other device's save is restored here",
                    "keep_both" => "Kept this save; the other one is kept as a pinned backup",
                    _ => "Kept this device's save",
                };
                return self.act(move |api| async move { api.resolve(id, how).await }, ok);
            }
            Message::Snooze(id) => {
                return self.act(move |api| async move { api.snooze(id, 24).await }, "Snoozed for a day");
            }
            Message::ToggleNew(id, on) => {
                self.new_choice.insert(id, on);
            }
            Message::AnswerNew(apply) => {
                let (track, ignore): (Vec<_>, Vec<_>) = if apply {
                    let t = self.new_choice.iter().filter(|(_, v)| **v).map(|(k, _)| *k).collect();
                    let i = self.new_choice.iter().filter(|(_, v)| !**v).map(|(k, _)| *k).collect();
                    (t, i)
                } else {
                    (Vec::new(), Vec::new())
                };
                let close = self.windows.iter().find(|(_, w)| **w == Win::NewGames).map(|(id, _)| *id);
                let done = self.act(move |api| async move { api.answer_new_games(track, ignore).await }, "Saved");
                return Task::batch([done, close.map_or_else(Task::none, window::close)]);
            }
        }
        Task::none()
    }

    fn on_action(&mut self, a: Action) -> Task<Message> {
        match a {
            Action::Panel => self.open(Win::Panel),
            Action::Conflicts => self.open(Win::Sync),
            Action::NewGames => self.open(Win::NewGames),
            Action::Dashboard | Action::DashboardBrowser => {
                let app = a == Action::Dashboard && self.snap.desktop.dashboard != "browser";
                let r = crate::dashboard::open(&self.api.base, app).map(|w| {
                    if w == "app" {
                        "Opening the dashboard…".to_string()
                    } else {
                        "Opened the dashboard in your browser".into()
                    }
                });
                Task::done(Message::Done(r))
            }
            Action::BackupAll => self.act(|api| async move { api.backup_all().await }, "Backing up all games…"),
            Action::Scan => self.act(|api| async move { api.scan().await }, "Scanning for games…"),
            Action::TogglePause => {
                let p = !self.snap.status.paused;
                self.act(
                    move |api| async move { api.pause(p).await },
                    if p { "Automatic backups paused" } else { "Automatic backups resumed" },
                )
            }
            Action::Checkpoint => Task::done(Message::Checkpoint(None)),
            Action::Quit => iced::exit(),
        }
    }

    fn on_live(&mut self, l: Live) -> Task<Message> {
        let d = self.snap.desktop.clone();
        match l {
            Live::Connected => {
                self.online = true;
                return self.refresh();
            }
            Live::Disconnected => {
                self.online = false;
                self.tray.update(self.summary());
                // The host went away: take over hosting so backups keep running.
                if !self.hosted {
                    let api = self.api.clone();
                    return Task::perform(crate::takeover(api), Message::Done);
                }
            }
            Live::Status(s) => {
                self.snap.status = s;
                self.tray.update(self.summary());
            }
            Live::Event(ev) => {
                self.on_event(&ev, &d);
                self.snap.events.insert(0, ev);
                self.snap.events.truncate(30);
                return self.refresh_soon();
            }
            Live::Game(_) | Live::Library => return self.refresh_soon(),
            Live::Sync(..) => return self.refresh_soon(),
            Live::NewGames(ids) => {
                if d.notify_new_games {
                    self.notify(
                        "Bonfire found new games",
                        &format!("{} new game(s) with saves. Choose which ones to back up.", ids.len()),
                        Some(("Review", Action::NewGames)),
                    );
                }
                return self.refresh_soon();
            }
        }
        Task::none()
    }

    fn on_event(&mut self, ev: &Event, d: &crate::api::Desktop) {
        if ev.level == "error" && d.notify_errors {
            self.notify("Bonfire: something failed", &ev.message, Some(("Open", Action::Panel)));
        } else if ev.kind == "backup" && ev.level == "success" && d.notify_backups {
            self.notify("Bonfire", &ev.message, None);
        } else if ev.kind == "play" && d.notify_game_start && ev.message.contains("started") {
            self.notify("Bonfire is watching", &ev.message, None);
        } else if ev.kind == "restore" && ev.level == "success" {
            self.notify("Saves restored", &ev.message, None);
        }
    }

    /// After a refresh: notify about what is new since the last look.
    fn after_load(&mut self, s: &Snapshot, first: bool) -> Task<Message> {
        let d = &s.desktop;
        for i in &s.issues {
            let key = format!(
                "sync:{}:{}:{}",
                i.game_id,
                i.state,
                i.remote.as_ref().map(|r| r.created_at.as_str()).unwrap_or("")
            );
            if self.notified.insert(key) && d.notify_conflicts {
                let from = i.remote.as_ref().map_or("another device", |r| r.device_name.as_str());
                if i.state == "conflict" {
                    self.notify(
                        &format!("Conflict: {}", i.title),
                        &format!("It changed here and on {from}. Choose which save to keep."),
                        Some(("Resolve", Action::Conflicts)),
                    );
                } else {
                    self.notify(
                        &format!("Newer save of {}", i.title),
                        &format!("{from} has a newer save."),
                        Some(("Review", Action::Conflicts)),
                    );
                }
            }
        }
        let fresh: Vec<&Reminder> =
            s.reminders.iter().filter(|r| r.kind != "conflict" && r.kind != "remote_newer").collect();
        let mut new_reminders = Vec::new();
        for r in fresh {
            if self.notified.insert(format!("rem:{}:{}", r.game_id, r.kind)) {
                new_reminders.push(r.message.clone());
            }
        }
        // The first look at startup is summarized in one notification.
        if d.notify_reminders && !new_reminders.is_empty() {
            let body = if new_reminders.len() == 1 {
                new_reminders[0].clone()
            } else {
                format!(
                    "{} games need attention: {}",
                    new_reminders.len(),
                    new_reminders.iter().take(2).cloned().collect::<Vec<_>>().join("; ")
                )
            };
            self.notify(if first { "Bonfire reminder" } else { "Bonfire" }, &body, Some(("Open", Action::Panel)));
        }
        if !s.new_games.is_empty()
            && self.notified.insert(format!("new:{}", s.new_games.len()))
            && first
            && d.notify_new_games
        {
            self.notify(
                "Bonfire found new games",
                &format!("{} game(s) are waiting for you to choose.", s.new_games.len()),
                Some(("Review", Action::NewGames)),
            );
        }
        Task::none()
    }

    // ---- views -------------------------------------------------------------------------

    pub fn view(&self, id: window::Id) -> Element<'_, Message> {
        let body = match self.windows.get(&id) {
            Some(Win::Sync) => self.view_sync(),
            Some(Win::NewGames) => self.view_new_games(),
            _ => self.view_panel(),
        };
        let mut col = column![body].spacing(10);
        if let Some((t, bad)) = &self.toast {
            col = col.push(
                container(text(t.clone()).size(13))
                    .padding([8, 12])
                    .width(Length::Fill)
                    .style(theme::banner(if *bad { theme::RED } else { theme::GREEN })),
            );
        }
        container(col)
            .padding(16)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(|_t| container::Style {
                background: Some(iced::Background::Color(theme::BG)),
                text_color: Some(theme::TEXT),
                ..container::Style::default()
            })
            .into()
    }

    fn view_panel(&self) -> Element<'_, Message> {
        let s = &self.snap.status;
        let sum = self.summary();
        let tint = if !self.online || s.conflicts > 0 {
            theme::RED
        } else if s.paused || sum.attention > 0 {
            theme::AMBER
        } else {
            theme::GREEN
        };
        let header = row![
            column![
                text("Bonfire")
                    .size(22)
                    .font(Font { weight: iced::font::Weight::Bold, ..Font::DEFAULT })
                    .color(theme::EMBER),
                text(format!(
                    "{}{}{}",
                    self.snap.device_name,
                    if self.snap.hub_url.is_empty() { String::new() } else { " · synced with a hub".into() },
                    if self.hosted { "" } else { " · connected" }
                ))
                .size(12)
                .color(theme::MUTED),
            ]
            .spacing(2),
            Space::new().width(Length::Fill),
            container(text(if self.online { "●" } else { "○" }).size(12)).padding([4, 8]).style(theme::pill(tint)),
        ]
        .align_y(Alignment::Center);

        let mut col = column![
            header,
            container(text(sum.line.clone()).size(14)).padding([10, 12]).width(Length::Fill).style(theme::card)
        ]
        .spacing(12);

        if let Some((done, total)) = s.moving {
            col = col.push(
                column![
                    text(format!("Moving backups to the new folder: {done} of {total}")).size(13),
                    progress_bar(0.0..=total.max(1) as f32, done as f32).girth(6)
                ]
                .spacing(6),
            );
        }
        if s.conflicts + s.remote_newer > 0 {
            let msg = match (s.conflicts, s.remote_newer) {
                (0, n) => format!("{n} game(s) have a newer save on another device"),
                (c, 0) => format!("{c} game(s) changed here and on another device"),
                (c, n) => format!("{c} conflict(s) and {n} newer save(s) on your other devices"),
            };
            col = col.push(self.banner_row(
                msg,
                "Review",
                Action::Conflicts,
                if s.conflicts > 0 { theme::RED } else { theme::BLUE },
            ));
        }
        if !self.snap.new_games.is_empty() {
            col = col.push(self.banner_row(
                format!("{} new game(s) found — choose which to back up", self.snap.new_games.len()),
                "Choose",
                Action::NewGames,
                theme::AMBER,
            ));
        }

        // Protection at a glance.
        let visible: Vec<&crate::api::Game> =
            self.snap.games.iter().filter(|g| !g.hidden && (g.installed || g.custom) && g.tracked).collect();
        let count = |st: &str| visible.iter().filter(|g| g.status == st).count();
        let stat = |n: usize, label: &'static str, c: iced::Color| {
            container(
                column![text(n.to_string()).size(22).color(c), text(label).size(11).color(theme::MUTED)]
                    .spacing(2)
                    .align_x(Alignment::Center),
            )
            .padding([8, 4])
            .width(Length::Fill)
            .style(theme::card)
        };
        col = col.push(
            row![
                stat(count("protected"), "protected", theme::GREEN),
                stat(count("changed"), "changed", theme::AMBER),
                stat(count("unprotected"), "unprotected", theme::RED)
            ]
            .spacing(8),
        );

        // Now playing.
        for gid in &s.running_games {
            let Some(g) = self.snap.games.iter().find(|g| g.id == *gid) else { continue };
            col = col.push(
                container(
                    row![
                        column![
                            text(format!("Playing {}", g.title)).size(14),
                            text("Backs up when you quit").size(12).color(theme::MUTED)
                        ]
                        .spacing(2),
                        Space::new().width(Length::Fill),
                        button(text("Checkpoint").size(13))
                            .style(theme::primary)
                            .padding([6, 12])
                            .on_press(Message::Checkpoint(Some(g.id))),
                    ]
                    .align_y(Alignment::Center),
                )
                .padding(12)
                .style(theme::banner(theme::EMBER)),
            );
        }

        // Needs attention.
        let reminders: Vec<&Reminder> =
            self.snap.reminders.iter().filter(|r| r.kind != "conflict" && r.kind != "remote_newer").collect();
        if !reminders.is_empty() {
            let mut list = column![text("Needs attention").size(13).color(theme::MUTED)].spacing(6);
            for r in reminders.iter().take(6) {
                list = list.push(
                    container(
                        row![
                            text(r.message.clone()).size(13).width(Length::Fill),
                            button(text("Back up").size(12))
                                .style(theme::secondary)
                                .padding([4, 10])
                                .on_press(Message::BackupGame(r.game_id)),
                            button(text("Later").size(12))
                                .style(theme::ghost)
                                .padding([4, 8])
                                .on_press(Message::Snooze(r.game_id)),
                        ]
                        .spacing(6)
                        .align_y(Alignment::Center),
                    )
                    .padding([8, 10])
                    .style(theme::card),
                );
            }
            col = col.push(list);
        }

        // Recent activity.
        let mut act = column![text("Recent activity").size(13).color(theme::MUTED)].spacing(4);
        for e in self.snap.events.iter().take(8) {
            let c = match e.level.as_str() {
                "error" => theme::RED,
                "warning" => theme::AMBER,
                "success" => theme::GREEN,
                _ => theme::BLUE,
            };
            act = act.push(
                row![
                    text("●").size(10).color(c),
                    text(e.message.clone()).size(12).width(Length::Fill),
                    text(ago(&e.ts)).size(11).color(theme::MUTED)
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }
        col = col.push(act);

        let actions = row![
            button(text("Back up all").size(13))
                .style(theme::primary)
                .padding([8, 12])
                .on_press(Message::Tray(Action::BackupAll)),
            button(text(if s.paused { "Resume" } else { "Pause" }).size(13))
                .style(theme::secondary)
                .padding([8, 12])
                .on_press(Message::Tray(Action::TogglePause)),
            button(text("Scan").size(13))
                .style(theme::secondary)
                .padding([8, 12])
                .on_press(Message::Tray(Action::Scan)),
            Space::new().width(Length::Fill),
            button(text("Dashboard ↗").size(13))
                .style(theme::ghost)
                .padding([8, 10])
                .on_press(Message::Tray(Action::Dashboard)),
        ]
        .spacing(6)
        .align_y(Alignment::Center);

        column![
            scrollable(col.padding(iced::Padding { right: 10.0, ..Default::default() })).height(Length::Fill),
            rule::horizontal(1),
            actions
        ]
        .spacing(10)
        .into()
    }

    fn banner_row(&self, msg: String, label: &'static str, a: Action, tint: iced::Color) -> Element<'_, Message> {
        container(
            row![
                text(msg).size(13).width(Length::Fill),
                button(text(label).size(12)).style(theme::secondary).padding([5, 12]).on_press(Message::Tray(a)),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        )
        .padding([10, 12])
        .style(theme::banner(tint))
        .into()
    }

    fn view_sync(&self) -> Element<'_, Message> {
        let mut col = column![
            text("Your other devices").size(20).color(theme::EMBER),
            text("Saves of the same game from your other devices. Bonfire always takes a safety backup before replacing saves here.")
                .size(12)
                .color(theme::MUTED),
        ]
        .spacing(10);
        if !self.snap.sync_active {
            col = col.push(
                text("Sync is off: pair this computer with a hub (or make it the hub) in the dashboard.").size(13),
            );
        }
        if self.snap.issues.is_empty() {
            col = col.push(
                container(text("Everything is in step with your other devices.").size(14))
                    .padding(14)
                    .width(Length::Fill)
                    .style(theme::card),
            );
        }
        for i in &self.snap.issues {
            col = col.push(issue_card(i));
        }
        scrollable(col.padding(iced::Padding { right: 10.0, ..Default::default() })).height(Length::Fill).into()
    }

    fn view_new_games(&self) -> Element<'_, Message> {
        let mut list = column![].spacing(6);
        for g in &self.snap.new_games {
            let on = self.new_choice.get(&g.id).copied().unwrap_or(true);
            list = list.push(
                container(
                    row![
                        checkbox(on).on_toggle(move |v| Message::ToggleNew(g.id, v)),
                        column![
                            text(g.title.clone()).size(14),
                            text(format!(
                                "{} · {}",
                                launcher_label(&g.launcher),
                                bonfire_core::util::human_bytes(g.save_bytes.max(0) as u64)
                            ))
                            .size(12)
                            .color(theme::MUTED),
                        ]
                        .spacing(2),
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                )
                .padding([8, 10])
                .width(Length::Fill)
                .style(theme::card),
            );
        }
        column![
            text("New games found").size(20).color(theme::EMBER),
            text("Checked games are backed up automatically (when they exit, when saves change, on schedule).")
                .size(12)
                .color(theme::MUTED),
            scrollable(list).height(Length::Fill),
            row![
                Space::new().width(Length::Fill),
                button(text("Not now").size(13))
                    .style(theme::ghost)
                    .padding([8, 12])
                    .on_press(Message::AnswerNew(false)),
                button(text("Save choices").size(13))
                    .style(theme::primary)
                    .padding([8, 14])
                    .on_press(Message::AnswerNew(true)),
            ]
            .spacing(8),
        ]
        .spacing(10)
        .into()
    }
}

fn issue_card(i: &Issue) -> Element<'_, Message> {
    let conflict = i.state == "conflict";
    let from = i.remote.as_ref().map_or("another device".to_string(), |r| r.device_name.clone());
    let side = |label: String, at: Option<&str>, files: i64, size: i64, extra: &str| {
        column![
            text(label).size(12).color(theme::MUTED),
            text(at.map_or("no backup".to_string(), ago)).size(14),
            text(format!(
                "{files} file{} · {}{extra}",
                if files == 1 { "" } else { "s" },
                bonfire_core::util::human_bytes(size.max(0) as u64)
            ))
            .size(12)
            .color(theme::MUTED),
        ]
        .spacing(2)
        .width(Length::Fill)
    };
    let here = i.local.as_ref();
    let there = i.remote.as_ref();
    let mut buttons = row![].spacing(6);
    if i.running {
        buttons = buttons.push(text("Quit the game to settle this.").size(12).color(theme::AMBER));
    } else if conflict {
        buttons = buttons
            .push(
                button(text("Keep this device's").size(12))
                    .style(theme::secondary)
                    .padding([6, 10])
                    .on_press(Message::Resolve(i.game_id, "keep_local")),
            )
            .push(
                button(text(format!("Use {from}'s")).size(12))
                    .style(theme::danger)
                    .padding([6, 10])
                    .on_press(Message::Resolve(i.game_id, "use_remote")),
            )
            .push(
                button(text("Keep both").size(12))
                    .style(theme::primary)
                    .padding([6, 10])
                    .on_press(Message::Resolve(i.game_id, "keep_both")),
            );
    } else {
        buttons = buttons
            .push(
                button(text(format!("Use {from}'s save")).size(12))
                    .style(theme::primary)
                    .padding([6, 10])
                    .on_press(Message::Resolve(i.game_id, "use_remote")),
            )
            .push(
                button(text("Keep mine").size(12))
                    .style(theme::ghost)
                    .padding([6, 10])
                    .on_press(Message::Resolve(i.game_id, "keep_local")),
            );
    }
    container(
        column![
            row![
                text(i.title.clone()).size(16).width(Length::Fill),
                container(text(if conflict { "CONFLICT" } else { "NEWER ELSEWHERE" }).size(11))
                    .padding([3, 8])
                    .style(theme::pill(if conflict { theme::RED } else { theme::BLUE })),
            ]
            .align_y(Alignment::Center),
            row![
                side(
                    "This device".into(),
                    here.map(|h| h.created_at.as_str()),
                    here.map_or(0, |h| h.file_count),
                    here.map_or(0, |h| h.size),
                    if i.local_changed { " · changed since" } else { "" }
                ),
                side(
                    from.clone(),
                    there.map(|r| r.created_at.as_str()),
                    there.map_or(0, |r| r.file_count),
                    there.map_or(0, |r| r.size),
                    ""
                ),
            ]
            .spacing(12),
            buttons,
        ]
        .spacing(10),
    )
    .padding(14)
    .width(Length::Fill)
    .style(theme::card)
    .into()
}

fn launcher_label(l: &str) -> &str {
    match l {
        "steam" => "Steam",
        "heroic" => "Heroic",
        "lutris" => "Lutris",
        "bottles" => "Bottles",
        "legendary" => "Legendary",
        "epic" => "Epic Games",
        "gog" => "GOG Galaxy",
        "itch" => "itch.io",
        "recomp" => "RecompLauncher",
        "emulator" => "Emulator",
        "wine" => "Wine prefix",
        _ => "Custom",
    }
}

/// "3 min ago".
pub fn ago(iso: &str) -> String {
    let Some(t) = bonfire_core::util::parse_iso(iso) else { return iso.to_string() };
    let secs = (time_now() - t).whole_seconds();
    if secs < 45 {
        "just now".into()
    } else if secs < 3600 {
        format!("{} min ago", (secs + 30) / 60)
    } else if secs < 86_400 {
        format!("{} h ago", secs / 3600)
    } else {
        format!("{} d ago", secs / 86_400)
    }
}

fn time_now() -> bonfire_core::util::OffsetDateTime {
    bonfire_core::util::OffsetDateTime::now_utc()
}

fn platform() -> window::settings::PlatformSpecific {
    #[cfg(target_os = "linux")]
    {
        window::settings::PlatformSpecific { application_id: "bonfire-desk".into(), ..Default::default() }
    }
    #[cfg(not(target_os = "linux"))]
    {
        window::settings::PlatformSpecific::default()
    }
}
