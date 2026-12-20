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
    let mut bytes = Vec::new();
    let mut resp = resp;
    while let Some(chunk) = resp.chunk().await? {
        if bytes.len() + chunk.len() > 10 * 1024 * 1024 {
            return Ok(None);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok((bytes.len() > 512).then(|| (bytes, ext.to_string())))
}

fn save(engine: &Bonfire, game_id: i64, kind: &str, bytes: &[u8], ext: &str, url: &str) -> Result<()> {
    let dir = engine.paths.art_dir().join(game_id.to_string());
    std::fs::create_dir_all(&dir)?;
    // Automatic downloads cannot replace an upload, even if the two finish concurrently.
    let mode = if url == "upload" || url.starts_with("picked:") { "picked" } else { "auto" };
    let path = dir.join(format!("{kind}.{mode}.{ext}"));
    let mut staged = tempfile::NamedTempFile::new_in(&dir)?;
    std::io::Write::write_all(&mut staged, bytes)?;
    staged.persist(&path).map_err(|e| e.error)?;
    engine.db.set_art(game_id, kind, &path.to_string_lossy(), url)
}

fn updated(engine: &Bonfire, g: &Game) {
    engine.emit(crate::events::Live::Artwork { id: g.id, user_id: g.user_id });
    engine.emit(crate::events::Live::Game { id: g.id });
}

// Steam stores square icons under a content hash next to the named library images.
fn local_steam(roots: &[std::path::PathBuf], appid: i64, file: &str) -> Option<(Vec<u8>, String)> {
    for root in roots {
        let dir = root.join("appcache/librarycache").join(appid.to_string());
        let path = if file == "icon" {
            let icon = std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path()).find(|p| {
                p.file_stem()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                    && p.extension().is_some_and(|e| e == "jpg" || e == "png")
            });
            let Some(icon) = icon else { continue };
            icon
        } else {
            dir.join(file)
        };
        if path.metadata().is_ok_and(|m| m.is_file() && m.len() <= 10 * 1024 * 1024)
            && let Ok(bytes) = std::fs::read(&path)
            && let Ok(ext) = image_type(&bytes)
        {
            return Some((bytes, ext.to_owned()));
        }
    }
    None
}

