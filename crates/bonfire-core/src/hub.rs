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
    /// The saves' identity across devices (see `manifest::sync_hash`).
    #[serde(default)]
    pub sync_hash: String,
    #[serde(default)]
    pub parent_hash: String,
    /// End-to-end encrypted on the device: the receiver cannot read the archive, so the
    /// fields below describe it.
    #[serde(default)]
    pub encrypted: bool,
    #[serde(default)]
    pub original_size: i64,
    #[serde(default)]
    pub file_count: i64,
    #[serde(default)]
    pub content_hash: String,
    #[serde(default)]
    pub compression: String,
    #[serde(default)]
    pub level: i64,
    /// Replication between hubs: the owner's user name, the device's name and the hub the
    /// backup was first made on.
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub device_name: String,
    #[serde(default)]
    pub origin_hub: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub pinned: bool,
}

impl UploadMeta {
    /// The metadata of a backup row (the archive's own fields included).
    pub fn of(b: &crate::model::Backup, launcher: &str) -> UploadMeta {
        UploadMeta {
            game_key: b.game_key.clone(),
            title: b.game_title.clone(),
            launcher: launcher.to_string(),
            created_at: b.created_at.clone(),
            trigger: b.trigger.clone(),
            file_hash: b.file_hash.clone(),
            data_hash: b.data_hash.clone(),
            sync_hash: b.sync_hash.clone(),
            parent_hash: b.parent_hash.clone(),
            encrypted: b.encrypted,
            original_size: b.original_size,
            file_count: b.file_count,
            content_hash: b.content_hash.clone(),
            compression: b.compression.clone(),
            level: b.level,
            username: String::new(),
            device_name: b.device_name.clone(),
            origin_hub: b.origin_hub.clone(),
            note: b.note.clone(),
            pinned: b.pinned,
        }
    }
}

