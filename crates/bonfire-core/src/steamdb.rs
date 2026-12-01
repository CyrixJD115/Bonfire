//! Steam's local app database (`appcache/appinfo.vdf`) and per-user config
//! (`userdata/<id>/config/localconfig.vdf`): SteamDB-style metadata offline, Steam's own
//! Auto-Cloud save rules (`ufs/savefiles`), and playtime.
//!
//! `appinfo.vdf` v29 layout (verified against a live Steam client): u32 magic
//! `0x07564429`, u32 universe, i64 offset of a string table; then entries
//! `{u32 appid, u32 size, u32 state, u32 updated, u64 token, [20] sha1, u32 change,
//! [20] binary sha1, binary KeyValues}` until appid 0. Binary KeyValues: type byte
//! (0 map, 1 string, 2 i32, 3 f32, 7 u64, 10 i64, 8/11 end), key = u32 index into the
//! string table (v29) or a NUL-terminated string (v28), then the value.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::{Map, Value};

use crate::model::{Origin, SaveCandidate};

/// Parse `appinfo.vdf` into `appid -> appinfo` JSON (only the parts Bonfire uses).
pub fn read_appinfo(path: &Path) -> Option<HashMap<u64, Value>> {
    let f = std::fs::read(path).ok()?;
    let u32_at = |p: usize| f.get(p..p + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let magic = u32_at(0)?;
    let v29 = magic == 0x0756_4429;
    if !v29 && magic != 0x0756_4428 {
        return None;
    }
    let mut strings: Vec<String> = Vec::new();
    let mut pos = 8;
    if v29 {
        let off = i64::from_le_bytes(f.get(8..16)?.try_into().ok()?) as usize;
        let n = u32_at(off)? as usize;
        let mut p = off + 4;
        for _ in 0..n {
            let end = p + f.get(p..)?.iter().position(|b| *b == 0)?;
            strings.push(String::from_utf8_lossy(&f[p..end]).into_owned());
            p = end + 1;
        }
        pos = 16;
    }
    let mut apps = HashMap::new();
    loop {
        let appid = u32_at(pos)?;
        if appid == 0 {
            break;
        }
        let size = u32_at(pos + 4)? as usize;
        let body = pos + 8 + 4 + 4 + 8 + 20 + 4 + 20;
        let mut p = body;
        if let Some(v) = read_kv(&f, &mut p, &strings, v29, 0) {
            let info = v.get("appinfo").cloned().unwrap_or(v);
            apps.insert(u64::from(appid), slim(info));
        }
        pos += 8 + size;
        if pos >= f.len() {
            break;
        }
    }
    Some(apps)
}

fn read_kv(f: &[u8], p: &mut usize, strings: &[String], v29: bool, depth: usize) -> Option<Value> {
    if depth > 32 {
        return None;
    }
    let mut out = Map::new();
    loop {
        let t = *f.get(*p)?;
        *p += 1;
        if t == 8 || t == 11 {
            return Some(Value::Object(out));
        }
        let key = if v29 {
            let i = u32::from_le_bytes(f.get(*p..*p + 4)?.try_into().ok()?) as usize;
            *p += 4;
            strings.get(i)?.clone()
        } else {
            let end = *p + f.get(*p..)?.iter().position(|b| *b == 0)?;
            let k = String::from_utf8_lossy(&f[*p..end]).into_owned();
            *p = end + 1;
            k
        };
        let val = match t {
            0 => read_kv(f, p, strings, v29, depth + 1)?,
            1 => {
                let end = *p + f.get(*p..)?.iter().position(|b| *b == 0)?;
                let s = String::from_utf8_lossy(&f[*p..end]).into_owned();
                *p = end + 1;
                Value::String(s)
            }
            2 => {
                let v = i32::from_le_bytes(f.get(*p..*p + 4)?.try_into().ok()?);
                *p += 4;
                Value::from(v)
            }
            3 => {
                let v = f32::from_le_bytes(f.get(*p..*p + 4)?.try_into().ok()?);
                *p += 4;
                Value::from(f64::from(v))
            }
            7 => {
                let v = u64::from_le_bytes(f.get(*p..*p + 8)?.try_into().ok()?);
                *p += 8;
                Value::from(v)
            }
            10 => {
                let v = i64::from_le_bytes(f.get(*p..*p + 8)?.try_into().ok()?);
                *p += 8;
                Value::from(v)
            }
            _ => return None,
        };
        out.insert(key, val);
    }
}

/// Keep `common`, `extended` and `ufs` (the rest is large and unused).
fn slim(v: Value) -> Value {
    let mut out = Map::new();
    for k in ["common", "extended", "ufs"] {
        if let Some(x) = v.get(k) {
            out.insert(k.into(), x.clone());
        }
    }
    Value::Object(out)
}

/// SteamDB-style facts about an app.
#[derive(Debug, Clone, Serialize, Default)]
pub struct SteamFacts {
    pub app_id: u64,
    pub name: String,
    pub kind: String,
    pub developer: String,
    pub publisher: String,
    pub release_date: Option<i64>,
    pub genres: Vec<String>,
    pub oslist: String,
    pub controller_support: String,
    pub deck_compatibility: Option<i64>,
    pub metacritic_score: Option<i64>,
    pub review_percentage: Option<i64>,
    /// Steam Cloud: the app declares cloud storage (quota/files) and Auto-Cloud rules.
    pub cloud_quota: Option<i64>,
    pub cloud_max_files: Option<i64>,
    pub cloud_rules: usize,
    pub cloud_ui_hidden: bool,
    pub has_steam_cloud_category: bool,
    pub homepage: String,
}

fn num(v: Option<&Value>) -> Option<i64> {
    match v? {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.parse().ok(),
        _ => None,
    }
}

fn text(v: Option<&Value>) -> String {
    v.and_then(Value::as_str).unwrap_or_default().to_string()
}

pub fn facts(app_id: u64, info: &Value) -> SteamFacts {
    let c = info.get("common");
    let e = info.get("extended");
    let u = info.get("ufs");
    let get = |o: Option<&Value>, k: &str| o.and_then(|x| x.get(k)).cloned();
    let genre_names = [
        (1, "Action"),
        (2, "Strategy"),
        (3, "RPG"),
        (4, "Casual"),
        (9, "Racing"),
        (18, "Sports"),
        (23, "Indie"),
        (25, "Adventure"),
        (28, "Simulation"),
        (29, "Massively Multiplayer"),
        (37, "Free to Play"),
        (70, "Early Access"),
    ];
    let genres = c
        .and_then(|c| c.get("genres"))
        .and_then(Value::as_object)
        .map(|g| {
            g.values()
                .filter_map(|v| num(Some(v)))
                .filter_map(|id| genre_names.iter().find(|(gid, _)| *gid == id).map(|(_, n)| (*n).to_string()))
                .collect()
        })
        .unwrap_or_default();
    let category = c.and_then(|c| c.get("category"));
    SteamFacts {
        app_id,
        name: text(get(c, "name").as_ref()),
        kind: text(get(c, "type").as_ref()),
        developer: text(get(e, "developer").as_ref()),
        publisher: text(get(e, "publisher").as_ref()),
        release_date: num(get(c, "steam_release_date").as_ref())
            .or_else(|| num(get(c, "original_release_date").as_ref())),
        genres,
        oslist: text(get(c, "oslist").as_ref()),
        controller_support: text(get(c, "controller_support").as_ref()),
        deck_compatibility: c.and_then(|c| c.pointer("/steam_deck_compatibility/category")).and_then(|v| num(Some(v))),
        metacritic_score: num(get(c, "metacritic_score").as_ref()),
        review_percentage: num(get(c, "review_percentage").as_ref()),
        cloud_quota: num(get(u, "quota").as_ref()),
        cloud_max_files: num(get(u, "maxnumfiles").as_ref()),
        cloud_rules: u.and_then(|u| u.get("savefiles")).and_then(Value::as_object).map_or(0, Map::len),
        cloud_ui_hidden: num(get(u, "hidecloudui").as_ref()) == Some(1),
        has_steam_cloud_category: category.is_some_and(|cat| cat.get("category_23").is_some()),
        homepage: text(get(e, "homepage").as_ref()),
    }
}

/// Where a Steam Auto-Cloud root lives for one evaluation context.
struct Roots {
    windows_user: Option<PathBuf>,
    prefix: Option<PathBuf>,
    install: Option<PathBuf>,
}

impl Roots {
    fn dir(&self, root: &str) -> Option<PathBuf> {
        let home = crate::paths::home;
        let xdg = |var: &str, d: &str| std::env::var_os(var).map_or_else(|| home().join(d), PathBuf::from);
        let win = |rel: &str| -> Option<PathBuf> {
            if cfg!(windows) {
                let p = home();
                Some(if rel.is_empty() { p } else { p.join(rel) })
            } else {
                self.windows_user.as_ref().map(|u| if rel.is_empty() { u.clone() } else { u.join(rel) })
            }
        };
        match root.to_ascii_lowercase().as_str() {
            "gameinstall" | "app install directory" => self.install.clone(),
            "winmydocuments" => win("Documents"),
            "winappdatalocal" => win("AppData/Local"),
            "winappdatalocallow" => win("AppData/LocalLow"),
            "winappdataroaming" => win("AppData/Roaming"),
            "winsavedgames" => win("Saved Games"),
            "windowshome" => win(""),
            "winprogramdata" => {
                if cfg!(windows) {
                    Some(PathBuf::from("C:/ProgramData"))
                } else {
                    self.prefix.as_ref().map(|p| p.join("drive_c/ProgramData"))
                }
            }
            "linuxhome" if cfg!(target_os = "linux") => Some(home()),
            "linuxxdgdatahome" if cfg!(target_os = "linux") => Some(xdg("XDG_DATA_HOME", ".local/share")),
            "linuxxdgconfighome" if cfg!(target_os = "linux") => Some(xdg("XDG_CONFIG_HOME", ".config")),
            "machome" if cfg!(target_os = "macos") => Some(home()),
            "macappsupport" if cfg!(target_os = "macos") => Some(home().join("Library/Application Support")),
            "macdocuments" if cfg!(target_os = "macos") => Some(home().join("Documents")),
            _ => None,
        }
    }
}

/// Save locations from Steam's Auto-Cloud rules (`ufs/savefiles` + `rootoverrides`), for the
/// game's Windows build inside its Proton prefix and for a native build on this OS.
pub fn autocloud_candidates(info: &Value, install: Option<&Path>, prefix: Option<&Path>) -> Vec<SaveCandidate> {
    let Some(rules) = info.pointer("/ufs/savefiles").and_then(Value::as_object) else { return Vec::new() };
    let overrides: Vec<&Value> =
        info.pointer("/ufs/rootoverrides").and_then(Value::as_object).map(|o| o.values().collect()).unwrap_or_default();
    let windows_user = prefix.map(|p| {
        pathres::port::resolve_wine_path(p.to_path_buf(), "%USERPROFILE%".into())
            .unwrap_or_else(|_| p.join("drive_c/users/steamuser"))
    });
    let roots = Roots { windows_user, prefix: prefix.map(Path::to_path_buf), install: install.map(Path::to_path_buf) };
    let host_os = if cfg!(windows) {
        "Windows"
    } else if cfg!(target_os = "macos") {
        "MacOS"
    } else {
        "Linux"
    };
    let mut out: Vec<SaveCandidate> = Vec::new();
    for rule in rules.values() {
        let root = text(rule.get("root"));
        let path = text(rule.get("path")).replace('\\', "/");
        let pattern = text(rule.get("pattern"));
        let recursive = num(rule.get("recursive")) == Some(1);
        let platforms: Vec<String> = rule
            .get("platforms")
            .and_then(Value::as_object)
            .map(|p| p.values().filter_map(Value::as_str).map(str::to_string).collect())
            .unwrap_or_default();
        let applies = |os: &str| platforms.is_empty() || platforms.iter().any(|p| p == os || p == "All");
        let mut contexts: Vec<(String, String)> = Vec::new();
        // The Windows build (Proton prefix, or a Windows host).
        if applies("Windows") && (prefix.is_some() || cfg!(windows)) {
            contexts.push((root.clone(), path.clone()));
        }
        // A native build: root overrides redirect Windows roots to this OS.
        if host_os != "Windows" && applies(host_os) {
            for o in &overrides {
                if text(o.get("root")).eq_ignore_ascii_case(&root) && text(o.get("os")) == host_os {
                    let new_root = text(o.get("useinstead"));
                    let add = text(o.get("addpath")).replace('\\', "/");
                    let new_path =
                        if add.is_empty() { path.clone() } else { format!("{}/{}", add.trim_end_matches('/'), path) };
                    contexts.push((new_root, new_path));
                }
            }
            if root.to_ascii_lowercase().starts_with("linux") || root.eq_ignore_ascii_case("gameinstall") {
                contexts.push((root.clone(), path.clone()));
            }
        }
        for (r, p) in contexts {
            let Some(base) = roots.dir(&r) else { continue };
            // Steam ids are numbers: `[0-9]*` keeps sibling files (GraphicsConfig.xml) out.
            let p = p.replace("{64BitSteamID}", "[0-9]*").replace("{Steam3AccountID}", "[0-9]*");
            let dir_pattern = if p.is_empty() {
                glob::Pattern::escape(&base.to_string_lossy())
            } else {
                format!("{}/{}", glob::Pattern::escape(&base.to_string_lossy()), p.trim_matches('/'))
            };
            // Whole folders, except at the install root (only the matching files there).
            let at_install = r.eq_ignore_ascii_case("gameinstall");
            let file_pattern = if pattern.is_empty() { "*".to_string() } else { pattern.clone() };
            let full = if at_install || p.is_empty() {
                format!("{dir_pattern}/{}{file_pattern}", if recursive { "**/" } else { "" })
            } else {
                dir_pattern
            };
            let opts = glob::MatchOptions {
                case_sensitive: r.to_ascii_lowercase().starts_with("linux"),
                ..Default::default()
            };
            for hit in glob::glob_with(&full, opts).into_iter().flatten().filter_map(Result::ok).take(200) {
                if !out.iter().any(|c| hit.starts_with(&c.path)) {
                    out.retain(|c| !c.path.starts_with(&hit));
                    out.push(SaveCandidate { path: hit, origin: Origin::SteamAutoCloud, tags: vec!["save".into()] });
                }
            }
        }
    }
    out
}

/// Text VDF (`localconfig.vdf`) as JSON (keys lower-cased).
pub fn parse_text_vdf(text: &str) -> Value {
    fn tokens(s: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut chars = s.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '"' => {
                    let mut t = String::new();
                    while let Some(c) = chars.next() {
                        match c {
                            '\\' => {
                                if let Some(n) = chars.next() {
                                    t.push(n);
                                }
                            }
                            '"' => break,
                            c => t.push(c),
                        }
                    }
                    out.push(t);
                }
                '{' | '}' => out.push(c.to_string()),
                '/' if chars.peek() == Some(&'/') => {
                    for c in chars.by_ref() {
                        if c == '\n' {
                            break;
                        }
                    }
                }
                _ => {}
            }
        }
        out
    }
    fn build(t: &[String], i: &mut usize, depth: usize) -> Value {
        let mut m = Map::new();
        while *i < t.len() && depth < 64 {
            let k = &t[*i];
            *i += 1;
            if k == "}" {
                break;
            }
            match t.get(*i).map(String::as_str) {
                Some("{") => {
                    *i += 1;
                    let v = build(t, i, depth + 1);
                    m.insert(k.to_lowercase(), v);
                }
                Some(v) => {
                    m.insert(k.to_lowercase(), Value::String(v.to_string()));
                    *i += 1;
                }
                None => break,
            }
        }
        Value::Object(m)
    }
    let t = tokens(text);
    let mut i = 0;
    build(&t, &mut i, 0)
}

