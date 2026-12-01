//! The Rust port of `bonfire_ref/heroic/` (Heroic Games Launcher scanning).
//!
//! Discovers Heroic configs (native and Flatpak), parses every `GamesConfig/*.json`
//! profile, looks titles and cloud-save folders up in Heroic's store caches
//! (legendary = Epic, gog, nile = Amazon) and resolves save folders inside each game's
//! Wine prefix through the `pathres` port.
//!
//! Python semantics kept (ADR-008): JSON object key order (`GamesConfig` takes its first
//! non-meta key), truthiness and `str()` of JSON values, `sorted(Path.rglob("*"))`
//! (ordered by path components), `pathlib` normalization of the strings it wraps.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

const HEROIC_FLATPAK_APP_ID: &str = "com.heroicgameslauncher.hgl";

/// Store-cache backend -> storefront label, in lookup order.
const STOREFRONTS: [(&str, &str); 3] = [("legendary", "epic"), ("gog", "gog"), ("nile", "amazon")];

const LEGENDARY_INSTALLED: &str = "legendaryConfig/legendary/installed.json";

/// Validated metadata from one Heroic `GamesConfig` profile.
#[derive(Debug, Clone)]
struct GameConfig {
    app_name: String,
    title: String,
    wine_prefix: Option<String>,
    wine_version: String,
    platform: String,
    storefront: String,
    config_file: String,
    cloud_save_folder: Value,
    cloud_saves_supported: bool,
}

// ---------------------------------------------------------------------------
// Python helpers
// ---------------------------------------------------------------------------

/// `str.isspace`.
fn py_isspace(c: char) -> bool {
    matches!(
        c,
        '\t'..='\r'
            | '\u{1c}'..='\u{1f}'
            | ' '
            | '\u{85}'
            | '\u{a0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200a}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202f}'
            | '\u{205f}'
            | '\u{3000}'
    )
}

fn py_strip(s: &str) -> &str {
    s.trim_matches(py_isspace)
}

/// Python truthiness of a JSON value.
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// `a or b` on JSON values.
fn or<'a>(a: &'a Value, b: &'a Value) -> &'a Value {
    if truthy(a) { a } else { b }
}

/// Python `repr` of a JSON value (inside containers).
fn py_repr(v: &Value) -> String {
    match v {
        Value::String(s) => format!("'{s}'"),
        other => py_str(other),
    }
}