pub fn client() -> Result<reqwest::Client> {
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

/// Backups being uploaded right now (one upload per backup at a time).
static UPLOADING: std::sync::Mutex<Vec<i64>> = std::sync::Mutex::new(Vec::new());

struct Uploading(i64);

impl Drop for Uploading {
    fn drop(&mut self) {
        UPLOADING.lock().unwrap_or_else(std::sync::PoisonError::into_inner).retain(|x| *x != self.0);
    }
}

/// Upload one local backup to the hub (encrypted first when end-to-end encryption is on).
/// When the same backup is already on its way (the automatic upload after a backup, the
/// retry loop), waits for that upload instead of sending it twice.
pub async fn upload_backup(engine: &Arc<Bonfire>, backup_id: i64) -> Result<i64> {
    let _slot = loop {
        {
            let mut u = UPLOADING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if !u.contains(&backup_id) {
                u.push(backup_id);
                break Uploading(backup_id);
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    };
    upload_inner(engine, backup_id).await
}

async fn upload_inner(engine: &Arc<Bonfire>, backup_id: i64) -> Result<i64> {
    let (url, token) = hub(engine)?;
    let b = engine.db.backup(backup_id)?;
    if let Some(id) = b.hub_id {
        return Ok(id);
    }
    let game = engine.game(b.game_id)?;
    let mut meta = UploadMeta::of(&b, &game.launcher);
    meta.game_key = game.key.clone();
    meta.title = game.title.clone();
    let key = engine.config().hub.e2e_key;
    // The encrypted copy lives only for the upload.
    let mut sealed: Option<tempfile::NamedTempFile> = None;
    if !key.is_empty() && !b.encrypted {
        let key = crate::crypto::key_from_hex(&key)?;
        let tmp = tempfile::Builder::new().prefix("upload-").suffix(".bfre").tempfile_in(engine.paths.staging_dir())?;
        let (src, dst) = (std::path::PathBuf::from(&b.path), tmp.path().to_path_buf());
        tokio::task::spawn_blocking(move || crate::crypto::encrypt_file(&src, &dst, &key)).await??;
        meta.file_hash = archive::file_hash(tmp.path())?;
        meta.encrypted = true;
        sealed = Some(tmp);
    }
    let send_path = sealed.as_ref().map_or_else(|| std::path::PathBuf::from(&b.path), |t| t.path().to_path_buf());
    let file = tokio::fs::File::open(&send_path).await?;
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
    drop(sealed);
    crate::sync::after_upload(engine, b.game_id).await;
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
    let device_name = resp.headers().get("x-bonfire-device-name").and_then(|h| h.to_str().ok()).map(str::to_string);
    let dir = engine.backups_dir().join("from-hub");
    tokio::fs::create_dir_all(&dir).await?;
    // A duplicate ingest removes its incoming file. Never reuse a catalogued path.
    let out = dir.join(format!(
        "{}-{hub_id}-{}.bfr",
        util::slug(&meta.game_key.replace(':', "-")),
        uuid::Uuid::new_v4().simple()
    ));
    let part = out.with_extension("bfr.part");
    let bytes = resp.bytes().await?;
    tokio::fs::write(&part, &bytes).await?;
    let mut meta = meta;
    if crate::crypto::is_encrypted(&part) {
        if !meta.file_hash.is_empty() && archive::file_hash(&part)? != meta.file_hash {
            let _ = std::fs::remove_file(&part);
            return Err(Error::invalid("the download is corrupt (hash mismatch)"));
        }
        let key = engine.config().hub.e2e_key;
        if key.is_empty() {
            let _ = std::fs::remove_file(&part);
            return Err(Error::invalid(
                "this backup is end-to-end encrypted: set your passphrase on this device (Settings → Hub) to open it",
            ));
        }
        let key = crate::crypto::key_from_hex(&key)?;
        let (src, dst) = (part.clone(), out.clone());
        let r = tokio::task::spawn_blocking(move || crate::crypto::decrypt_file(&src, &dst, &key)).await?;
        let _ = std::fs::remove_file(&part);
        r?;
        meta.file_hash.clear();
        meta.encrypted = false;
    } else {
        tokio::fs::rename(&part, &out).await?;
    }
    if let Some(name) = device_name {
        let _ = engine.db.upsert_device_name(&device, &name, engine.owner);
    }
    let id = ingest(engine, engine.owner, &out, &meta, &device, "hub")?;
    engine.db.set_backup_hub_id(id, hub_id)?;
    Ok(id)
}

/// The other devices' newest backup of each game (or of one), as the hub sees it.
pub async fn latest(engine: &Bonfire, game_key: Option<&str>) -> Result<Vec<crate::store_v3::RemoteBackup>> {
    let (url, token) = hub(engine)?;
    let mut req = client()?.get(format!("{url}/api/v1/hub/latest")).bearer_auth(&token);
    if let Some(k) = game_key {
        req = req.query(&[("game_key", k)]);
    }
    let resp = req.timeout(std::time::Duration::from_secs(20)).send().await?.error_for_status()?;
    Ok(resp.json().await?)
}

/// Set (or clear, with an empty passphrase) end-to-end encryption on this device. Every
/// device of the same person must use the same passphrase.
pub async fn set_passphrase(engine: &Arc<Bonfire>, passphrase: &str) -> Result<()> {
    let mut c = engine.config();
    if passphrase.trim().is_empty() {
        c.hub.e2e_key.clear();
        engine.set_config(c)?;
        engine.log("info", "hub", None, "End-to-end encryption turned off for new uploads", json!({}));
        return Ok(());
    }
    let who = status(engine).await?;
    let salt = who
        .get("e2e_salt")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| Error::other("the hub is too old for end-to-end encryption"))?
        .to_string();
    let pass = passphrase.to_string();
    let key = tokio::task::spawn_blocking(move || crate::crypto::derive_key(&pass, &salt)).await??;
    c.hub.e2e_key = hex::encode(key);
    engine.set_config(c)?;
    engine.log("success", "hub", None, "End-to-end encryption is on: uploads leave this device encrypted", json!({}));
    Ok(())
}

/// Run what the hub asked this device to do ("restore to my device" from the web UI).
pub async fn run_commands(engine: &Arc<Bonfire>) -> Result<usize> {
    let (url, token) = hub(engine)?;
    let cmds: Vec<crate::store_v3::DeviceCommand> = client()?
        .get(format!("{url}/api/v1/hub/commands"))
        .bearer_auth(&token)
        .timeout(std::time::Duration::from_secs(20))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let mut n = 0;
    for c in cmds {
        let report = |status: &'static str, message: String| {
            let (url, token) = (url.clone(), token.clone());
            async move {
                let _ = client()?
                    .post(format!("{url}/api/v1/hub/commands/{}", c.id))
                    .bearer_auth(&token)
                    .json(&json!({"status": status, "message": message}))
                    .send()
                    .await?;
                Ok::<_, Error>(())
            }
        };
        if c.kind != "restore" {
            report("failed", format!("unknown request \"{}\"", c.kind)).await?;
            continue;
        }
        if !engine.config().hub.accept_remote_restore {
            report("failed", "this device does not accept restores from the web UI (Settings → Hub)".into()).await?;
            continue;
        }
        report("running", String::new()).await?;
        let result = async {
            let id = match engine.db.backup_by_hub_id(c.backup_id)? {
                Some(id) => id,
                None => download(engine, c.backup_id).await?,
            };
            let b = engine.db.backup(id)?;
            if engine.is_running(b.game_id) {
                return Err(Error::Conflict(format!("{} is running on this device", b.game_title)));
            }
            let out = engine
                .restore(id, crate::engine::RestoreOptions { safety_backup: Some(true), ..Default::default() })
                .await?;
            Ok::<_, Error>((b, out))
        }
        .await;
        match result {
            Ok((b, out)) => {
                engine.log(
                    "success",
                    "restore",
                    Some(b.game_id),
                    &format!("Restored {} as requested from the hub ({} files)", b.game_title, out.restored_files),
                    json!({"command": c.id}),
                );
                report("done", out.message).await?;
                n += 1;
            }
            Err(e) => {
                engine.log(
                    "error",
                    "restore",
                    None,
                    &format!("A restore requested from the hub failed: {e}"),
                    json!({}),
                );
                report("failed", e.to_string()).await?;
            }
        }
    }
    Ok(n)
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
    let file_hash = archive::file_hash(path)?;
    if !meta.file_hash.is_empty() && meta.file_hash != file_hash {
        let _ = std::fs::remove_file(path);
        return Err(Error::invalid("the uploaded archive is corrupt (hash mismatch)"));
    }
    let encrypted = crate::crypto::is_encrypted(path);
    // An encrypted archive cannot be read here: its metadata says what it holds.
    let info = if encrypted {
        archive::ArchiveInfo {
            version: 2,
            created_at: meta.created_at.clone(),
            algorithm: meta.compression.clone(),
            level: meta.level,
            original_size: meta.original_size,
            content_hash: meta.content_hash.clone(),
            file_count: meta.file_count,
            files: Vec::new(),
            source: Value::Null,
            owner: Value::Null,
            compressed_size: None,
        }
    } else {
        archive::read(path)?
    };
    let game_id = engine.db.ensure_game(user_id, &meta.game_key, &meta.title, &meta.launcher)?;
    if let Some(existing) = engine.db.backup_by_file_hash(&file_hash)?
        && engine.db.backup(existing).is_ok_and(|b| b.game_id == game_id && b.device_id == device_id)
    {
        let _ = std::fs::remove_file(path);
        return Ok(existing);
    }
    if !encrypted
        && let Some(existing) = engine.db.backup_by_content(game_id, device_id, &info.content_hash)?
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
        note: &meta.note,
        source,
        data_hash: &meta.data_hash,
        encrypted,
        origin_hub: &meta.origin_hub,
        sync_hash: &meta.sync_hash,
        parent_hash: &meta.parent_hash,
    })?;
    if meta.pinned {
        engine.db.set_backup_pinned(id, true)?;
    }
    if !encrypted {
        engine.db.insert_backup_files(id, &crate::manifest::from_archive(&info))?;
    }
    engine.emit(crate::events::Live::Game { id: game_id });
    Ok(id)
}
