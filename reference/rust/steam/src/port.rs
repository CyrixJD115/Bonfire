//! The Rust port of `bonfire_ref/steam/` (Steam library folder and app manifest parsing).
//!
//! Python semantics kept (ADR-008): files are read with `errors="replace"` and universal
//! newlines, `re`'s `\s` is `str.isspace` and `\d` any decimal digit, `.` never matches
//! `\n`, `pathlib.Path(...)` normalizes the strings it is given.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use unicode_general_category::{GeneralCategory, get_general_category};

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

/// `Path.read_text(encoding="utf-8", errors="replace")`: lossy UTF-8, universal newlines.
fn read_text(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| {
        let kind = match e.kind() {
            std::io::ErrorKind::IsADirectory => "IsADirectoryError",
            std::io::ErrorKind::NotFound => "FileNotFoundError",
            std::io::ErrorKind::PermissionDenied => "PermissionError",
            _ => "OSError",
        };
        let errno = e.raw_os_error().unwrap_or(0);
        let msg = e.to_string();
        let msg = msg.split(" (os error").next().unwrap_or(&msg);
        format!("{kind}: [Errno {errno}] {msg}: '{}'", path.display())
    })?;
    Ok(String::from_utf8_lossy(&bytes)
        .replace("\r\n", "\n")
        .replace('\r', "\n"))
}

/// `pathlib.PurePosixPath(s)` normalization as a string.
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

/// `Path.exists()` (follows symlinks; `False` on any error).
fn py_exists(p: &str) -> bool {
    !p.contains('\0') && Path::new(p).exists()
}

/// Every non-overlapping match of `"<key>"\s+"(.*?)"`: the capture of each match.
/// `key_digits` makes the key `(\d+)` and returns `(key, value)` pairs' values.
fn quoted_pairs(text: &str, key: Option<&str>) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    'scan: while i < chars.len() {
        if chars[i] != '"' {
            i += 1;
            continue;
        }
        // Key.
        let mut j = i + 1;
        match key {
            Some(k) => {
                for kc in k.chars() {
                    if chars.get(j) != Some(&kc) {
                        i += 1;
                        continue 'scan;
                    }
                    j += 1;
                }
            }
            None => {
                let start = j;
                while chars
                    .get(j)
                    .is_some_and(|c| get_general_category(*c) == GeneralCategory::DecimalNumber)
                {
                    j += 1;
                }
                if j == start {
                    i += 1;
                    continue;
                }
            }
        }
        if chars.get(j) != Some(&'"') {
            i += 1;
            continue;
        }
        j += 1;
        let ws_start = j;
        while chars.get(j).is_some_and(|c| py_isspace(*c)) {
            j += 1;
        }
        // `\s+` is greedy but may give back characters; only the last one can be the `"`.
        if j == ws_start || chars.get(j) != Some(&'"') {
            i += 1;
            continue;
        }
        j += 1;
        let value_start = j;
        while chars.get(j).is_some_and(|c| *c != '"' && *c != '\n') {
            j += 1;
        }
        if chars.get(j) != Some(&'"') {
            i += 1;
            continue;
        }
        out.push(chars[value_start..j].iter().collect());
        i = j + 1;
    }
    out
}

/// Library folders listed in `steamapps/libraryfolders.vdf` that exist (or the root).
pub fn get_library_folders(
    steam_root: std::path::PathBuf,
) -> Result<Vec<std::path::PathBuf>, String> {
    let vdf_path = steam_root.join("steamapps").join("libraryfolders.vdf");
    if !vdf_path.exists() {
        return Ok(vec![steam_root]);
    }
    let text = read_text(&vdf_path)?;
    let existing = |values: Vec<String>| -> Vec<PathBuf> {
        values
            .iter()
            .map(|v| pure_path(v))
            .filter(|p| py_exists(p))
            .map(PathBuf::from)
            .collect()
    };
    let mut paths = existing(quoted_pairs(&text, Some("path")));
    if paths.is_empty() {
        paths = existing(quoted_pairs(&text, None));
    }
    if paths.is_empty() {
        paths.push(steam_root);
    }
    Ok(paths)
}

/// Installed apps from `steamapps/appmanifest_*.acf` (last `appid`/`name` of each file).
pub fn get_installed_games(
    steam_root_or_lib: std::path::PathBuf,
) -> Result<Vec<serde_json::Value>, String> {
    let apps_dir = steam_root_or_lib.join("steamapps");
    if !apps_dir.exists() {
        return Ok(Vec::new());
    }
    let mut manifests: Vec<String> = std::fs::read_dir(&apps_dir)
        .map(|rd| {
            rd.filter_map(Result::ok)
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n.starts_with("appmanifest_") && n.ends_with(".acf") && n.len() >= 16)
                .collect()
        })
        .unwrap_or_default();
    manifests.sort();
    let apps_dir_str = pure_path(&apps_dir.to_string_lossy());
    let mut games: Vec<Value> = Vec::new();
    for name in manifests {
        let text = read_text(&Path::new(&apps_dir_str).join(&name))?;
        let app_id = quoted_pairs(&text, Some("appid")).pop().unwrap_or_default();
        let game_name = quoted_pairs(&text, Some("name")).pop().unwrap_or_default();
        if app_id.is_empty() {
            continue;
        }
        let install_dir = if game_name.is_empty() {
            String::new()
        } else if game_name.starts_with('/') {
            pure_path(&game_name)
        } else {
            pure_path(&format!("{apps_dir_str}/common/{game_name}"))
        };
        games.push(json!({
            "steam_app_id": app_id,
            "name": game_name,
            "install_dir": install_dir,
        }));
    }
    Ok(games)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_quoted_pairs() {
        let text = "\"path\"\t\t\"/a/b\"\n\"1\"  \"/c\"\n\"path\" \"x\ny\"";
        assert_eq!(quoted_pairs(text, Some("path")), vec!["/a/b".to_string()]);
        assert_eq!(quoted_pairs(text, None), vec!["/c".to_string()]);
    }

    #[test]
    fn normalizes_paths_like_pathlib() {
        assert_eq!(pure_path("/a//b/./c/"), "/a/b/c");
        assert_eq!(pure_path("//srv/x"), "//srv/x");
        assert_eq!(pure_path(""), ".");
    }
}
