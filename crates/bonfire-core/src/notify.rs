//! Push notifications: ntfy, Discord, Gotify or a generic JSON webhook. Sent in the
//! background; a failing endpoint never blocks or fails a backup.

use serde_json::json;

use crate::config::Notify;
use crate::engine::Bonfire;

/// Send a notification for a log event when the settings ask for it.
pub fn maybe_send(engine: &Bonfire, level: &str, kind: &str, message: &str) {
    let cfg = engine.config().notify;
    if cfg.kind.is_empty() || cfg.url.is_empty() {
        return;
    }
    let wanted = (level == "error" && cfg.on_error)
        || (kind == "backup" && level == "success" && cfg.on_backup)
        || (kind == "restore" && level == "success" && cfg.on_restore)
        || (kind == "disk" && cfg.on_error);
    if !wanted {
        return;
    }
    let Ok(handle) = tokio::runtime::Handle::try_current() else { return };
    let (title, body) = (format!("Bonfire · {}", engine.config().general.device_name), message.to_string());
    let priority = if level == "error" { "high" } else { "default" };
    handle.spawn(async move {
        if let Err(e) = send(&cfg, &title, &body, priority).await {
            tracing::warn!("notification failed: {e}");
        }
    });
}

/// Deliver one notification (also used by the "send a test" button).
pub async fn send(cfg: &Notify, title: &str, body: &str, priority: &str) -> crate::Result<()> {
    let client = reqwest::Client::builder()
        .user_agent(concat!("bonfire/", env!("CARGO_PKG_VERSION")))
        .timeout(std::time::Duration::from_secs(15))
        .build()?;
    let req = match cfg.kind.as_str() {
        "ntfy" => client
            .post(&cfg.url)
            .header("Title", title)
            .header("Priority", priority)
            .header("Tags", "fire")
            .body(body.to_string()),
        "discord" => client.post(&cfg.url).json(&json!({
            "username": "Bonfire",
            "embeds": [{"title": title, "description": body, "color": if priority == "high" { 0xE5_484D } else { 0xF9_7316 }}],
        })),
        "gotify" => client
            .post(format!("{}/message", cfg.url.trim_end_matches('/')))
            .header("X-Gotify-Key", &cfg.token)
            .json(&json!({"title": title, "message": body, "priority": if priority == "high" { 8 } else { 4 }})),
        _ => {
            let r = client.post(&cfg.url).json(&json!({"title": title, "message": body, "priority": priority}));
            if cfg.token.is_empty() { r } else { r.bearer_auth(&cfg.token) }
        }
    };
    let resp = req.send().await?;
    if !resp.status().is_success() {
        return Err(crate::Error::other(format!("{} answered {}", cfg.kind, resp.status())));
    }
    Ok(())
}