/// `appid -> (minutes played, last played unix time)` from every Steam user's localconfig.
pub fn playtime(steam_roots: &[PathBuf]) -> HashMap<u64, (i64, i64)> {
    let mut out: HashMap<u64, (i64, i64)> = HashMap::new();
    for root in steam_roots {
        let Ok(users) = std::fs::read_dir(root.join("userdata")) else { continue };
        for u in users.filter_map(Result::ok) {
            let Ok(text) = std::fs::read_to_string(u.path().join("config/localconfig.vdf")) else { continue };
            let v = parse_text_vdf(&text);
            let Some(apps) = v.pointer("/userlocalconfigstore/software/valve/steam/apps").and_then(Value::as_object)
            else {
                continue;
            };
            for (id, a) in apps {
                let Ok(id) = id.parse::<u64>() else { continue };
                let minutes = num(a.get("playtime")).unwrap_or(0);
                let last = num(a.get("lastplayed")).unwrap_or(0);
                let e = out.entry(id).or_insert((0, 0));
                e.0 += minutes;
                e.1 = e.1.max(last);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn text_vdf() {
        let v = parse_text_vdf(r#""Root" { "Apps" { "620" { "Playtime" "125" "LastPlayed" "1700000000" } } }"#);
        assert_eq!(v.pointer("/root/apps/620/playtime").and_then(Value::as_str), Some("125"));
    }

    // Wine/Proton prefixes exist only on Linux and macOS; the gated `pathres` port resolves
    // their paths with POSIX rules (as the original did), so this case cannot occur on Windows.
    #[cfg(unix)]
    #[test]
    fn autocloud_in_prefix() {
        let t = tempfile::tempdir().unwrap();
        let prefix = t.path().join("pfx");
        let save = prefix.join("drive_c/users/steamuser/AppData/Roaming/EldenRing/76561190000000000");
        std::fs::create_dir_all(&save).unwrap();
        std::fs::write(save.join("ER0000.sl2"), b"x").unwrap();
        std::fs::write(save.parent().unwrap().join("GraphicsConfig.xml"), b"x").unwrap();
        let info = json!({"ufs": {"savefiles": {"0": {"root": "WinAppDataRoaming", "path": "EldenRing/{64BitSteamID}", "pattern": "ER0000.sl2", "platforms": {"1": "Windows"}}}}});
        let c = autocloud_candidates(&info, None, Some(&prefix));
        assert_eq!(c.len(), 1);
        assert!(crate::util::same_path(&c[0].path, &save), "{:?} is not {save:?}", c[0].path);
    }

    #[test]
    fn reads_live_appinfo_when_present() {
        let p = crate::paths::home().join(".local/share/Steam/appcache/appinfo.vdf");
        if p.exists() {
            let apps = read_appinfo(&p).expect("parse appinfo.vdf");
            assert!(!apps.is_empty());
        }
    }
}
