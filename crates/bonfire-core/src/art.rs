//! Game artwork: Steam's CDN for Steam games (no key needed), SteamGridDB for the rest when
//! a key is configured. Title matching uses the gated `sgdb_match` port (better no art than
//! the wrong game's art).

use std::sync::Arc;

use serde_json::{Value, json};

use crate::engine::Bonfire;
use crate::model::Game;
use crate::{Error, Result};

pub const KINDS: [&str; 4] = ["grid", "hero", "logo", "icon"];

fn client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .user_agent(concat!("bonfire/", env!("CARGO_PKG_VERSION")))
        .timeout(std::time::Duration::from_secs(20))
        .build()?)
}

async fn download(c: &reqwest::Client, url: &str, auth: Option<&str>) -> Result<Option<(Vec<u8>, String)>> {
    let mut req = c.get(url);
    if let Some(k) = auth {
        req = req.bearer_auth(k);
    }
    let resp = req.send().await?;
    if !resp.status().is_success() {
        return Ok(None);
    }
    let ext = match resp.headers().get("content-type").and_then(|h| h.to_str().ok()).unwrap_or_default() {
        t if t.contains("png") => "png",
        t if t.contains("webp") => "webp",
        t if t.contains("jpeg") || t.contains("jpg") => "jpg",
        t if t.contains("image/") => "img",
        _ => return Ok(None),
    };
    let bytes = resp.bytes().await?;
    Ok((bytes.len() > 512).then(|| (bytes.to_vec(), ext.to_string())))
}

fn save(engine: &Bonfire, game_id: i64, kind: &str, bytes: &[u8], ext: &str, url: &str) -> Result<()> {
    let dir = engine.paths.art_dir().join(game_id.to_string());
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{kind}.{ext}"));
    std::fs::write(&path, bytes)?;
    engine.db.set_art(game_id, kind, &path.to_string_lossy(), url)
}

async fn steam_cdn(engine: &Bonfire, c: &reqwest::Client, g: &Game, appid: i64) -> Result<usize> {
    let files =
        [("grid", "library_600x900.jpg"), ("hero", "library_hero.jpg"), ("logo", "logo.png"), ("icon", "header.jpg")];
    let mut n = 0;
    for (kind, file) in files {
        for base in [
            "https://shared.cloudflare.steamstatic.com/store_item_assets/steam/apps",
            "https://cdn.cloudflare.steamstatic.com/steam/apps",
        ] {
            let url = format!("{base}/{appid}/{file}");
            if let Some((bytes, ext)) = download(c, &url, None).await? {
                save(engine, g.id, kind, &bytes, &ext, &url)?;
                n += 1;
                break;
            }
        }
    }
    Ok(n)
}

async fn sgdb(engine: &Bonfire, c: &reqwest::Client, g: &Game, key: &str) -> Result<usize> {
    const API: &str = "https://www.steamgriddb.com/api/v2";
    let get = |url: String| {
        let c = c.clone();
        let key = key.to_string();
        async move {
            let resp = c.get(url).bearer_auth(key).send().await?;
            if resp.status() == reqwest::StatusCode::UNAUTHORIZED {
                return Err(Error::Unauthorized("SteamGridDB rejected the API key".into()));
            }
            Ok::<Value, Error>(resp.json().await.unwrap_or(Value::Null))
        }
    };
    let game_id = if let Some(appid) = g.steam_app_id {
        get(format!("{API}/games/steam/{appid}")).await?.pointer("/data/id").and_then(Value::as_i64)
    } else {
        let mut found = None;
        let terms = [g.title.clone(), sgdb_match::port::fallback_search_term(g.title.clone()).unwrap_or_default()];
        for term in terms.iter().filter(|t| !t.is_empty()) {
            let v = get(format!("{API}/search/autocomplete/{}", urlencode(term))).await?;
            let candidates: Vec<Value> = v
                .get("data")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|c| json!({"$object": "SgdbGame", "attrs": {"id": c.get("id"), "name": c.get("name"), "types": c.get("types").cloned().unwrap_or(json!([]))}}))
                .collect();
            if let Ok(Some(best)) =
                sgdb_match::port::select_best_candidate(Value::Array(candidates), g.title.clone(), None)
            {
                found = best.pointer("/attrs/id").and_then(Value::as_i64);
                break;
            }
        }
        found
    };
    let Some(sid) = game_id else { return Ok(0) };
    let mut n = 0;
    for (kind, path) in [
        ("grid", "grids/game/{}?dimensions=600x900"),
        ("hero", "heroes/game/{}"),
        ("logo", "logos/game/{}"),
        ("icon", "icons/game/{}"),
    ] {
        let v = get(format!("{API}/{}", path.replace("{}", &sid.to_string()))).await?;
        let Some(url) = v.pointer("/data/0/url").and_then(Value::as_str) else { continue };
        if let Some((bytes, ext)) = download(c, url, None).await? {
            save(engine, g.id, kind, &bytes, &ext, url)?;
            n += 1;
        }
    }
    Ok(n)
}

fn urlencode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// Fetch art for one game (replacing what is cached).
pub async fn fetch(engine: &Arc<Bonfire>, game_id: i64) -> Result<usize> {
    let g = engine.game(game_id)?;
    let cfg = engine.config();
    let c = client()?;
    let mut n = 0;
    if let Some(appid) = g.steam_app_id {
        n = steam_cdn(engine, &c, &g, appid).await?;
    }
    let key = cfg.art.steamgriddb_key.trim();
    if n < 2 && !key.is_empty() && g.launcher != "emulator" {
        n += sgdb(engine, &c, &g, key).await?;
    }
    if n > 0 {
        engine.emit(crate::events::Live::Game { id: game_id });
    }
    Ok(n)
}

/// Fetch art for every game that has none (rate-limited, best effort).
pub async fn fetch_missing(engine: &Arc<Bonfire>) {
    if !engine.config().art.enabled {
        return;
    }
    let Ok(games) = engine.games() else { return };
    for g in games.into_iter().filter(|g| !g.has_art && !g.hidden && g.launcher != "emulator") {
        if g.steam_app_id.is_none() && engine.config().art.steamgriddb_key.trim().is_empty() {
            continue;
        }
        if let Err(e) = fetch(engine, g.id).await {
            tracing::debug!("art for {}: {e}", g.title);
            if matches!(e, Error::Unauthorized(_)) {
                engine.log("warning", "art", None, &e.to_string(), json!({}));
                return;
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    }
}