async fn steam_cdn(engine: &Bonfire, c: &reqwest::Client, g: &Game, appid: i64) -> Result<usize> {
    let files = [("grid", "library_600x900.jpg"), ("hero", "library_hero.jpg"), ("logo", "logo.png"), ("icon", "icon")];
    let mut n = 0;
    let roots = crate::scan::steam::roots(&engine.config().scan);
    for (kind, file) in files {
        if engine.db.picked_art(g.id, kind)? {
            continue;
        }
        if let Some((bytes, ext)) = local_steam(&roots, appid, file) {
            save(engine, g.id, kind, &bytes, &ext, "steam-cache")?;
            n += 1;
            continue;
        }
        if file == "icon" {
            continue;
        }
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
        if engine.db.picked_art(g.id, kind)? || (g.steam_app_id.is_some() && engine.db.art(g.id, kind)?.is_some()) {
            continue;
        }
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
    if (g.steam_app_id.is_none() || engine.db.art_kinds(g.id)?.len() < 4) && !key.is_empty() && g.launcher != "emulator"
    {
        n += sgdb(engine, &c, &g, key).await?;
    }
    if n > 0 {
        updated(engine, &g);
    }
    Ok(n)
}

/// Fetch art for every game that has none (rate-limited, best effort).
pub async fn fetch_missing(engine: &Arc<Bonfire>) {
    if !engine.config().art.enabled {
        return;
    }
    let Ok(games) = engine.games() else { return };
    for g in
        games.into_iter().filter(|g| !g.hidden && g.launcher != "emulator" && (!g.has_art || g.steam_app_id.is_some()))
    {
        if g.has_art
            && let Some(id) = g.steam_app_id
        {
            // Older versions used a wide Steam header for icons. Upgrade it from the
            // local cache without redownloading the rest of the library on every scan.
            let icon = engine.db.art(g.id, "icon").ok().flatten();
            if icon.as_ref().is_none_or(|p| !p.contains("icon.auto."))
                && !engine.db.picked_art(g.id, "icon").unwrap_or(true)
                && let Some((bytes, ext)) = local_steam(&crate::scan::steam::roots(&engine.config().scan), id, "icon")
                && save(engine, g.id, "icon", &bytes, &ext, "steam-cache").is_ok()
            {
                updated(engine, &g);
            }
            continue;
        }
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

// ---- the artwork picker -------------------------------------------------------------

/// One image to choose from.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Candidate {
    pub url: String,
    pub thumb: String,
    pub width: i64,
    pub height: i64,
    /// `steam` or `steamgriddb`.
    pub source: String,
    pub style: String,
    pub author: String,
}

/// Hosts art may be downloaded from (the picker never fetches arbitrary URLs).
pub fn allowed_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default().to_ascii_lowercase();
    if host.contains('@') || host.contains(':') {
        return false;
    }
    ["steamgriddb.com", "steamstatic.com", "akamaihd.net"]
        .iter()
        .any(|d| host == *d || host.ends_with(&format!(".{d}")))
}

fn sgdb_key(engine: &Bonfire) -> Result<String> {
    let key = engine.config().art.steamgriddb_key.trim().to_string();
    if key.is_empty() {
        return Err(Error::invalid("add a SteamGridDB API key in Settings → Artwork to browse more art"));
    }
    Ok(key)
}

async fn sgdb_get(c: &reqwest::Client, key: &str, path: &str) -> Result<Value> {
    let resp = c.get(format!("https://www.steamgriddb.com/api/v2/{path}")).bearer_auth(key).send().await?;
    if resp.status() == reqwest::StatusCode::UNAUTHORIZED {
        return Err(Error::Unauthorized("SteamGridDB rejected the API key".into()));
    }
    Ok(resp.json().await.unwrap_or(Value::Null))
}

/// SteamGridDB games matching a title (to pick the right game when the match was wrong).
pub async fn search(engine: &Bonfire, query: &str) -> Result<Vec<Value>> {
    let key = sgdb_key(engine)?;
    let c = client()?;
    let v = sgdb_get(&c, &key, &format!("search/autocomplete/{}", urlencode(query.trim()))).await?;
    Ok(v.get("data")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|g| json!({"id": g.get("id"), "name": g.get("name"), "release_date": g.get("release_date"), "verified": g.get("verified")}))
        .collect())
}

