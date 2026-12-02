//! Hub ↔ hub replication (ADR-022): an off-site copy of a whole hub — every user's backups —
//! on another Bonfire (a friend's NAS, a VPS). The old server's "peers", for many users.
//!
//! A peer is another hub plus an admin API token made there. Both sides compare their
//! catalogues by archive hash, so nothing is sent twice; `push` sends what the peer lacks,
//! `pull` fetches what we lack, `both` does both. Backups keep their owner by user name
//! (created on the other side as a member without a password when missing), their device,
//! note and pin, and remember the hub they were first made on (`origin_hub`), so they are
//! never sent back where they came from. End-to-end encrypted backups stay encrypted.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::engine::Bonfire;
use crate::hub::{UploadMeta, client, ingest};
use crate::store_v3::Peer;
use crate::{Error, Result, util};

/// One backup in a peer's catalogue.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IndexEntry {
    pub id: i64,
    pub meta: UploadMeta,
    pub device_id: String,
    pub size: i64,
}

/// A hub's catalogue, as `/api/v1/peer/index` answers.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Index {
    pub hub_id: String,
    pub hub_name: String,
    pub backups: Vec<IndexEntry>,
}

/// This hub's catalogue (what a peer sees).
pub fn index(engine: &Bonfire) -> Result<Index> {
    let backups = engine
        .db
        .replication_index()?
        .into_iter()
        .filter(|(b, _, _)| std::path::Path::new(&b.path).exists())
        .map(|(b, user, launcher)| {
            let mut meta = UploadMeta::of(&b, &launcher);
            meta.username = user;
            if meta.origin_hub.is_empty() {
                meta.origin_hub = engine.device_id.clone();
            }
            IndexEntry { id: b.id, meta, device_id: b.device_id.clone(), size: b.size }
        })
        .collect();
    Ok(Index { hub_id: engine.device_id.clone(), hub_name: engine.config().general.device_name, backups })
}

pub fn validate(name: &str, url: &str, direction: &str) -> Result<(String, String)> {
    let name = name.trim();
    let url = url.trim().trim_end_matches('/');
    if name.is_empty() {
        return Err(Error::invalid("a name is required"));
    }
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err(Error::invalid("the URL must start with http:// or https://"));
    }
    if !["push", "pull", "both"].contains(&direction) {
        return Err(Error::invalid("direction must be push, pull or both"));
    }
    Ok((name.to_string(), url.to_string()))
}

/// Receive a backup from a peer (also the server's `/peer/backups` upload).
pub fn receive(engine: &Bonfire, path: &std::path::Path, meta: &UploadMeta, device_id: &str) -> Result<i64> {
    let user = engine.db.ensure_user(if meta.username.is_empty() { "replicated" } else { &meta.username })?;
    if !meta.device_name.is_empty() {
        engine.db.upsert_device_name(device_id, &meta.device_name, user)?;
    }
    ingest(engine, user, path, meta, device_id, "peer")
}

