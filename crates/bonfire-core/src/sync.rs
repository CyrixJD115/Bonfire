//! Keeping one person's devices in step (ADR-021): "a newer save is on your Steam Deck",
//! and conflicts — the same game played on two devices without syncing in between.
//!
//! Per game, this device remembers a **base**: the saves (a `sync_hash`) both sides last
//! agreed on, and when that state was made. The other devices' newest backup (from the hub,
//! or — on the hub itself — from its own catalogue) is then compared with the base:
//!
//! | other device            | this device         | state          |
//! |-------------------------|---------------------|----------------|
//! | = base, older, declined | anything            | `in_sync`      |
//! | = this device's saves   | same                | `in_sync`      |
//! | changed since base      | unchanged since base| `remote_newer` |
//! | changed since base      | changed too         | `conflict`     |
//!
//! The base only moves forward after a fresh look at the other devices (after an upload,
//! after restoring their save, or when you resolve a conflict), so two offline sessions are
//! always caught by whichever device syncs second — never silently overwritten.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::engine::{Bonfire, RestoreOptions};
use crate::events::Live;
use crate::model::Backup;
use crate::store_v3::{RemoteBackup, SyncState};
use crate::{Error, Result, util};

/// How to settle a game that changed elsewhere.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Resolution {
    /// Restore the other device's save here (a safety backup of this one is taken first).
    UseRemote,
    /// Keep this device's save; it becomes the newest everywhere.
    KeepLocal,
    /// Keep this device's save, and keep the other one as a pinned backup.
    KeepBoth,
}

/// Is sync meaningful on this install: paired with a hub, or a hub with devices.
pub fn active(engine: &Bonfire) -> bool {
    let c = engine.config();
    c.sync.enabled && ((!c.hub.url.is_empty() && !c.hub.token.is_empty()) || c.server.hub_enabled)
}

fn paired(engine: &Bonfire) -> bool {
    let c = engine.config();
    !c.hub.url.is_empty() && !c.hub.token.is_empty()
}

/// The state of a game given its base, this device's newest backup, whether its saves
/// changed since, and the other devices' newest backup.
pub fn evaluate(
    prev: &SyncState,
    local: Option<(&str, &str)>,
    local_dirty: bool,
    remote: Option<&RemoteBackup>,
) -> SyncState {
    let mut st = prev.clone();
    let in_sync = |mut st: SyncState| {
        st.state = "in_sync".into();
        st.remote = None;
        st
    };
    let Some(r) = remote else {
        if st.base_hash.is_empty()
            && let Some((h, at)) = local
        {
            st.base_hash = h.to_string();
            st.base_at = Some(at.to_string());
        }
        return in_sync(st);
    };
    // Both sides hold the same saves: that is the new agreement.
    if let Some((h, _)) = local
        && h == r.sync_hash
        && !local_dirty
    {
        st.base_hash = r.sync_hash.clone();
        st.base_at = Some(st.base_at.clone().unwrap_or_default().max(r.created_at.clone()));
        return in_sync(st);
    }
    if r.sync_hash.is_empty() || r.sync_hash == st.base_hash || r.sync_hash == st.dismissed {
        return in_sync(st);
    }
    if st.base_hash.is_empty() {
        // First look: with saves of our own it is a conflict, without it is news.
        st.state = if local.is_some() || local_dirty { "conflict" } else { "remote_newer" }.into();
        st.remote = Some(r.clone());
        return st;
    }
    if st.base_at.as_deref().is_some_and(|t| r.created_at.as_str() < t) {
        return in_sync(st);
    }
    let local_changed = local_dirty || local.is_some_and(|(h, _)| h != st.base_hash);
    // Newer only when made on top of what we agreed on: a save made without our latest
    // progress (another device that never saw it) would lose it. Unknown history (backups
    // from older versions) is trusted by time.
    let descends = r.parent_hash.is_empty() || r.ancestors.contains(&st.base_hash) || r.parent_hash == st.base_hash;
    st.state = if local_changed || !descends { "conflict" } else { "remote_newer" }.into();
    st.remote = Some(r.clone());
    st
}

/// The other devices' newest backup of each game: from the hub, or from our own catalogue
/// when this install is the hub.
pub async fn remote_latest(engine: &Arc<Bonfire>, game_key: Option<&str>) -> Result<Vec<RemoteBackup>> {
    if paired(engine) {
        return crate::hub::latest(engine, game_key).await;
    }
    engine.db.latest_from_other_devices_for(engine.owner, &engine.device_id, game_key)
}

fn local_of(engine: &Bonfire, game_id: i64) -> Option<Backup> {
    engine.db.latest_backup(game_id, &engine.device_id).ok().flatten().filter(|b| !b.sync_hash.is_empty())
}