/// Python `str()` of a JSON value.
fn py_str(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Number(n) if n.is_f64() => {
            let f = n.as_f64().unwrap_or(0.0);
            if f.fract() == 0.0 && f.abs() < 1e16 {
                format!("{f:.1}")
            } else {
                format!("{f}")
            }
        }
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        Value::Array(a) => format!("[{}]", a.iter().map(py_repr).collect::<Vec<_>>().join(", ")),
        Value::Object(o) => format!(
            "{{{}}}",
            o.iter()
                .map(|(k, v)| format!("'{k}': {}", py_repr(v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

fn py_type_name(v: &Value) -> &'static str {
    match v {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(n) if n.is_f64() => "float",
        Value::Number(_) => "int",
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
    }
}

/// `for item in value` over a JSON value: list items, dict keys, string characters.
fn py_iter(v: &Value) -> Result<Vec<Value>, String> {
    match v {
        Value::Array(a) => Ok(a.clone()),
        Value::Object(o) => Ok(o.keys().map(|k| Value::String(k.clone())).collect()),
        Value::String(s) => Ok(s.chars().map(|c| Value::String(c.to_string())).collect()),
        other => Err(format!(
            "TypeError: '{}' object is not iterable",
            py_type_name(other)
        )),
    }
}

/// `pathlib.PurePosixPath(s)` normalization.
fn pure_path(s: &str) -> String {
    let root = if s.starts_with("//") && !s.starts_with("///") {
        "//"
    } else if s.starts_with('/') {
        "/"
    } else {
        ""
    };
    let tail: Vec<&str> = s
        .split('/')
        .filter(|p| !p.is_empty() && *p != ".")
        .collect();
    let joined = format!("{root}{}", tail.join("/"));
    if joined.is_empty() {
        ".".into()
    } else {
        joined
    }
}

fn join(base: &str, rel: &str) -> String {
    if rel.starts_with('/') {
        pure_path(rel)
    } else {
        pure_path(&format!("{base}/{rel}"))
    }
}

fn home_dir() -> Option<String> {
    std::env::var("HOME")
        .ok()
        .or_else(|| passwd_home(&std::env::var("USER").ok()?))
}

fn passwd_home(name: &str) -> Option<String> {
    std::fs::read_to_string("/etc/passwd")
        .ok()?
        .lines()
        .find_map(|line| {
            let f: Vec<&str> = line.split(':').collect();
            (f.len() >= 6 && f[0] == name).then(|| f[5].to_string())
        })
}

/// `pathlib.Path(s).expanduser()`.
fn expanduser(s: &str) -> Result<String, String> {
    let p = pure_path(s);
    if !p.starts_with('~') {
        return Ok(p);
    }
    let (first, rest) = p.split_once('/').unwrap_or((&p, ""));
    let home = if first == "~" {
        home_dir()
    } else {
        passwd_home(&first[1..])
    };
    let home = home.ok_or("RuntimeError: Could not determine home directory.")?;
    Ok(pure_path(&format!("{home}/{rest}")))
}

fn is_dir(p: &str) -> bool {
    !p.contains('\0') && Path::new(p).is_dir()
}

fn is_file(p: &str) -> bool {
    !p.contains('\0') && Path::new(p).is_file()
}

fn exists(p: &str) -> bool {
    !p.contains('\0') && Path::new(p).exists()
}

/// `_load_json`: a JSON object, or `{}` on any read/parse failure or non-object payload.
fn load_json(path: &str) -> Result<Map<String, Value>, String> {
    let Ok(bytes) = std::fs::read(path) else {
        return Ok(Map::new());
    };
    let text = String::from_utf8(bytes).map_err(|e| {
        let pos = e.utf8_error().valid_up_to();
        let byte = e.as_bytes()[pos];
        format!("UnicodeDecodeError: 'utf-8' codec can't decode byte 0x{byte:02x} in position {pos}: invalid start byte")
    })?;
    match serde_json::from_str::<Value>(&text) {
        Ok(Value::Object(map)) => Ok(map),
        _ => Ok(Map::new()),
    }
}

/// Every file under `dir`, ordered like `sorted(dir.rglob("*"))` (by path components).
fn collect_files(dir: &str) -> Vec<String> {
    fn walk(dir: &Path, rel: &mut Vec<String>, out: &mut Vec<Vec<String>>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.filter_map(Result::ok) {
            let name = entry.file_name().to_string_lossy().into_owned();
            rel.push(name);
            out.push(rel.clone());
            let is_real_dir = entry.file_type().is_ok_and(|t| t.is_dir());
            if is_real_dir {
                walk(&entry.path(), rel, out);
            }
            rel.pop();
        }
    }
    let mut found: Vec<Vec<String>> = Vec::new();
    walk(Path::new(dir), &mut Vec::new(), &mut found);
    found.sort();
    found
        .into_iter()
        .map(|parts| join(dir, &parts.join("/")))
        .filter(|p| is_file(p))
        .collect()
}

fn path_value(p: Option<&String>) -> Value {
    p.map_or(Value::Null, |p| json!({"$path": p}))
}

// ---------------------------------------------------------------------------
// Discovery
// ---------------------------------------------------------------------------

/// Candidate Heroic config roots, most likely first (Flatpak, XDG config, XDG data).
fn heroic_config_candidates() -> Vec<String> {
    let home = home_dir().unwrap_or_default();
    let env_or = |var: &str, fallback: String| {
        std::env::var(var)
            .ok()
            .filter(|v| !v.is_empty())
            .unwrap_or(fallback)
    };
    let candidates = [
        format!("{home}/.var/app/{HEROIC_FLATPAK_APP_ID}/config/heroic"),
        format!(
            "{}/heroic",
            env_or("XDG_CONFIG_HOME", format!("{home}/.config"))
        ),
        format!(
            "{}/heroic",
            env_or("XDG_DATA_HOME", format!("{home}/.local/share"))
        ),
    ];
    let mut unique: Vec<String> = Vec::new();
    for c in candidates.iter().map(|c| pure_path(c)) {
        if !unique.contains(&c) {
            unique.push(c);
        }
    }
    unique
}

/// First candidate directory that actually contains a `GamesConfig` dir.
pub fn detect_heroic_config_dir() -> Result<Option<std::path::PathBuf>, String> {
    Ok(heroic_config_candidates()
        .into_iter()
        .find(|c| is_dir(&format!("{c}/GamesConfig")))
        .map(PathBuf::from))
}

fn parse_wine_prefix(value: Option<&Value>) -> Result<Option<String>, String> {
    match value {
        Some(Value::String(s)) if !py_strip(s).is_empty() => expanduser(py_strip(s)).map(Some),
        _ => Ok(None),
    }
}

fn parse_wine_version(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(s)) => py_strip(s).to_string(),
        Some(Value::Object(o)) => {
            let get = |k: &str| o.get(k).cloned().unwrap_or(Value::Null);
            let empty = Value::String(String::new());
            let (n, b, v) = (get("name"), get("bin"), get("version"));
            let name = or(or(&n, &b), &empty);
            let version = or(&v, &empty);
            if truthy(name) && truthy(version) {
                return py_strip(&format!("{} {}", py_str(name), py_str(version))).to_string();
            }
            py_strip(&py_str(or(or(name, version), &empty))).to_string()
        }
        _ => String::new(),
    }
}

struct Scanner {
    config_dir: String,
}

impl Scanner {
    fn cache(&self, rel: &str) -> Result<Map<String, Value>, String> {
        load_json(&format!("{}/{rel}", self.config_dir))
    }

    fn scan_configs(&self) -> Result<Vec<GameConfig>, String> {
        let games_dir = format!("{}/GamesConfig", self.config_dir);
        if !is_dir(&games_dir) {
            return Ok(Vec::new());
        }
        let mut names: Vec<String> = std::fs::read_dir(&games_dir)
            .map(|rd| {
                rd.filter_map(Result::ok)
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .filter(|n| n.ends_with(".json"))
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        let mut configs = Vec::new();
        for name in names {
            if let Some(cfg) = self.parse_config(&format!("{games_dir}/{name}"), &name)? {
                configs.push(cfg);
            }
        }
        Ok(configs)
    }

    fn parse_config(&self, path: &str, file_name: &str) -> Result<Option<GameConfig>, String> {
        let data = load_json(path)?;
        let Some((_, game_cfg)) = data
            .iter()
            .find(|(k, _)| *k != "version" && *k != "explicit")
        else {
            return Ok(None);
        };
        let Value::Object(game_cfg) = game_cfg else {
            return Ok(None);
        };
        let stem = file_name.rsplit_once('.').map_or(file_name, |(s, _)| s);
        let null = Value::Null;
        let field = |k: &str| game_cfg.get(k).unwrap_or(&null);
        let stem_value = Value::String(stem.to_string());
        let app_name = py_str(or(field("appName"), &stem_value));
        let wine_prefix = parse_wine_prefix(game_cfg.get("winePrefix"))?;
        let wine_version = parse_wine_version(game_cfg.get("wineVersion"));
        let windows = Value::String("Windows".into());
        let platform = py_str(or(field("platform"), &windows));

        let (title, mut cloud_save_folder, cloud_saves_supported, storefront) =
            self.lookup_metadata(&app_name)?;
        if cloud_save_folder.is_null() {
            let raw = or(field("cloud_save_folder"), field("saveFolder"));
            if let Value::String(s) = raw
                && !py_strip(s).is_empty()
            {
                cloud_save_folder = raw.clone();
            }
        }
        Ok(Some(GameConfig {
            title: if title.is_empty() {
                app_name.clone()
            } else {
                title
            },
            app_name,
            wine_prefix,
            wine_version,
            platform,
            storefront,
            config_file: path.to_string(),
            cloud_save_folder,
            cloud_saves_supported,
        }))
    }

    /// Title / cloud-save info / storefront from Heroic's store caches.
    fn lookup_metadata(&self, app_name: &str) -> Result<(String, Value, bool, String), String> {
        for (backend, storefront) in STOREFRONTS {
            let cache = self.cache(&format!("store_cache/{backend}_install_info.json"))?;
            let entry = match cache.get(app_name) {
                None | Some(Value::Null) => continue,
                Some(e) => e,
            };
            let empty = Value::Object(Map::new());
            let game_info = if entry.is_object() { entry } else { &empty };
            let Some(Value::Object(inner)) = game_info.get("game").or(Some(game_info)) else {
                continue;
            };
            let null = Value::Null;
            let empty_str = Value::String(String::new());
            let title = py_str(or(inner.get("title").unwrap_or(&null), &empty_str));
            let csf = inner
                .get("cloud_save_folder")
                .cloned()
                .unwrap_or(Value::Null);
            let css = truthy(
                inner
                    .get("cloud_saves_supported")
                    .unwrap_or(&Value::Bool(false)),
            );
            if !title.is_empty() || truthy(&csf) {
                return Ok((title, csf, css, storefront.to_string()));
            }
        }
        for (backend, storefront) in STOREFRONTS {
            let library = self.cache(&format!("store_cache/{backend}_library.json"))?;
            let items = py_iter(library.get("library").unwrap_or(&Value::Array(Vec::new())))?;
            for item in items {
                if let Value::Object(item) = &item
                    && item.get("app_name").and_then(Value::as_str) == Some(app_name)
                {
                    let empty_str = Value::String(String::new());
                    let title = py_str(or(item.get("title").unwrap_or(&Value::Null), &empty_str));
                    return Ok((title, Value::Null, false, storefront.to_string()));
                }
            }
        }
        Ok((String::new(), Value::Null, false, "sideloaded".into()))
    }

    fn save_suffix(&self, config: &GameConfig) -> Result<Option<Value>, String> {
        if truthy(&config.cloud_save_folder) {
            return Ok(Some(config.cloud_save_folder.clone()));
        }
        let installed = self.cache(LEGENDARY_INSTALLED)?;
        if let Some(Value::Object(entry)) = installed.get(&config.app_name)
            && let Some(Value::String(save_path)) = entry.get("save_path")
            && !py_strip(save_path).is_empty()
        {
            return Ok(Some(Value::String(save_path.clone())));
        }
        Ok(None)
    }

    fn resolve(prefix: &str, suffix: &Value) -> Result<String, String> {
        let Value::String(suffix) = suffix else {
            return Err(format!(
                "AttributeError: '{}' object has no attribute 'strip'",
                py_type_name(suffix)
            ));
        };
        let target = pathres::port::resolve_wine_save_path(PathBuf::from(prefix), suffix.clone())?;
        Ok(target.to_string_lossy().into_owned())
    }

    fn locate_save_dir(
        &self,
        config: &GameConfig,
    ) -> Result<(Option<String>, Vec<String>), String> {
        let Some(prefix) = &config.wine_prefix else {
            if truthy(&config.cloud_save_folder) {
                let Value::String(folder) = &config.cloud_save_folder else {
                    return Err(format!(
                        "TypeError: expected str, bytes or os.PathLike object, not {}",
                        py_type_name(&config.cloud_save_folder)
                    ));
                };
                let native = expanduser(folder)?;
                if is_dir(&native) {
                    let files = collect_files(&native);
                    return Ok((Some(native), files));
                }
            }
            return Ok((None, Vec::new()));
        };
        let Some(suffix) = self.save_suffix(config)? else {
            return Ok((None, Vec::new()));
        };
        let target = Self::resolve(prefix, &suffix)?;
        if is_file(&target) {
            let parent = Path::new(&target)
                .parent()
                .map(|p| p.to_string_lossy().into_owned());
            return Ok((parent, vec![target]));
        }
        if !is_dir(&target) {
            return Ok((None, Vec::new()));
        }
        let files = collect_files(&target);
        Ok((Some(target), files))
    }

    fn resolve_install_path(&self, config: &GameConfig) -> Result<Option<String>, String> {
        let installed = self.cache(LEGENDARY_INSTALLED)?;
        if let Some(Value::Object(entry)) = installed.get(&config.app_name)
            && let Some(raw) = entry.get("install_path").filter(|v| truthy(v))
        {
            let candidate = expanduser(&py_str(raw))?;
            if exists(&candidate) {
                return Ok(Some(candidate));
            }
        }
        let Some(prefix) = &config.wine_prefix else {
            return Ok(None);
        };
        let parent = Path::new(prefix)
            .parent()
            .map_or_else(|| prefix.clone(), |p| p.to_string_lossy().into_owned());
        let parent = if parent.is_empty() {
            ".".to_string()
        } else {
            parent
        };
        let Ok(entries) = std::fs::read_dir(&parent) else {
            return Ok(None);
        };
        for entry in entries.filter_map(Result::ok) {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name == config.app_name || name == config.title {
                return Ok(Some(join(&parent, &name)));
            }
        }
        Ok(None)
    }
}

/// `HeroicScanner(config_dir).scan_configs()` as dicts.
pub fn heroic_scan_configs(
    config_dir: std::path::PathBuf,
) -> Result<Vec<serde_json::Value>, String> {
    let scanner = Scanner {
        config_dir: pure_path(&config_dir.to_string_lossy()),
    };
    Ok(scanner
        .scan_configs()?
        .into_iter()
        .map(|c| {
            let native = c.wine_prefix.is_none() && c.platform.to_lowercase().contains("linux");
            json!({
                "app_name": c.app_name,
                "title": c.title,
                "wine_prefix": path_value(c.wine_prefix.as_ref()),
                "wine_version": c.wine_version,
                "platform": c.platform,
                "storefront": c.storefront,
                "config_file": {"$path": c.config_file},
                "cloud_save_folder": c.cloud_save_folder,
                "cloud_saves_supported": c.cloud_saves_supported,
                "is_native_linux": native,
            })
        })
        .collect())
}

/// `HeroicScanner(config_dir).resolve_save_targets()` as dicts.
pub fn heroic_resolve_save_targets(
    config_dir: std::path::PathBuf,
) -> Result<Vec<serde_json::Value>, String> {
    let scanner = Scanner {
        config_dir: pure_path(&config_dir.to_string_lossy()),
    };
    let mut targets = Vec::new();
    for config in scanner.scan_configs()? {
        let suffix = scanner.save_suffix(&config)?;
        let (Some(prefix), Some(suffix)) = (&config.wine_prefix, suffix) else {
            continue;
        };
        let target = Scanner::resolve(prefix, &suffix)?;
        targets.push(json!({
            "app_name": config.app_name,
            "title": config.title,
            "windows_suffix": suffix,
            "target_path": {"$path": target},
            "exists": exists(&target),
        }));
    }
    Ok(targets)
}

/// `HeroicScanner(config_dir).scan()`: games with located save files, as dicts.
pub fn heroic_scan(config_dir: std::path::PathBuf) -> Result<Vec<serde_json::Value>, String> {
    let scanner = Scanner {
        config_dir: pure_path(&config_dir.to_string_lossy()),
    };
    let mut games = Vec::new();
    for config in scanner.scan_configs()? {
        let (save_dir, files) = scanner.locate_save_dir(&config)?;
        let install_path = scanner.resolve_install_path(&config)?;
        let files: Vec<Value> = files.iter().map(|f| json!({"$path": f})).collect();
        games.push(json!({
            "app_name": config.app_name,
            "title": if config.title.is_empty() { config.app_name.clone() } else { config.title.clone() },
            "wine_prefix": path_value(config.wine_prefix.as_ref()),
            "platform": config.platform,
            "cloud_save_folder": config.cloud_save_folder,
            "cloud_saves_supported": config.cloud_saves_supported,
            "install_path": path_value(install_path.as_ref()),
            "save_dir": path_value(save_dir.as_ref()),
            "files": files,
            "wine_version": config.wine_version,
            "storefront": config.storefront,
        }));
    }
    Ok(games)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wine_version_forms() {
        assert_eq!(parse_wine_version(Some(&json!("  wine-9.0 "))), "wine-9.0");
        assert_eq!(
            parse_wine_version(Some(&json!({"name": "GE-Proton9", "version": "20"}))),
            "GE-Proton9 20"
        );
        assert_eq!(
            parse_wine_version(Some(&json!({"bin": "/usr/bin/wine"}))),
            "/usr/bin/wine"
        );
        assert_eq!(parse_wine_version(Some(&json!({"version": 8}))), "8");
        assert_eq!(parse_wine_version(Some(&json!(42))), "");
    }

    #[test]
    fn python_str_of_values() {
        assert_eq!(py_str(&json!(true)), "True");
        assert_eq!(py_str(&json!(1.0)), "1.0");
        assert_eq!(py_str(&json!([1, "a"])), "[1, 'a']");
    }
}