/// Synchronize with one peer now.
pub async fn sync_peer(engine: &Arc<Bonfire>, peer: &Peer) -> Result<Value> {
    let started = std::time::Instant::now();
    let c = client()?;
    let theirs: Index = c
        .get(format!("{}/api/v1/peer/index", peer.url))
        .bearer_auth(&peer.token)
        .timeout(std::time::Duration::from_secs(60))
        .send()
        .await?
        .error_for_status()
        .map_err(|e| Error::other(format!("{}: {e}", peer.name)))?
        .json()
        .await?;
    if theirs.hub_id == engine.device_id {
        return Err(Error::invalid("that peer is this hub itself"));
    }
    let ours = tokio::task::block_in_place(|| index(engine))?;
    let their_hashes: std::collections::HashSet<&str> =
        theirs.backups.iter().map(|e| e.meta.file_hash.as_str()).collect();
    let our_hashes: std::collections::HashSet<&str> = ours.backups.iter().map(|e| e.meta.file_hash.as_str()).collect();
    let (mut pushed, mut pulled, mut errors) = (0usize, 0usize, Vec::<String>::new());
    let mut bytes = 0i64;

    if peer.direction == "push" || peer.direction == "both" {
        for e in ours
            .backups
            .iter()
            .filter(|e| !their_hashes.contains(e.meta.file_hash.as_str()) && e.meta.origin_hub != theirs.hub_id)
        {
            let b = match engine.db.backup(e.id) {
                Ok(b) => b,
                Err(_) => continue,
            };
            let sent = async {
                let file = tokio::fs::File::open(&b.path).await?;
                let len = file.metadata().await?.len();
                let resp = c
                    .post(format!("{}/api/v1/peer/backups", peer.url))
                    .bearer_auth(&peer.token)
                    .header("x-bonfire-meta", serde_json::to_string(&e.meta)?)
                    .header("x-bonfire-device", &e.device_id)
                    .header("content-length", len)
                    .body(reqwest::Body::wrap_stream(tokio_util::io::ReaderStream::new(file)))
                    .send()
                    .await?;
                if !resp.status().is_success() {
                    let status = resp.status();
                    let v: Value = resp.json().await.unwrap_or(Value::Null);
                    return Err(Error::other(format!(
                        "{status}: {}",
                        v.get("error").and_then(Value::as_str).unwrap_or("")
                    )));
                }
                Ok::<_, Error>(())
            }
            .await;
            match sent {
                Ok(()) => {
                    pushed += 1;
                    bytes += e.size;
                }
                Err(err) => errors.push(format!("push {} ({}): {err}", e.meta.title, e.meta.created_at)),
            }
        }
    }

    if peer.direction == "pull" || peer.direction == "both" {
        let dir = engine.paths.data_dir.join("hub").join(format!("peer-{}", util::slug(&theirs.hub_name)));
        for e in theirs
            .backups
            .iter()
            .filter(|e| !our_hashes.contains(e.meta.file_hash.as_str()) && e.meta.origin_hub != engine.device_id)
        {
            let got = async {
                let resp = c
                    .get(format!("{}/api/v1/peer/backups/{}/file", peer.url, e.id))
                    .bearer_auth(&peer.token)
                    .send()
                    .await?
                    .error_for_status()?;
                let sub = dir.join(util::slug(&e.meta.game_key.replace(':', "-")));
                tokio::fs::create_dir_all(&sub).await?;
                let out = sub.join(format!("{}-{}.bfr", util::slug(&e.meta.created_at), e.id));
                let part = out.with_extension("bfr.part");
                tokio::fs::write(&part, resp.bytes().await?).await?;
                tokio::fs::rename(&part, &out).await?;
                let mut meta = e.meta.clone();
                if meta.origin_hub.is_empty() {
                    meta.origin_hub = theirs.hub_id.clone();
                }
                let (eng, dev) = (engine.clone(), e.device_id.clone());
                tokio::task::spawn_blocking(move || receive(&eng, &out, &meta, &dev)).await??;
                Ok::<_, Error>(())
            }
            .await;
            match got {
                Ok(()) => {
                    pulled += 1;
                    bytes += e.size;
                }
                Err(err) => errors.push(format!("pull {} ({}): {err}", e.meta.title, e.meta.created_at)),
            }
        }
    }

    let report = json!({
        "peer": peer.name,
        "direction": peer.direction,
        "pushed": pushed,
        "pulled": pulled,
        "bytes": bytes,
        "errors": errors,
        "seconds": started.elapsed().as_secs_f64(),
    });
    engine.db.set_peer_result(peer.id, &report)?;
    engine.log(
        if errors.is_empty() { "success" } else { "warning" },
        "hub",
        None,
        &format!(
            "Replicated with {}: {pushed} sent, {pulled} received ({}){}",
            peer.name,
            util::human_bytes(bytes.max(0) as u64),
            if errors.is_empty() { String::new() } else { format!(", {} failed", errors.len()) }
        ),
        report.clone(),
    );
    Ok(report)
}

/// Sync every enabled peer whose interval has passed.
pub async fn sync_due(engine: &Arc<Bonfire>) {
    let Ok(peers) = engine.db.peers() else { return };
    for p in peers.into_iter().filter(|p| p.enabled && p.interval_minutes > 0) {
        let due = p
            .last_sync_at
            .as_deref()
            .and_then(util::parse_iso)
            .is_none_or(|t| (time::OffsetDateTime::now_utc() - t).whole_minutes() >= p.interval_minutes);
        if due && let Err(e) = sync_peer(engine, &p).await {
            let _ = engine.db.set_peer_result(p.id, &json!({"error": e.to_string()}));
            engine.log("warning", "hub", None, &format!("Replication with {} failed: {e}", p.name), json!({}));
        }
    }
}
