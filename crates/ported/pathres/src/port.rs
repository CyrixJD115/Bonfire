//! The Rust port of `bonfire_ref/pathres/` (cross-platform save path resolution).
//!
//! Resolves Windows-flavoured save paths (`%APPDATA%`, `{AppData}`, `<winAppData>`, bare
//! suffixes, `C:\Users\...`) into host paths: on Linux they are routed into a game's
//! Wine/Proton prefix with the active Wine user detected from `drive_c/users/`; on Windows
//! they expand to the native known folders.
//!
//! Python semantics kept exactly (ADR-008): `pathlib.Path.resolve(strict=False)` is
//! `os.path.realpath` (symlinks resolved, missing tails kept lexically), `expanduser`
//! raises `RuntimeError` for an unknown `~user`, `str.lower()` is the full Unicode
//! mapping, `re.IGNORECASE` folds with the simple mapping plus `ſ`→s and `ı`→i.

#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

pub(crate) const DEFAULT_WINE_USER: &str = "steamuser";

/// Directories Wine creates inside `drive_c/users/` that never hold a player profile.
const WINE_SYSTEM_USER_DIRS: [&str; 3] = ["public", "all users", "public desktop"];

/// Placeholder segments standing in for a store-specific user id directory.
const STORE_USER_PARTS: [&str; 2] = ["<storeuserid>", "<steamid>"];

/// Token -> path inside the Wine prefix (`{user}` is the detected Wine user), in the
/// source's insertion order (ties in the longest-first sort keep this order).
const TOKEN_ANCHORS: [(&str, &str); 32] = [
    ("%appdata%", "drive_c/users/{user}/AppData/Roaming"),
    ("%localappdata%", "drive_c/users/{user}/AppData/Local"),
    ("%locallow%", "drive_c/users/{user}/AppData/LocalLow"),
    ("%userprofile%", "drive_c/users/{user}"),
    ("%home%", "drive_c/users/{user}"),
    ("%public%", "drive_c/users/Public"),
    ("%programdata%", "drive_c/ProgramData"),
    ("%windir%", "drive_c/windows"),
    ("%systemroot%", "drive_c/windows"),
    ("%documents%", "drive_c/users/{user}/Documents"),
    ("%savedgames%", "drive_c/users/{user}/Saved Games"),
    ("%desktop%", "drive_c/users/{user}/Desktop"),
    ("{appdata}", "drive_c/users/{user}/AppData/Roaming"),
    ("{localappdata}", "drive_c/users/{user}/AppData/Local"),
    ("{locallow}", "drive_c/users/{user}/AppData/LocalLow"),
    ("{userprofile}", "drive_c/users/{user}"),
    ("{home}", "drive_c/users/{user}"),
    ("{public}", "drive_c/users/Public"),
    ("{programdata}", "drive_c/ProgramData"),
    ("{documents}", "drive_c/users/{user}/Documents"),
    ("{savedgames}", "drive_c/users/{user}/Saved Games"),
    ("<winappdata>", "drive_c/users/{user}/AppData/Roaming"),
    ("<winlocalappdata>", "drive_c/users/{user}/AppData/Local"),
    ("<winlocallow>", "drive_c/users/{user}/AppData/LocalLow"),
    ("<userprofile>", "drive_c/users/{user}"),
    ("<home>", "drive_c/users/{user}"),
    ("<base>", "drive_c"),
    ("<programdata>", "drive_c/ProgramData"),
    ("<public>", "drive_c/users/Public"),
    ("<windocuments>", "drive_c/users/{user}/Documents"),
    ("<winsavedgames>", "drive_c/users/{user}/Saved Games"),
    ("<windesktop>", "drive_c/users/{user}/Desktop"),
];

/// A following Roaming/Local/LocalLow segment selects the AppData subfolder.
const APPDATA_SUBSEGMENTS: [(&str, &str); 3] = [
    ("roaming", "Roaming"),
    ("locallow", "LocalLow"),
    ("local", "Local"),
];