/// Images of one kind to choose from: Steam's own (Steam games) and SteamGridDB's (with a
/// key). `sgdb_game` picks a SteamGridDB game other than the automatic match.
pub async fn candidates(engine: &Bonfire, game_id: i64, kind: &str, sgdb_game: Option<i64>) -> Result<Vec<Candidate>> {
    if !KINDS.contains(&kind) {
        return Err(Error::invalid("kind must be grid, hero, logo or icon"));
    }
    let g = engine.game(game_id)?;
    let c = client()?;
    let mut out = Vec::new();
    if let Some(appid) = g.steam_app_id
        && kind != "icon"
    {
        let file = match kind {
            "grid" => "library_600x900.jpg",
            "hero" => "library_hero.jpg",
            "logo" => "logo.png",
            _ => unreachable!(),
        };
        let url = format!("https://shared.cloudflare.steamstatic.com/store_item_assets/steam/apps/{appid}/{file}");
        out.push(Candidate {
            thumb: url.clone(),
            url,
            width: 0,
            height: 0,
            source: "steam".into(),
            style: "official".into(),
            author: "Steam".into(),
        });
    }
    let Ok(key) = sgdb_key(engine) else { return Ok(out) };
    let sid = match sgdb_game {
        Some(id) => Some(id),
        None => match g.steam_app_id {
            Some(appid) => {
                sgdb_get(&c, &key, &format!("games/steam/{appid}")).await?.pointer("/data/id").and_then(Value::as_i64)
            }
            None => search(engine, &g.title).await?.first().and_then(|v| v.get("id")).and_then(Value::as_i64),
        },
    };
    let Some(sid) = sid else { return Ok(out) };
    let path = match kind {
        "grid" => format!("grids/game/{sid}?dimensions=600x900,342x482,660x930&limit=50"),
        "hero" => format!("heroes/game/{sid}?limit=50"),
        "logo" => format!("logos/game/{sid}?limit=50"),
        _ => format!("icons/game/{sid}?limit=50"),
    };
    let v = sgdb_get(&c, &key, &path).await?;
    for item in v.get("data").and_then(Value::as_array).into_iter().flatten() {
        let s = |k: &str| item.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
        let url = s("url");
        if !allowed_url(&url) {
            continue;
        }
        out.push(Candidate {
            thumb: if s("thumb").is_empty() { url.clone() } else { s("thumb") },
            url,
            width: item.get("width").and_then(Value::as_i64).unwrap_or(0),
            height: item.get("height").and_then(Value::as_i64).unwrap_or(0),
            source: "steamgriddb".into(),
            style: s("style"),
            author: item.pointer("/author/name").and_then(Value::as_str).unwrap_or_default().to_string(),
        });
    }
    Ok(out)
}

/// Use this image (from the picker) for a game.
pub async fn choose(engine: &Bonfire, game_id: i64, kind: &str, url: &str) -> Result<()> {
    if !KINDS.contains(&kind) {
        return Err(Error::invalid("kind must be grid, hero, logo or icon"));
    }
    if !allowed_url(url) {
        return Err(Error::invalid("art can only come from Steam or SteamGridDB"));
    }
    let g = engine.game(game_id)?;
    let c = client()?;
    let (bytes, ext) =
        download(&c, url, None).await?.ok_or_else(|| Error::other("that image could not be downloaded"))?;
    save(engine, game_id, kind, &bytes, &ext, &format!("picked:{url}"))?;
    updated(engine, &g);
    Ok(())
}

/// Use your own image (PNG, JPEG or WebP, up to 10 MiB).
pub fn upload(engine: &Bonfire, game_id: i64, kind: &str, bytes: &[u8]) -> Result<()> {
    if !KINDS.contains(&kind) {
        return Err(Error::invalid("kind must be grid, hero, logo or icon"));
    }
    if bytes.len() > 10 * 1024 * 1024 {
        return Err(Error::invalid("the image is larger than 10 MiB"));
    }
    let ext = image_type(bytes)?;
    let g = engine.game(game_id)?;
    save(engine, game_id, kind, bytes, ext, "upload")?;
    updated(engine, &g);
    Ok(())
}

fn image_type(bytes: &[u8]) -> Result<&'static str> {
    let ext = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "png"
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        "jpg"
    } else if bytes.len() > 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        "webp"
    } else {
        return Err(Error::invalid("use a PNG, JPEG or WebP image"));
    };
    Ok(ext)
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_known_art_hosts() {
        use super::allowed_url;
        assert!(allowed_url("https://cdn2.steamgriddb.com/grid/abc.png"));
        assert!(allowed_url("https://shared.cloudflare.steamstatic.com/x.jpg"));
        assert!(!allowed_url("http://cdn2.steamgriddb.com/grid/abc.png"));
        assert!(!allowed_url("https://evil.com/steamgriddb.com/x.png"));
        assert!(!allowed_url("https://steamgriddb.com.evil.com/x.png"));
        assert!(!allowed_url("https://user@steamgriddb.com/x.png"));
        assert!(!allowed_url("https://127.0.0.1:8080/x.png"));
    }
}
