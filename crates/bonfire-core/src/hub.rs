//! Hub sync: any install can act as a hub for other devices (ADR-003). This module is the
//! device side — pairing, uploading new backups, listing and downloading the hub's copies —
//! plus the hub-side ingest the server calls.

use std::path::Path;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::engine::Bonfire;
use crate::store::NewBackup;
use crate::{Error, Result, archive, util};

/// Headers a device sends with an upload.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UploadMeta {
    pub game_key: String,
    pub title: String,
    pub launcher: String,
    pub created_at: String,
    pub trigger: String,
    pub file_hash: String,
    /// Hash of the saves' bytes (identical saves from two devices share it).
    #[serde(default)]
    pub data_hash: String,
}

fn client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .user_agent(concat!("bonfire/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(std::time::Duration::from_secs(10))
        .build()?)
}

fn hub(engine: &Bonfire) -> Result<(String, String)> {
    let c = engine.config();
    if c.hub.url.is_empty() || c.hub.token.is_empty() {
        return Err(Error::invalid("this device is not paired with a hub"));
    }
    Ok((c.hub.url, c.hub.token))
}

/// Pair this device with a hub using a one-time code shown in the hub's UI.
pub async fn pair(engine: &Arc<Bonfire>, url: &str, code: &str) -> Result<()> {
    let url = url.trim().trim_end_matches('/').to_string();
    let cfg = engine.config();
    let resp = client()?
        .post(format!("{url}/api/v1/hub/pair"))
        .json(&json!({
            "code": code.trim().to_uppercase(),
            "device_id": engine.device_id,
            "device_name": cfg.general.device_name,
            "platform": util::os_name(),
        }))
        .send()
        .await?;
    if !resp.status().is_success() {
        let msg: Value = resp.json().await.unwrap_or(Value::Null);
        return Err(Error::invalid(msg.get("error").and_then(Value::as_str).unwrap_or("pairing failed").to_string()));
    }
    let body: Value = resp.json().await?;
    let token = body.get("token").and_then(Value::as_str).ok_or_else(|| Error::other("hub sent no token"))?;
    let mut c = engine.config();
    c.hub.url = url.clone();
    c.hub.token = token.to_string();
    c.hub.device_id = engine.device_id.clone();
    c.hub.upload = true;
    engine.set_config(c)?;
    engine.log("success", "hub", None, &format!("Paired with hub {url}"), json!({}));
    Ok(())
}

pub fn unpair(engine: &Bonfire) -> Result<()> {
    let mut c = engine.config();
    c.hub = crate::config::Hub::default();
    engine.set_config(c)?;
    engine.log("info", "hub", None, "Unpaired from the hub", json!({}));
    Ok(())
}

/// Hub reachability and identity.
pub async fn status(engine: &Bonfire) -> Result<Value> {
    let (url, token) = hub(engine)?;
    let resp = client()?
        .get(format!("{url}/api/v1/hub/whoami"))
        .bearer_auth(&token)
        .timeout(std::time::Duration::from_secs(8))
        .send()
        .await?;
    if !resp.status().is_success() {
        return Err(Error::Unauthorized(format!("hub answered {}", resp.status())));
    }
    Ok(resp.json().await?)
}

/// Upload one local backup to the hub.
pub async fn upload_backup(engine: &Arc<Bonfire>, backup_id: i64) -> Result<i64> {
    let (url, token) = hub(engine)?;
    let b = engine.db.backup(backup_id)?;
    if let Some(id) = b.hub_id {
        return Ok(id);
    }
    let game = engine.game(b.game_id)?;
    let meta = UploadMeta {
        game_key: game.key.clone(),
        title: game.title.clone(),
        launcher: game.launcher.clone(),
        created_at: b.created_at.clone(),
        trigger: b.trigger.clone(),
        file_hash: b.file_hash.clone(),
        data_hash: b.data_hash.clone(),
    };
    let file = tokio::fs::File::open(&b.path).await?;
    let len = file.metadata().await?.len();
    let body = reqwest::Body::wrap_stream(tokio_util::io::ReaderStream::new(file));
    let resp = client()?
        .post(format!("{url}/api/v1/hub/backups"))
        .bearer_auth(&token)
        .header("x-bonfire-meta", serde_json::to_string(&meta)?)
        .header("content-length", len)
        .body(body)
        .send()
        .await?;
    if !resp.status().is_success() {
        let status = resp.status();
        let msg: Value = resp.json().await.unwrap_or(Value::Null);
        return Err(Error::other(format!(
            "hub answered {status}: {}",
            msg.get("error").and_then(Value::as_str).unwrap_or("")
        )));
    }
    let v: Value = resp.json().await?;
    let hub_id = v.get("id").and_then(Value::as_i64).ok_or_else(|| Error::other("hub sent no id"))?;
    engine.db.set_backup_hub_id(backup_id, hub_id)?;
    engine.log(
        "success",
        "hub",
        Some(b.game_id),
        &format!("Uploaded {} backup #{} to the hub", game.title, b.generation),
        json!({}),
    );
    engine.emit(crate::events::Live::Game { id: b.game_id });
    Ok(hub_id)
}