/// Re-evaluate one game against `remote` and store the result; notifies on a change.
fn apply(engine: &Arc<Bonfire>, game_id: i64, remote: Option<&RemoteBackup>) -> Result<SyncState> {
    let g = engine.game(game_id)?;
    let prev = engine.db.sync_state(game_id)?.unwrap_or(SyncState { game_id, ..SyncState::default() });
    let local = local_of(engine, game_id);
    let dirty = g.status == "changed" || (g.status == "unprotected" && g.save_count > 0);
    let next = evaluate(&prev, local.as_ref().map(|b| (b.sync_hash.as_str(), b.created_at.as_str())), dirty, remote);
    if next.state != prev.state
        || next.remote != prev.remote
        || next.base_hash != prev.base_hash
        || prev.updated_at.is_empty()
    {
        engine.db.set_sync_state(&next)?;
    }
    if next.state != prev.state
        || next.remote.as_ref().map(|r| &r.sync_hash) != prev.remote.as_ref().map(|r| &r.sync_hash)
    {
        if let Some(r) = &next.remote {
            let msg = if next.state == "conflict" {
                format!("Conflict: {} changed on this device and on {}", g.title, r.device_name)
            } else {
                format!("{} has a newer save of {}", r.device_name, g.title)
            };
            engine.log(
                if next.state == "conflict" { "warning" } else { "info" },
                "sync",
                Some(game_id),
                &msg,
                json!({"remote": r}),
            );
        }
        engine.emit(Live::Sync { id: game_id, state: next.state.clone() });
        engine.emit(Live::Game { id: game_id });
    }
    Ok(next)
}

fn refresh_counts(engine: &Bonfire) {
    let issues = engine.db.sync_issues(engine.owner).unwrap_or_default();
    let conflicts = issues.iter().filter(|s| s.state == "conflict").count();
    let newer = issues.len() - conflicts;
    let s = engine.status();
    if s.conflicts != conflicts || s.remote_newer != newer {
        engine.status_mut(|s| {
            s.conflicts = conflicts;
            s.remote_newer = newer;
        });
    }
}

/// Compare every game with the other devices. Returns `(remote_newer, conflicts)`.
pub async fn check(engine: &Arc<Bonfire>) -> Result<(usize, usize)> {
    if !active(engine) {
        return Ok((0, 0));
    }
    let remotes = remote_latest(engine, None).await?;
    let games = engine.games()?;
    let auto_pull = engine.config().sync.auto_pull;
    let mut pulls = Vec::new();
    for g in games.iter().filter(|g| g.tracked || g.backup_count > 0) {
        let r = remotes.iter().find(|r| r.game_key == g.key);
        let st = apply(engine, g.id, r)?;
        if auto_pull && st.state == "remote_newer" && !engine.is_running(g.id) && g.installed {
            pulls.push(g.id);
        }
    }
    for id in pulls {
        if let Err(e) = resolve(engine, id, Resolution::UseRemote).await {
            engine.log(
                "warning",
                "sync",
                Some(id),
                &format!("Could not take the newer save automatically: {e}"),
                json!({}),
            );
        }
    }
    refresh_counts(engine);
    let s = engine.status();
    Ok((s.remote_newer, s.conflicts))
}

/// A local backup was made on the hub itself: move the base when nothing new came from the
/// other devices in the meantime. (On a paired device this happens after the upload.)
pub fn local_backup_made(engine: &Bonfire, game_id: i64, _sync_hash: &str) {
    let c = engine.config();
    if !c.sync.enabled || !c.server.hub_enabled || paired(engine) {
        return;
    }
    let Ok(g) = engine.game(game_id) else { return };
    let remote = engine
        .db
        .latest_from_other_devices_for(engine.owner, &engine.device_id, Some(&g.key))
        .unwrap_or_default()
        .into_iter()
        .next();
    advance(engine, game_id, remote.as_ref());
}

/// After this device's backup reached the hub: look again, then move the base if in step.
pub async fn after_upload(engine: &Arc<Bonfire>, game_id: i64) {
    if !engine.config().sync.enabled {
        return;
    }
    let Ok(g) = engine.game(game_id) else { return };
    let Ok(remotes) = remote_latest(engine, Some(&g.key)).await else { return };
    advance(engine, game_id, remotes.first());
}

