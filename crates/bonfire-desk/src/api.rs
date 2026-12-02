//! The companion talks to the engine only through the same HTTP API and WebSocket as the web
//! UI (on this machine, trusted without a login), whether it hosts the engine itself or
//! another process does.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Status {
    pub scanning: bool,
    pub backing_up: Vec<i64>,
    pub restoring: Vec<i64>,
    pub watching: usize,
    pub running_games: Vec<i64>,
    pub pending_games: Vec<i64>,
    pub paused: bool,
    pub hub_connected: Option<bool>,
    pub moving: Option<(usize, usize)>,
    pub remote_newer: usize,
    pub conflicts: usize,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Game {
    pub id: i64,
    pub title: String,
    pub launcher: String,
    pub status: String,
    pub tracked: bool,
    pub hidden: bool,
    pub installed: bool,
    pub custom: bool,
    pub save_count: i64,
    pub save_bytes: i64,
    pub backup_count: i64,
    pub last_backup_at: Option<String>,
    pub sync_state: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Event {
    pub id: i64,
    pub ts: String,
    pub level: String,
    pub kind: String,
    pub game_id: Option<i64>,
    pub message: String,
    pub data: Value,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Remote {
    pub device_name: String,
    pub created_at: String,
    pub size: i64,
    pub file_count: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct LocalSide {
    pub created_at: String,
    pub size: i64,
    pub file_count: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Issue {
    pub game_id: i64,
    pub title: String,
    /// `remote_newer` or `conflict`.
    pub state: String,
    pub remote: Option<Remote>,
    pub local: Option<LocalSide>,
    pub local_changed: bool,
    pub saves_modified_at: Option<String>,
    pub running: bool,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Reminder {
    pub game_id: i64,
    pub title: String,
    pub kind: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Desktop {
    pub dashboard: String,
    pub notify_backups: bool,
    pub notify_errors: bool,
    pub notify_game_start: bool,
    pub notify_conflicts: bool,
    pub notify_new_games: bool,
    pub notify_reminders: bool,
}

/// Everything the panel shows, fetched together.
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub status: Status,
    pub games: Vec<Game>,
    pub events: Vec<Event>,
    pub issues: Vec<Issue>,
    pub sync_active: bool,
    pub reminders: Vec<Reminder>,
    pub new_games: Vec<Game>,
    pub desktop: Desktop,
    pub device_name: String,
    pub hub_url: String,
    pub storage_free: Option<u64>,
}

/// A live message from `/api/v1/ws`.
#[derive(Debug, Clone)]
pub enum Live {
    Status(Status),
    Event(Event),
    Game(i64),
    Library,
    Sync(i64, String),
    NewGames(Vec<i64>),
    Connected,
    Disconnected,
}

#[derive(Clone)]
pub struct Api {
    pub base: String,
    http: reqwest::Client,
}

impl std::fmt::Debug for Api {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.base)
    }
}

type R<T> = Result<T, String>;

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

impl Api {
    pub fn new(base: &str) -> Api {
        let http = reqwest::Client::builder()
            .user_agent(concat!("bonfire-desk/", env!("CARGO_PKG_VERSION")))
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .unwrap_or_default();
        Api { base: base.trim_end_matches('/').to_string(), http }
    }

    async fn get<T: serde::de::DeserializeOwned>(&self, path: &str) -> R<T> {
        let r = self.http.get(format!("{}/api/v1{path}", self.base)).send().await.map_err(err)?;
        if !r.status().is_success() {
            let v: Value = r.json().await.unwrap_or_default();
            return Err(v["error"].as_str().unwrap_or("request failed").to_string());
        }
        r.json().await.map_err(err)
    }

    pub async fn send(&self, method: &str, path: &str, body: Value) -> R<Value> {
        let m = reqwest::Method::from_bytes(method.as_bytes()).map_err(err)?;
        let r = self
            .http
            .request(m, format!("{}/api/v1{path}", self.base))
            .header("x-bonfire", "1")
            .json(&body)
            .send()
            .await
            .map_err(err)?;
        let ok = r.status().is_success();
        let v: Value = r.json().await.unwrap_or_default();
        if ok { Ok(v) } else { Err(v["error"].as_str().unwrap_or("request failed").to_string()) }
    }

    pub async fn snapshot(&self) -> R<Snapshot> {
        let ov: Value = self.get("/overview").await?;
        let games: Vec<Game> = self.get("/games").await?;
        let sync: Value = self.get("/sync").await.unwrap_or_default();
        let reminders: Vec<Reminder> = self.get("/reminders").await.unwrap_or_default();
        let new_games: Vec<Game> = self.get("/new-games").await.unwrap_or_default();
        let settings: Value = self.get("/settings").await.unwrap_or_default();
        Ok(Snapshot {
            status: serde_json::from_value(ov["status"].clone()).unwrap_or_default(),
            games,
            events: serde_json::from_value(ov["events"].clone()).unwrap_or_default(),
            issues: serde_json::from_value(sync["issues"].clone()).unwrap_or_default(),
            sync_active: sync["active"].as_bool().unwrap_or(false),
            reminders,
            new_games,
            desktop: serde_json::from_value(settings["desktop"].clone()).unwrap_or_default(),
            device_name: ov["device"]["name"].as_str().unwrap_or_default().to_string(),
            hub_url: ov["hub"]["url"].as_str().unwrap_or_default().to_string(),
            storage_free: ov["storage"]["free_bytes"].as_u64(),
        })
    }

    pub async fn backup_all(&self) -> R<Value> {
        self.send("POST", "/backup-all", json!({})).await
    }
    pub async fn backup_game(&self, id: i64) -> R<Value> {
        self.send("POST", &format!("/games/{id}/backup"), json!({})).await
    }
    pub async fn scan(&self) -> R<Value> {
        self.send("POST", "/scan", json!({})).await
    }
    pub async fn pause(&self, paused: bool) -> R<Value> {
        self.send("PUT", "/watch", json!({"paused": paused})).await
    }
    pub async fn checkpoint(&self, game_id: Option<i64>, note: &str) -> R<Value> {
        self.send("POST", "/checkpoint", json!({"game_id": game_id, "note": note})).await
    }
    pub async fn resolve(&self, game_id: i64, action: &str) -> R<Value> {
        self.send("POST", &format!("/games/{game_id}/sync"), json!({"action": action})).await
    }
    pub async fn sync_check(&self) -> R<Value> {
        self.send("POST", "/sync/check", json!({})).await
    }
    pub async fn snooze(&self, game_id: i64, hours: u64) -> R<Value> {
        self.send("POST", &format!("/games/{game_id}/snooze"), json!({"hours": hours})).await
    }
    pub async fn answer_new_games(&self, track: Vec<i64>, ignore: Vec<i64>) -> R<Value> {
        self.send("POST", "/new-games", json!({"track": track, "ignore": ignore})).await
    }

    /// Live messages; reconnects with a short pause when the connection drops.
    pub fn live(&self) -> impl futures_util::Stream<Item = Live> + Send + 'static + use<> {
        let ws = format!("{}/api/v1/ws", self.base.replacen("http", "ws", 1));
        let host = self.base.trim_start_matches("http://").trim_start_matches("https://").to_string();
        futures_util::stream::unfold(
            (ws, host, None::<WsStream>, false),
            |(url, host, mut conn, mut announced)| async move {
                loop {
                    if conn.is_none() {
                        let mut req =
                            match tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(
                                url.as_str(),
                            ) {
                                Ok(r) => r,
                                Err(_) => return None,
                            };
                        if let Ok(h) = host.parse() {
                            req.headers_mut().insert("host", h);
                        }
                        match tokio_tungstenite::connect_async(req).await {
                            Ok((s, _)) => {
                                conn = Some(s);
                                if !announced {
                                    announced = true;
                                    return Some((Live::Connected, (url, host, conn, announced)));
                                }
                            }
                            Err(_) => {
                                let was = announced;
                                announced = false;
                                tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                                if was {
                                    return Some((Live::Disconnected, (url, host, None, announced)));
                                }
                                continue;
                            }
                        }
                    }
                    let Some(s) = conn.as_mut() else { continue };
                    match futures_util::StreamExt::next(s).await {
                        Some(Ok(tokio_tungstenite::tungstenite::Message::Text(t))) => {
                            if let Some(live) = parse_live(&t) {
                                return Some((live, (url, host, conn, announced)));
                            }
                        }
                        Some(Ok(_)) => {}
                        Some(Err(_)) | None => return Some((Live::Disconnected, (url, host, None, false))),
                    }
                }
            },
        )
    }
}

type WsStream = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

pub fn parse_live(text: &str) -> Option<Live> {
    let v: Value = serde_json::from_str(text).ok()?;
    Some(match v["type"].as_str()? {
        "status" => Live::Status(serde_json::from_value(v).ok()?),
        "event" => Live::Event(serde_json::from_value(v).ok()?),
        "game" => Live::Game(v["id"].as_i64()?),
        "library" => Live::Library,
        "sync" => Live::Sync(v["id"].as_i64()?, v["state"].as_str().unwrap_or_default().to_string()),
        "new_games" => Live::NewGames(serde_json::from_value(v["ids"].clone()).unwrap_or_default()),
        _ => return None,
    })
}

/// What the tray shows and offers (kept by the tray, updated by the app).
#[derive(Debug, Clone, Default, Serialize)]
pub struct TraySummary {
    pub line: String,
    pub paused: bool,
    pub running: Vec<String>,
    pub attention: usize,
    pub conflicts: usize,
    pub remote_newer: usize,
    pub new_games: usize,
    pub autostart: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_messages_parse() {
        assert!(matches!(parse_live(r#"{"type":"library"}"#), Some(Live::Library)));
        assert!(matches!(parse_live(r#"{"type":"game","id":4}"#), Some(Live::Game(4))));
        assert!(
            matches!(parse_live(r#"{"type":"sync","id":4,"state":"conflict"}"#), Some(Live::Sync(4, s)) if s == "conflict")
        );
        assert!(
            matches!(parse_live(r#"{"type":"new_games","ids":[1,2]}"#), Some(Live::NewGames(v)) if v == vec![1, 2])
        );
        let s = parse_live(
            r#"{"type":"status","scanning":true,"backing_up":[],"restoring":[],"watching":3,"running_games":[7],"pending_games":[],"paused":false,"hub_connected":null,"moving":null,"remote_newer":0,"conflicts":2}"#,
        );
        assert!(matches!(s, Some(Live::Status(st)) if st.conflicts == 2 && st.running_games == vec![7]));
        assert!(parse_live("nope").is_none());
    }
}