/// Leading "environment suffix" forms (case-insensitive literal prefixes; `saved ?games/`
/// is written out as its two spellings, `appdata/local(?!low)/` needs no lookahead because
/// a `/` follows).
const LEADING_ANCHORS: [(&str, &str); 7] = [
    ("appdata/roaming/", "AppData/Roaming"),
    ("appdata/local/", "AppData/Local"),
    ("appdata/locallow/", "AppData/LocalLow"),
    ("appdata/", "AppData/Roaming"),
    ("documents/", "Documents"),
    ("saved games/", "Saved Games"),
    ("savedgames/", "Saved Games"),
];

/// Known Folder GUIDs used when the plain names are not in the environment.
const WIN_KNOWN_FOLDER_GUIDS: [(&str, &str); 9] = [
    ("{3EB685DB-65F9-4CF6-A03A-E3EF65729F7D}", "APPDATA"),
    ("{F1B32785-6FBA-4FCF-9D55-7B8FD7A43110}", "LOCALAPPDATA"),
    ("{A520A1A4-1780-4FF6-BD18-167343C5AF16}", "LOCALLOW"),
    ("{5E6C858F-0E22-4760-9AFE-EA3317B67173}", "USERPROFILE"),
    ("{FDD39AD0-238F-46AF-ADB4-6C85480369C7}", "DOCUMENTS"),
    ("{4C5C32FF-BB9D-43B0-B5B4-2D72E54EAAA4}", "SAVEDGAMES"),
    ("{B4BFCC3A-DB2C-424C-B029-7FE99A87C641}", "DESKTOP"),
    ("{62AB5D82-FDC1-4DC3-A9DD-070D1D495D97}", "PROGRAMDATA"),
    ("{DFDF76A2-C82A-4D63-906A-5644AC457385}", "PUBLIC"),
];

/// Post-expansion cleanups for duplicated known-folder segments (case-insensitive).
const WIN_APPDATA_COLLAPSE: [(&str, &str); 5] = [
    ("appdata/roaming/roaming/", "AppData/Roaming/"),
    ("appdata/roaming/locallow/", "AppData/LocalLow/"),
    ("appdata/roaming/local/", "AppData/Local/"),
    ("appdata/local/locallow/", "AppData/LocalLow/"),
    ("appdata/local/local/", "AppData/Local/"),
];

// ---------------------------------------------------------------------------
// Python string helpers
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

/// `str.lower()`: the full Unicode mapping (Rust's `to_lowercase` matches, final sigma included).
fn py_lower(s: &str) -> String {
    s.to_lowercase()
}

/// The `re.IGNORECASE` (Unicode) comparison of one input char against a lowercase ASCII
/// pattern char: simple lowercase mapping, plus the `sre` equivalences `ı`~i and `ſ`~s.
fn re_ieq(c: char, p: char) -> bool {
    let lower = if c == '\u{130}' {
        'i'
    } else {
        let mut it = c.to_lowercase();
        match (it.next(), it.next()) {
            (Some(l), None) => l,
            _ => c,
        }
    };
    lower == p || (p == 'i' && c == '\u{131}') || (p == 's' && c == '\u{17f}')
}

/// Case-insensitive `re.match` of a literal ASCII prefix; returns the rest (char-sliced).
fn re_iprefix<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let mut chars = s.char_indices();
    for p in prefix.chars() {
        let (_, c) = chars.next()?;
        if !re_ieq(c, p) {
            return None;
        }
    }
    Some(chars.next().map_or("", |(i, _)| &s[i..]))
}

/// `s[n:]` with `n` counted in characters.
fn skip_chars(s: &str, n: usize) -> &str {
    s.char_indices().nth(n).map_or("", |(i, _)| &s[i..])
}