fn advance(engine: &Bonfire, game_id: i64, remote: Option<&RemoteBackup>) {
    let Some(local) = local_of(engine, game_id) else { return };
    let prev = engine.db.sync_state(game_id).ok().flatten().unwrap_or(SyncState { game_id, ..SyncState::default() });
    // Treat this device as unchanged for the check: did the others move since the base?
    let same = remote.is_some_and(|r| r.sync_hash == local.sync_hash);
    let probe = evaluate(&prev, Some((prev.base_hash.as_str(), "")), false, remote);
    let mut next = prev.clone();
    if same || probe.state == "in_sync" {
        next.base_hash = local.sync_hash.clone();
        next.base_at = Some(local.created_at.clone());
        next.state = "in_sync".into();
        next.remote = None;
    } else {
        // They moved too: that is a conflict now.
        next.state = "conflict".into();
        next.remote = remote.cloned();
    }
    if next.base_hash != prev.base_hash || next.state != prev.state {
        let _ = engine.db.set_sync_state(&next);
        if next.state != prev.state {
            engine.emit(Live::Sync { id: game_id, state: next.state.clone() });
        }
        refresh_counts(engine);
    }
}

/// Bring the other device's backup here (download it from the hub when needed).
async fn fetch_remote(engine: &Arc<Bonfire>, r: &RemoteBackup) -> Result<i64> {
    if r.source == "hub" {
        if let Some(id) = engine.db.backup_by_hub_id(r.id)? {
            return Ok(id);
        }
        return crate::hub::download(engine, r.id).await;
    }
    Ok(r.id)
}

/// Settle a game that changed elsewhere.
pub async fn resolve(engine: &Arc<Bonfire>, game_id: i64, how: Resolution) -> Result<Value> {
    let g = engine.game(game_id)?;
    let st =
        engine.db.sync_state(game_id)?.ok_or_else(|| Error::invalid("this game is in step with your other devices"))?;
    let r = st.remote.clone().ok_or_else(|| Error::invalid("this game is in step with your other devices"))?;
    match how {
        Resolution::UseRemote => {
            if engine.is_running(game_id) {
                return Err(Error::Conflict(format!("{} is running; quit it first", g.title)));
            }
            let id = fetch_remote(engine, &r).await?;
            let out =
                engine.restore(id, RestoreOptions { safety_backup: Some(true), ..RestoreOptions::default() }).await?;
            let next = SyncState {
                game_id,
                base_hash: r.sync_hash.clone(),
                base_at: Some(r.created_at.clone()),
                state: "in_sync".into(),
                remote: None,
                dismissed: String::new(),
                updated_at: String::new(),
            };
            engine.db.set_sync_state(&next)?;
            engine.log(
                "success",
                "sync",
                Some(game_id),
                &format!("{}: now using the save from {} ({})", g.title, r.device_name, r.created_at),
                json!({"backup_id": id}),
            );
            engine.emit(Live::Sync { id: game_id, state: "in_sync".into() });
            refresh_counts(engine);
            Ok(json!({"restored": out}))
        }
        Resolution::KeepLocal | Resolution::KeepBoth => {
            let mut kept = None;
            if how == Resolution::KeepBoth {
                let id = fetch_remote(engine, &r).await?;
                engine.db.set_backup_pinned(id, true)?;
                engine.db.set_backup_note(id, &format!("Conflict copy from {} — kept", r.device_name))?;
                kept = Some(id);
            }
            // Make sure this device's current saves are backed up (and sent to the hub).
            let out = engine.backup_game(game_id, "manual", false).await?;
            let local = local_of(engine, game_id).ok_or_else(|| Error::other("this device has no backup to keep"))?;
            let next = SyncState {
                game_id,
                base_hash: local.sync_hash.clone(),
                base_at: Some(util::now_iso()),
                state: "in_sync".into(),
                remote: None,
                dismissed: r.sync_hash.clone(),
                updated_at: String::new(),
            };
            engine.db.set_sync_state(&next)?;
            if paired(engine) && local.hub_id.is_none() {
                let e = engine.clone();
                let id = local.id;
                tokio::spawn(async move {
                    let _ = crate::hub::upload_backup(&e, id).await;
                });
            }
            engine.log(
                "success",
                "sync",
                Some(game_id),
                &format!(
                    "{}: kept this device's save{}",
                    g.title,
                    if kept.is_some() {
                        format!(" (the one from {} is kept as a pinned backup)", r.device_name)
                    } else {
                        String::new()
                    }
                ),
                json!({"kept_backup_id": kept}),
            );
            engine.emit(Live::Sync { id: game_id, state: "in_sync".into() });
            engine.emit(Live::Game { id: game_id });
            refresh_counts(engine);
            Ok(json!({"backup": out, "kept_remote_id": kept}))
        }
    }
}