/// Upload everything not on the hub yet.
pub async fn sync_pending(engine: &Arc<Bonfire>) -> Result<usize> {
    hub(engine)?;
    let pending = engine.db.backups_pending_hub(&engine.device_id)?;
    let mut n = 0;
    for b in pending {
        if std::path::Path::new(&b.path).exists() {
            upload_backup(engine, b.id).await?;
            n += 1;
        }
    }
    Ok(n)
}

/// The hub's backups of a game (from every device).
pub async fn remote_backups(engine: &Bonfire, game_key: &str) -> Result<Value> {
    let (url, token) = hub(engine)?;
    let resp = client()?
        .get(format!("{url}/api/v1/hub/backups"))
        .query(&[("game_key", game_key)])
        .bearer_auth(&token)
        .send()
        .await?
        .error_for_status()?;
    Ok(resp.json().await?)
}

/// Download a hub backup into the local store and register it (so it can be restored).
pub async fn download(engine: &Arc<Bonfire>, hub_id: i64) -> Result<i64> {
    let (url, token) = hub(engine)?;
    let resp = client()?
        .get(format!("{url}/api/v1/hub/backups/{hub_id}/file"))
        .bearer_auth(&token)
        .send()
        .await?
        .error_for_status()?;
    let meta: UploadMeta = resp
        .headers()
        .get("x-bonfire-meta")
        .and_then(|h| h.to_str().ok())
        .and_then(|s| serde_json::from_str(s).ok())
        .ok_or_else(|| Error::other("hub sent no metadata"))?;
    let device = resp.headers().get("x-bonfire-device").and_then(|h| h.to_str().ok()).unwrap_or("hub").to_string();
    let dir = engine.backups_dir().join("from-hub");
    tokio::fs::create_dir_all(&dir).await?;
    let out = dir.join(format!("{}-{hub_id}.bfr", util::slug(&meta.game_key.replace(':', "-"))));
    let bytes = resp.bytes().await?;
    tokio::fs::write(&out, &bytes).await?;
    let id = ingest(engine, engine.owner, &out, &meta, &device, "hub")?;
    engine.db.set_backup_hub_id(id, hub_id)?;
    Ok(id)
}

/// Register an archive file that arrived from another device (hub side, or a download).
pub fn ingest(
    engine: &Bonfire,
    user_id: i64,
    path: &Path,
    meta: &UploadMeta,
    device_id: &str,
    source: &str,
) -> Result<i64> {
    let info = archive::read(path)?;
    let file_hash = archive::file_hash(path)?;
    if !meta.file_hash.is_empty() && meta.file_hash != file_hash {
        let _ = std::fs::remove_file(path);
        return Err(Error::invalid("the uploaded archive is corrupt (hash mismatch)"));
    }
    let game_id = engine.db.ensure_game(user_id, &meta.game_key, &meta.title, &meta.launcher)?;
    if let Some(existing) = engine.db.backup_by_content(game_id, device_id, &info.content_hash)?
        && engine.db.backup(existing).is_ok_and(|b| b.file_hash == file_hash)
    {
        let _ = std::fs::remove_file(path);
        return Ok(existing);
    }
    let size = std::fs::metadata(path)?.len() as i64;
    let id = engine.db.insert_backup(&NewBackup {
        game_id,
        device_id,
        created_at: if meta.created_at.is_empty() { &info.created_at } else { &meta.created_at },
        path: &path.to_string_lossy(),
        size,
        original_size: info.original_size,
        file_count: info.file_count,
        compression: &info.algorithm,
        level: info.level,
        content_hash: &info.content_hash,
        file_hash: &file_hash,
        fingerprint: "",
        trigger: &meta.trigger,
        note: "",
        source,
        data_hash: &meta.data_hash,
    })?;
    engine.db.insert_backup_files(id, &crate::manifest::from_archive(&info))?;
    engine.emit(crate::events::Live::Game { id: game_id });
    Ok(id)
}