/// Normalize a path string: unify slashes, drop quotes and trailing slashes.
pub fn normalize_separators(path: String) -> Result<String, String> {
    let cleaned = path
        .trim_matches(py_isspace)
        .trim_matches('"')
        .trim_matches('\'');
    let mut out = String::with_capacity(cleaned.len());
    for c in cleaned.chars() {
        let c = if c == '\\' { '/' } else { c };
        if c == '/' && out.ends_with('/') {
            continue;
        }
        out.push(c);
    }
    if out.chars().count() > 1 {
        let trimmed = out.trim_end_matches('/').len();
        out.truncate(trimmed);
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Python filesystem semantics
// ---------------------------------------------------------------------------

#[derive(Debug)]
enum PyErr {
    Value(String),
    Runtime(String),
}

impl PyErr {
    fn into_message(self) -> String {
        match self {
            PyErr::Value(m) => format!("ValueError: {m}"),
            PyErr::Runtime(m) => format!("RuntimeError: {m}"),
        }
    }
}

fn path_str(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// A home directory from the password database (`pwd.getpwnam`).
fn getpwnam_home(name: &str) -> Option<String> {
    let passwd = std::fs::read_to_string("/etc/passwd").ok()?;
    passwd.lines().find_map(|line| {
        let fields: Vec<&str> = line.split(':').collect();
        (fields.len() >= 6 && fields[0] == name).then(|| fields[5].to_string())
    })
}

/// `pathlib.Path(s).expanduser()` on POSIX, as a string.
fn expanduser(s: &str) -> Result<String, PyErr> {
    if !s.starts_with('~') {
        return Ok(s.to_string());
    }
    let (first, rest) = s.split_once('/').map_or((s, ""), |(a, b)| (a, b));
    let home = if first == "~" {
        std::env::var("HOME")
            .ok()
            .or_else(|| std::env::var("USER").ok().and_then(|u| getpwnam_home(&u)))
    } else {
        getpwnam_home(&first[1..])
    };
    let Some(home) = home else {
        return Err(PyErr::Runtime("Could not determine home directory.".into()));
    };
    let home = home.trim_end_matches('/');
    let home = if home.is_empty() { "/" } else { home };
    Ok(if rest.is_empty() {
        home.to_string()
    } else {
        format!("{home}/{rest}")
    })
}

/// `os.path.realpath(path, strict=False)` (POSIX).
fn realpath(filename: &str) -> Result<String, PyErr> {
    if filename.contains('\0') {
        return Err(PyErr::Value(
            "lstat: embedded null character in path".into(),
        ));
    }
    let mut rest: Vec<Option<String>> = filename
        .split('/')
        .rev()
        .map(|s| Some(s.to_string()))
        .collect();
    let mut part_count = rest.len();
    let mut path = if filename.starts_with('/') {
        "/".to_string()
    } else {
        path_str(&std::env::current_dir().map_err(|e| PyErr::Value(e.to_string()))?)
    };
    let mut seen: HashMap<String, Option<String>> = HashMap::new();
    while part_count > 0 {
        let Some(item) = rest.pop() else { break };
        let Some(name) = item else {
            if let Some(Some(link)) = rest.pop() {
                seen.insert(link, Some(path.clone()));
            }
            continue;
        };
        part_count -= 1;
        if name.is_empty() || name == "." {
            continue;
        }
        if name == ".." {
            path = match path.rfind('/') {
                Some(0) | None => "/".to_string(),
                Some(i) => path[..i].to_string(),
            };
            continue;
        }
        let newpath = if path == "/" {
            format!("/{name}")
        } else {
            format!("{path}/{name}")
        };
        let is_link = std::fs::symlink_metadata(&newpath).map(|m| m.file_type().is_symlink());
        match is_link {
            Ok(true) => {}
            _ => {
                path = newpath;
                continue;
            }
        }
        if let Some(cached) = seen.get(&newpath) {
            path = cached.clone().unwrap_or_else(|| newpath.clone());
            continue;
        }
        let Ok(target) = std::fs::read_link(&newpath) else {
            path = newpath;
            continue;
        };
        let target = path_str(&target);
        if target.starts_with('/') {
            path = "/".to_string();
        }
        seen.insert(newpath.clone(), None);
        rest.push(Some(newpath));
        rest.push(None);
        let parts: Vec<Option<String>> = target
            .split('/')
            .rev()
            .map(|s| Some(s.to_string()))
            .collect();
        part_count += parts.len();
        rest.extend(parts);
    }
    Ok(path)
}

/// `_as_absolute`: `expanduser().resolve(strict=False)`.
fn as_absolute(path: &str) -> Result<String, PyErr> {
    realpath(&expanduser(path)?)
}

/// Names of the directories directly under `dir` (in `readdir` order, like `iterdir`).
fn child_dirs(dir: &str) -> Result<Vec<String>, PyErr> {
    if dir.contains('\0') {
        return Err(PyErr::Value(
            "scandir: embedded null character in path".into(),
        ));
    }
    let entries = std::fs::read_dir(dir).map_err(|e| PyErr::Value(format!("os: {e}")))?;
    Ok(entries
        .filter_map(Result::ok)
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect())
}

/// Detect the active Wine user folder inside `drive_c/users/`.
pub(crate) fn detect_wine_user(wine_prefix: &str) -> String {
    let Ok(entries) = child_dirs(&format!("{wine_prefix}/drive_c/users")) else {
        return DEFAULT_WINE_USER.to_string();
    };
    let profiles: Vec<&String> = entries
        .iter()
        .filter(|n| !WINE_SYSTEM_USER_DIRS.contains(&py_lower(n).as_str()))
        .collect();
    let by_lower: HashMap<String, &String> = profiles.iter().map(|n| (py_lower(n), *n)).collect();
    let user = std::env::var("USER").unwrap_or_default();
    for candidate in [DEFAULT_WINE_USER, "user", user.as_str()] {
        if let Some(found) = (!candidate.is_empty())
            .then(|| by_lower.get(&py_lower(candidate)))
            .flatten()
        {
            return (*found).clone();
        }
    }
    if profiles.len() == 1 {
        return profiles[0].clone();
    }
    DEFAULT_WINE_USER.to_string()
}

fn existing_user_dir(users_root: &str, name: &str) -> Option<String> {
    let entries = child_dirs(users_root).ok()?;
    if entries.iter().any(|e| e == name) {
        return Some(name.to_string());
    }
    let lowered = py_lower(name);
    entries.into_iter().find(|e| py_lower(e) == lowered)
}

/// `pathlib` parts of an absolute or relative path string.
fn parts(path: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if path.starts_with('/') {
        out.push("/".into());
    }
    out.extend(
        path.split('/')
            .filter(|p| !p.is_empty() && *p != ".")
            .map(str::to_string),
    );
    out
}

fn join_parts(parts: &[String]) -> String {
    match parts.split_first() {
        Some((first, rest)) if first == "/" => format!("/{}", rest.join("/")),
        _ => parts.join("/"),
    }
}

/// Replace `<storeUserId>`/`<steamId>` segments with the first child directory found.
fn substitute_store_user(path: String) -> String {
    let all = parts(&path);
    if !all
        .iter()
        .any(|p| STORE_USER_PARTS.contains(&py_lower(p).as_str()))
    {
        return path;
    }
    let mut out: Vec<String> = Vec::new();
    for part in all {
        if STORE_USER_PARTS.contains(&py_lower(&part).as_str()) {
            let parent = if out.is_empty() {
                path.clone()
            } else {
                join_parts(&out)
            };
            let mut dirs = child_dirs(&parent).unwrap_or_default();
            dirs.sort();
            out.push(dirs.into_iter().next().unwrap_or(part));
        } else {
            out.push(part);
        }
    }
    join_parts(&out)
}

/// `^users/([^/]+)(?:/(.*))?$` (IGNORECASE) on a path with no trailing newline.
fn users_match(value: &str) -> Option<(&str, &str)> {
    let rest = re_iprefix(value, "users/")?;
    let (name, tail) = rest.split_once('/').unwrap_or((rest, ""));
    if name.is_empty() || (rest.contains('/') && tail.contains('\n')) {
        return None;
    }
    Some((name, tail))
}

fn resolve_wine(prefix: &str, windows_path_or_suffix: &str) -> Result<String, PyErr> {
    let prefix = as_absolute(prefix)?;
    let raw = normalize_separators(windows_path_or_suffix.to_string()).map_err(PyErr::Value)?;
    if raw.is_empty() {
        return Ok(join_parts(&[prefix, "drive_c".into()]));
    }
    if raw.starts_with('~') {
        return as_absolute(&raw);
    }
    let wine_user = detect_wine_user(&prefix);
    let users_root = format!("{prefix}/drive_c/users");

    let mut anchor: Option<String> = None;
    let mut rest: &str = &raw;
    let lowered = py_lower(&raw);
    let mut tokens = TOKEN_ANCHORS;
    tokens.sort_by_key(|(t, _)| std::cmp::Reverse(t.len()));
    if let Some((token, target)) = tokens.iter().find(|(t, _)| lowered.starts_with(t)) {
        let mut a = (*target).to_string();
        rest = skip_chars(&raw, token.chars().count()).trim_start_matches('/');
        if a.contains("AppData/") {
            let lowered_rest = py_lower(rest);
            for (segment, subfolder) in APPDATA_SUBSEGMENTS {
                if lowered_rest.starts_with(&format!("{segment}/")) {
                    let head = &a[..a.find("AppData/").unwrap_or(0)];
                    a = format!("{head}AppData/{subfolder}");
                    rest = skip_chars(rest, segment.len() + 1);
                    break;
                }
            }
        }
        anchor = Some(a);
    }
    let mut chars = raw.chars();
    let is_drive =
        matches!((chars.next(), chars.next()), (Some(l), Some(':')) if l.is_ascii_alphabetic());
    if anchor.is_none() && is_drive {
        let after = raw[2..].trim_start_matches('/');
        if !after.contains('\n') {
            anchor = Some("drive_c".into());
            rest = after;
        }
    }
    if anchor.is_none() && raw.starts_with('/') {
        anchor = Some("drive_c".into());
        rest = raw.trim_start_matches('/');
    }

    let users_relative = |value: &str| -> Option<String> {
        let (name, tail) = users_match(value)?;
        let actual = existing_user_dir(&users_root, name).unwrap_or_else(|| {
            if WINE_SYSTEM_USER_DIRS.contains(&py_lower(name).as_str()) {
                "Public".to_string()
            } else {
                wine_user.clone()
            }
        });
        Some(if tail.is_empty() {
            format!("drive_c/users/{actual}")
        } else {
            format!("drive_c/users/{actual}/{tail}")
        })
    };

    let users_rel = if anchor.as_deref() == Some("drive_c") {
        users_relative(rest)
    } else {
        None
    };
    let with_tail = |base: String, tail: &str| {
        if tail.is_empty() {
            base
        } else {
            format!("{base}/{tail}")
        }
    };
    let rel = match (&anchor, users_rel) {
        (Some(_), Some(users_rel)) => users_rel,
        (Some(a), None) => with_tail(a.replace("{user}", &wine_user), rest),
        (None, _) => match users_relative(&raw) {
            Some(users_rel) => users_rel,
            None => LEADING_ANCHORS
                .iter()
                .find_map(|(pat, folder)| {
                    re_iprefix(&raw, pat)
                        .map(|tail| with_tail(format!("drive_c/users/{wine_user}/{folder}"), tail))
                })
                .unwrap_or_else(|| format!("drive_c/users/{wine_user}/{raw}")),
        },
    };
    let target = as_absolute(&format!("{prefix}/{rel}"))?;
    Ok(substitute_store_user(target))
}

/// Map a Windows path/token/suffix into a Wine or Proton prefix on Linux.
pub fn resolve_wine_path(
    wine_prefix: std::path::PathBuf,
    windows_path_or_suffix: String,
) -> Result<std::path::PathBuf, String> {
    resolve_wine(&path_str(&wine_prefix), &windows_path_or_suffix)
        .map(PathBuf::from)
        .map_err(PyErr::into_message)
}

/// Deterministic Windows-suffix translator (same as `resolve_wine_path`).
pub fn resolve_wine_save_path(
    wine_prefix: std::path::PathBuf,
    windows_suffix: String,
) -> Result<std::path::PathBuf, String> {
    resolve_wine_path(wine_prefix, windows_suffix)
}

// ---------------------------------------------------------------------------
// Windows host
// ---------------------------------------------------------------------------

/// Known-folder values for names missing from `env` (keys upper-case, GUIDs included).
fn win_fallback_env(env: &HashMap<String, String>) -> HashMap<String, String> {
    let get = |k: &str| env.get(k).filter(|v| !v.is_empty()).cloned();
    let system_drive = env
        .get("SystemDrive")
        .cloned()
        .unwrap_or_else(|| "C:".into());
    let username = get("USERNAME").unwrap_or_else(|| "user".into());
    let profile = get("USERPROFILE").unwrap_or_else(|| format!("{system_drive}/Users/{username}"));
    let mut f = HashMap::from([
        ("APPDATA".to_string(), format!("{profile}/AppData/Roaming")),
        ("LOCALAPPDATA".into(), format!("{profile}/AppData/Local")),
        ("LOCALLOW".into(), format!("{profile}/AppData/LocalLow")),
        (
            "PROGRAMDATA".into(),
            get("ProgramData").unwrap_or_else(|| format!("{system_drive}/ProgramData")),
        ),
        (
            "PUBLIC".into(),
            get("PUBLIC").unwrap_or_else(|| format!("{system_drive}/Users/Public")),
        ),
        ("DOCUMENTS".into(), format!("{profile}/Documents")),
        ("SAVEDGAMES".into(), format!("{profile}/Saved Games")),
        ("DESKTOP".into(), format!("{profile}/Desktop")),
    ]);
    f.insert("USERPROFILE".into(), profile);
    for (guid, name) in WIN_KNOWN_FOLDER_GUIDS {
        let value = f[name].clone();
        f.insert(guid.to_string(), value);
    }
    f
}

/// Resolve a Windows save path on a Windows host, expanding `%VAR%` through `env` and
/// falling back to Known Folder mappings for names that are not real variables.
pub(crate) fn resolve_windows_native(windows_path: &str, env: &HashMap<String, String>) -> PathBuf {
    let norm = |s: &str| normalize_separators(s.to_string()).unwrap_or_default();
    let raw = norm(windows_path);
    let fallbacks = win_fallback_env(env);
    let lookup = |name: &str| -> Option<String> {
        env.get(name)
            .or_else(|| env.get(&name.to_uppercase()))
            .or_else(|| {
                env.iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(name))
                    .map(|(_, v)| v)
            })
            .or_else(|| fallbacks.get(&name.to_uppercase()))
            .map(|v| norm(v))
    };
    // `%([^%/<>:]+)%` substitution.
    let mut expanded = String::with_capacity(raw.len());
    let mut rest = raw.as_str();
    while let Some(start) = rest.find('%') {
        expanded.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let end = after.find(['%', '/', '<', '>', ':']);
        match end {
            Some(end) if end > 0 && after[end..].starts_with('%') => {
                let name = &after[..end];
                expanded.push_str(&lookup(name).unwrap_or_else(|| format!("%{name}%")));
                rest = &after[end + 1..];
            }
            _ => {
                expanded.push('%');
                rest = after;
            }
        }
    }
    expanded.push_str(rest);
    let profile = fallbacks["USERPROFILE"].clone();
    if let Some(tail) = expanded.strip_prefix('~') {
        expanded = format!("{profile}{tail}");
    }
    for (pat, replacement) in WIN_APPDATA_COLLAPSE {
        let lower = expanded.to_ascii_lowercase();
        if let Some(i) = lower.find(pat) {
            expanded.replace_range(i..i + pat.len(), replacement);
        }
    }
    let mut c = expanded.chars();
    let is_drive = matches!((c.next(), c.next()), (Some(l), Some(':')) if l.is_ascii_alphabetic());
    if is_drive || expanded.starts_with("//") {
        return PathBuf::from(expanded);
    }
    for (pat, folder) in LEADING_ANCHORS {
        if let Some(tail) = re_iprefix(&expanded, pat) {
            let anchor = format!("{profile}/{folder}");
            return PathBuf::from(if tail.is_empty() {
                anchor
            } else {
                format!("{anchor}/{tail}")
            });
        }
    }
    if expanded.starts_with('/') {
        return PathBuf::from(expanded);
    }
    PathBuf::from(format!("{profile}/{expanded}"))
}

/// OS-aware router: native resolution on Windows, Wine routing on Linux.
pub fn resolve_save_path(
    windows_path: String,
    wine_prefix: Option<std::path::PathBuf>,
) -> Result<serde_json::Value, String> {
    let (source_os, target, is_wine) = if cfg!(windows) {
        let env: HashMap<String, String> = std::env::vars().collect();
        (
            "windows",
            resolve_windows_native(&windows_path, &env),
            false,
        )
    } else {
        let Some(prefix) = wine_prefix else {
            return Err(
                "ValueError: wine_prefix is required to resolve Windows save paths on a Linux host"
                    .into(),
            );
        };
        ("linux", resolve_wine_path(prefix, windows_path)?, true)
    };
    let exists = target.exists();
    let target_value: Value = json!({"$path": path_str(&target)});
    Ok(json!({
        "$object": "ResolvedSavePath",
        "attrs": {"source_os": source_os, "target_path": target_value, "is_wine": is_wine, "exists": exists}
    }))
}

/// Backward-compatible Epic `cloud_save_folder` resolver: `None` for empty input or
/// unusable prefixes instead of raising.
pub fn resolve_epic_save_path(
    wine_prefix: std::path::PathBuf,
    cloud_save_folder: Option<String>,
) -> Result<Option<std::path::PathBuf>, String> {
    let Some(folder) = cloud_save_folder.filter(|f| !f.is_empty()) else {
        return Ok(None);
    };
    match resolve_wine(&path_str(&wine_prefix), &folder) {
        Ok(p) => Ok(Some(PathBuf::from(p))),
        Err(PyErr::Value(_)) => Ok(None),
        Err(e @ PyErr::Runtime(_)) => Err(e.into_message()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env() -> HashMap<String, String> {
        HashMap::from([
            ("USERPROFILE".into(), "C:/Users/gamer".into()),
            ("USERNAME".into(), "gamer".into()),
            ("SystemDrive".into(), "C:".into()),
        ])
    }

    #[test]
    fn windows_native_forms() {
        let cases = [
            (
                "%APPDATA%/FakeGame",
                "C:/Users/gamer/AppData/Roaming/FakeGame",
            ),
            (
                "%LOCALAPPDATA%/FakeGame",
                "C:/Users/gamer/AppData/Local/FakeGame",
            ),
            (
                "%LOCALLOW%/FakeGame",
                "C:/Users/gamer/AppData/LocalLow/FakeGame",
            ),
            (
                "%USERPROFILE%/Documents/FakeGame",
                "C:/Users/gamer/Documents/FakeGame",
            ),
            ("%DOCUMENTS%/FakeGame", "C:/Users/gamer/Documents/FakeGame"),
            (
                "%SAVEDGAMES%/FakeGame",
                "C:/Users/gamer/Saved Games/FakeGame",
            ),
            ("%PROGRAMDATA%/FakeGame", "C:/ProgramData/FakeGame"),
            ("%PUBLIC%/FakeGame", "C:/Users/Public/FakeGame"),
            (
                "%APPDATA%/Roaming/FakeGame",
                "C:/Users/gamer/AppData/Roaming/FakeGame",
            ),
            (
                "%LOCALAPPDATA%/LocalLow/FakeGame",
                "C:/Users/gamer/AppData/LocalLow/FakeGame",
            ),
            (
                "AppData/LocalLow/FakeStudio/Game",
                "C:/Users/gamer/AppData/LocalLow/FakeStudio/Game",
            ),
            ("MyGame/Saves", "C:/Users/gamer/MyGame/Saves"),
            (
                "C:\\Users\\gamer\\AppData\\Roaming\\FakeGame",
                "C:/Users/gamer/AppData/Roaming/FakeGame",
            ),
            (
                "%{FDD39AD0-238F-46AF-ADB4-6C85480369C7}%/FakeGame",
                "C:/Users/gamer/Documents/FakeGame",
            ),
        ];
        for (raw, expected) in cases {
            assert_eq!(
                resolve_windows_native(raw, &env()),
                PathBuf::from(expected),
                "{raw}"
            );
        }
    }

    #[test]
    fn windows_native_sparse_env() {
        let env = HashMap::from([
            ("USERNAME".into(), "solo".into()),
            ("SystemDrive".into(), "D:".into()),
        ]);
        assert_eq!(
            resolve_windows_native("%APPDATA%/X", &env),
            PathBuf::from("D:/Users/solo/AppData/Roaming/X")
        );
    }

    #[test]
    fn separators() {
        assert_eq!(
            normalize_separators("C:\\\\\\Users\\\\John".into()).unwrap(),
            "C:/Users/John"
        );
        assert_eq!(normalize_separators("/".into()).unwrap(), "/");
        assert_eq!(
            normalize_separators("  \"AppData/Local/\"  ".into()).unwrap(),
            "AppData/Local"
        );
    }
}