/// Every game not in step, with its title (API shape).
pub fn issues(engine: &Bonfire, user_id: i64) -> Result<Vec<Value>> {
    Ok(engine
        .db
        .sync_issues(user_id)?
        .into_iter()
        .filter_map(|s| {
            let g = engine.game(s.game_id).ok()?;
            let local = local_of(engine, s.game_id);
            Some(json!({
                "game_id": s.game_id,
                "title": g.title,
                "state": s.state,
                "remote": s.remote,
                "local": local.map(|b| json!({"id": b.id, "created_at": b.created_at, "size": b.size, "file_count": b.file_count})),
                "local_changed": g.status == "changed",
                "saves_modified_at": g.saves_modified_at,
                "running": engine.is_running(s.game_id),
            }))
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn remote(hash: &str, at: &str) -> RemoteBackup {
        RemoteBackup {
            id: 1,
            source: "hub".into(),
            game_key: "k".into(),
            device_id: "deck".into(),
            device_name: "Steam Deck".into(),
            created_at: at.into(),
            sync_hash: hash.into(),
            parent_hash: String::new(),
            ancestors: Vec::new(),
            size: 1,
            file_count: 1,
            encrypted: false,
        }
    }

    fn base(hash: &str, at: &str) -> SyncState {
        SyncState {
            game_id: 1,
            base_hash: hash.into(),
            base_at: Some(at.into()),
            state: "in_sync".into(),
            ..SyncState::default()
        }
    }

    const T0: &str = "2026-01-01T00:00:00Z";
    const T1: &str = "2026-01-02T00:00:00Z";
    const T2: &str = "2026-01-03T00:00:00Z";

    #[test]
    fn states() {
        let b = base("X", T0);
        // Nothing elsewhere.
        assert_eq!(evaluate(&b, Some(("X", T0)), false, None).state, "in_sync");
        // The other device moved on, we did not: newer save available.
        assert_eq!(evaluate(&b, Some(("X", T0)), false, Some(&remote("Y", T1))).state, "remote_newer");
        // Both moved: conflict (a newer backup here, or unsaved changes).
        assert_eq!(evaluate(&b, Some(("Z", T2)), false, Some(&remote("Y", T1))).state, "conflict");
        assert_eq!(evaluate(&b, Some(("X", T0)), true, Some(&remote("Y", T1))).state, "conflict");
        // An old backup from a device that was off for months is not news.
        assert_eq!(evaluate(&base("X", T1), Some(("X", T1)), false, Some(&remote("W", T0))).state, "in_sync");
        // The other device holds the base, or a save we declined.
        assert_eq!(evaluate(&b, Some(("Z", T2)), false, Some(&remote("X", T1))).state, "in_sync");
        let mut d = b.clone();
        d.dismissed = "Y".into();
        assert_eq!(evaluate(&d, Some(("Z", T2)), false, Some(&remote("Y", T1))).state, "in_sync");
        // Both reached the same saves: that becomes the base.
        let s = evaluate(&b, Some(("Y", T2)), false, Some(&remote("Y", T1)));
        assert_eq!((s.state.as_str(), s.base_hash.as_str()), ("in_sync", "Y"));
    }

    #[test]
    fn first_look() {
        let empty = SyncState { game_id: 1, ..SyncState::default() };
        // A new device with no saves: take the other one's.
        assert_eq!(evaluate(&empty, None, false, Some(&remote("Y", T1))).state, "remote_newer");
        // Saves on both before Bonfire knew: ask.
        assert_eq!(evaluate(&empty, Some(("Z", T0)), false, Some(&remote("Y", T1))).state, "conflict");
        // Alone: our newest backup is the base.
        let s = evaluate(&empty, Some(("Z", T0)), false, None);
        assert_eq!(s.base_hash, "Z");
    }

    #[test]
    fn offline_sessions_on_two_devices_are_a_conflict_for_the_second() {
        // Both start from X. A plays offline (X1 at T1), B plays and uploads (Y1 at T2) first.
        // A comes online: before its base moves to X1 it looks at the hub and sees Y1.
        let a = base("X", T0);
        let probe = evaluate(&a, Some(("X", "")), false, Some(&remote("Y1", T2)));
        assert_ne!(probe.state, "in_sync", "A must not adopt X1 as the base");
        let s = evaluate(&a, Some(("X1", T1)), false, Some(&remote("Y1", T2)));
        assert_eq!(s.state, "conflict");
    }

    #[test]
    fn history_decides_newer_or_conflict() {
        // We made PC1 (our base); the Deck's D2 was made from D1, without PC1: conflict.
        let mut r = remote("D2", T2);
        r.parent_hash = "D1".into();
        r.ancestors = vec!["D1".into(), "D0".into()];
        assert_eq!(evaluate(&base("PC1", T1), Some(("PC1", T1)), false, Some(&r)).state, "conflict");
        // The Deck built on PC1 (D2 <- D1 <- PC1): newer.
        r.ancestors = vec!["D1".into(), "PC1".into()];
        assert_eq!(evaluate(&base("PC1", T1), Some(("PC1", T1)), false, Some(&r)).state, "remote_newer");
    }
}
