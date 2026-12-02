//! Bottles, standalone Legendary, Epic and GOG Galaxy on Windows, itch.io, and arbitrary
//! Wine prefixes (matched against the manifest by the folders that exist inside them).

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::{Found, existing_dirs, read_json};
use crate::config::Scan as ScanConfig;
use crate::ludusavi::Manifest;
use crate::model::{Detected, Launcher, Origin, SaveCandidate};
use crate::paths::{config_home, data_home, flatpak_home};

/// Games whose Windows saves exist inside `prefix`, by manifest lookup.
pub fn games_in_prefix(manifest: &Manifest, prefix: &Path, launcher: Launcher, key_ns: &str) -> Vec<Detected> {
    let user = pathres::port::resolve_wine_path(prefix.to_path_buf(), "%USERPROFILE%".into())
        .unwrap_or_else(|_| prefix.join("drive_c/users/steamuser"));
    let folders = [
        ("<winAppData>", user.join("AppData/Roaming")),
        ("<winLocalAppData>", user.join("AppData/Local")),
        ("<winLocalAppDataLow>", user.join("AppData/LocalLow")),
        ("<winDocuments>", user.join("Documents")),
        ("<winDocuments>", user.join("Documents/My Games")),
        ("<home>", user.join("Saved Games")),
    ];
    let mut names: Vec<String> = Vec::new();
    for (token, dir) in folders {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        let children: Vec<String> =
            rd.filter_map(Result::ok).map(|e| e.file_name().to_string_lossy().to_lowercase()).collect();
        for entry in &manifest.entries {
            if names.contains(&entry.name) || entry.alias.is_some() {
                continue;
            }
            let hit = entry.files.iter().any(|r| {
                let rest = r.path.strip_prefix(token).map(|s| s.trim_start_matches('/'));
                let rest = match (token, rest) {
                    ("<winDocuments>", Some(s)) if dir.ends_with("My Games") => s.strip_prefix("My Games/"),
                    ("<home>", Some(s)) => s.strip_prefix("Saved Games/"),
                    (_, r) => r,
                };
                rest.and_then(|s| s.split('/').next())
                    .is_some_and(|first| !first.contains(['*', '<']) && children.contains(&first.to_lowercase()))
            });
            if hit {
                names.push(entry.name.clone());
            }
        }
    }
    names
        .into_iter()
        .map(|name| Detected {
            key: format!("{key_ns}:{}", crate::util::slug(&name)),
            title: name.clone(),
            launcher: Some(launcher),
            platform: "windows".into(),
            wine_prefix: Some(prefix.to_path_buf()),
            manifest_name: Some(name),
            ..Detected::default()
        })
        .collect()
}

pub fn scan_wine_prefixes(cfg: &ScanConfig, manifest: &Manifest) -> Found {
    let mut found = Found::new(Launcher::Wine, true);
    for p in &cfg.extra_wine_prefixes {
        let prefix = crate::util::expand_tilde(Path::new(p));
        if !prefix.join("drive_c").is_dir() {
            continue;
        }
        found.root(&prefix);
        let ns = format!("wine:{}", crate::util::slug(&prefix.to_string_lossy()));
        found.games.extend(games_in_prefix(manifest, &prefix, Launcher::Wine, &ns));
    }
    found
}

pub fn scan_bottles() -> Found {
    let mut found = Found::new(Launcher::Bottles, true);
    let roots = existing_dirs([
        data_home().join("bottles/bottles"),
        flatpak_home("com.usebottles.bottles").join("data/bottles/bottles"),
    ]);
    for root in roots {
        found.root(&root);
        let Ok(rd) = std::fs::read_dir(&root) else { continue };
        for bottle in rd.filter_map(Result::ok).map(|e| e.path()).filter(|p| p.join("drive_c").is_dir()) {
            let bottle_name = bottle.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            // Programs the user added to the bottle.
            if let Ok(text) = std::fs::read_to_string(bottle.join("bottle.yml"))
                && let Ok(y) = serde_yaml_ng::from_str::<serde_yaml_ng::Value>(&text)
                && let Some(progs) = y.get("External_Programs").and_then(|v| v.as_mapping())
            {
                for (_, prog) in progs {
                    let Some(name) = prog.get("name").and_then(|v| v.as_str()) else { continue };
                    let install = prog.get("folder").or_else(|| prog.get("path")).and_then(|v| v.as_str()).map(|p| {
                        let p = PathBuf::from(p);
                        if p.extension().is_some() { p.parent().map(Path::to_path_buf).unwrap_or(p) } else { p }
                    });
                    found.games.push(Detected {
                        key: format!("bottles:{}:{}", crate::util::slug(&bottle_name), crate::util::slug(name)),
                        title: name.to_string(),
                        launcher: Some(Launcher::Bottles),
                        store_id: bottle_name.clone(),
                        platform: "windows".into(),
                        install_dir: install,
                        wine_prefix: Some(bottle.clone()),
                        ..Detected::default()
                    });
                }
            }
        }
    }
    found
}

pub fn scan_legendary() -> Found {
    let mut found = Found::new(Launcher::Legendary, true);
    let root = config_home().join("legendary");
    let Some(installed) = read_json(&root.join("installed.json")) else { return found };
    found.root(&root);
    let ini = std::fs::read_to_string(root.join("config.ini")).unwrap_or_default();
    let ini_value = |section: &str, key: &str| -> Option<String> {
        let mut in_section = false;
        for line in ini.lines() {
            let l = line.trim();
            if l.starts_with('[') {
                in_section = l.trim_matches(['[', ']']) == section;
            } else if in_section
                && let Some((k, v)) = l.split_once('=')
                && k.trim() == key
            {
                return Some(v.trim().to_string());
            }
        }
        None
    };
    for (app, info) in installed.as_object().into_iter().flatten() {
        let s = |k: &str| info.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
        let meta = read_json(&root.join(format!("metadata/{app}.json")));
        let cloud = meta
            .as_ref()
            .and_then(|m| m.pointer("/metadata/customAttributes/CloudSaveFolder/value"))
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| info.get("save_path").and_then(Value::as_str).map(str::to_string));
        let prefix = ini_value(app, "wine_prefix")
            .or_else(|| ini_value("default", "wine_prefix"))
            .map(|p| crate::util::expand_tilde(Path::new(&p)))
            .filter(|p| p.join("drive_c").is_dir());
        let mut saves = Vec::new();
        if let (Some(prefix), Some(folder)) = (&prefix, &cloud)
            && let Ok(Some(p)) = pathres::port::resolve_epic_save_path(prefix.clone(), Some(folder.clone()))
            && p.exists()
        {
            saves.push(SaveCandidate { path: p, origin: Origin::Launcher, tags: vec!["save".into()] });
        }
        let windows = !s("platform").eq_ignore_ascii_case("linux") && !s("platform").eq_ignore_ascii_case("mac");
        found.games.push(Detected {
            key: format!("legendary:{app}"),
            title: if s("title").is_empty() { app.clone() } else { s("title") },
            launcher: Some(Launcher::Legendary),
            store_id: app.clone(),
            platform: if windows { "windows".into() } else { crate::util::os_name().into() },
            install_dir: Some(PathBuf::from(s("install_path"))).filter(|p| !p.as_os_str().is_empty()),
            wine_prefix: if cfg!(windows) || !windows { None } else { prefix },
            saves,
            ..Detected::default()
        });
    }
    found
}

/// Where the Epic Games Launcher keeps its install manifests (`%ProgramData%`).
pub fn epic_manifest_dir() -> PathBuf {
    std::env::var_os("ProgramData")
        .filter(|v| !v.is_empty())
        .map_or_else(|| PathBuf::from("C:/ProgramData"), PathBuf::from)
        .join("Epic/EpicGamesLauncher/Data/Manifests")
}

pub fn scan_epic_windows() -> Found {
    let mut found = Found::new(Launcher::Epic, true);
    let dir = epic_manifest_dir();
    let Ok(rd) = std::fs::read_dir(&dir) else { return found };
    found.root(&dir);
    for item in rd.filter_map(Result::ok).map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "item")) {
        let Some(v) = read_json(&item) else { continue };
        let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
        if s("AppName").is_empty() || v.get("bIsApplication").and_then(Value::as_bool) == Some(false) {
            continue;
        }
        found.games.push(Detected {
            key: format!("epic:{}", s("AppName")),
            title: s("DisplayName"),
            launcher: Some(Launcher::Epic),
            store_id: s("AppName"),
            platform: "windows".into(),
            install_dir: Some(PathBuf::from(s("InstallLocation"))),
            ..Detected::default()
        });
    }
    found
}

/// GOG Galaxy's installed games (`HKLM\SOFTWARE\[WOW6432Node\]GOG.com\Games\<id>`).
pub fn scan_gog_windows() -> Found {
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut found = Found::new(Launcher::Gog, true);
    #[cfg(windows)]
    {
        use winreg::RegKey;
        use winreg::enums::HKEY_LOCAL_MACHINE;
        let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
        for root in [r"SOFTWARE\WOW6432Node\GOG.com\Games", r"SOFTWARE\GOG.com\Games"] {
            let Ok(games) = hklm.open_subkey(root) else { continue };
            found.status.detected = true;
            for sub in games.enum_keys().filter_map(std::result::Result::ok) {
                let Ok(k) = games.open_subkey(&sub) else { continue };
                let get = |name: &str| k.get_value::<String, _>(name).ok().filter(|v| !v.is_empty());
                let id = get("gameID").unwrap_or_else(|| sub.clone());
                let Some(name) = get("gameName") else { continue };
                if found.games.iter().any(|g| g.store_id == id) {
                    continue;
                }
                found.games.push(Detected {
                    key: format!("gog:{id}"),
                    title: name,
                    launcher: Some(Launcher::Gog),
                    store_id: id,
                    platform: "windows".into(),
                    install_dir: get("path").map(PathBuf::from),
                    ..Detected::default()
                });
            }
        }
    }
    found
}

pub fn scan_itch() -> Found {
    let mut found = Found::new(Launcher::Itch, true);
    let dbs = [config_home().join("itch/db/butler.db"), flatpak_home("io.itch.itch").join("config/itch/db/butler.db")];
    for db in dbs.iter().filter(|d| d.is_file()) {
        found.root(db);
        let Ok(conn) = rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY) else {
            continue;
        };
        let rows = conn
            .prepare(
                "SELECT g.id, g.title, il.path, c.install_folder_name FROM caves c
                 JOIN games g ON g.id = c.game_id JOIN install_locations il ON il.id = c.install_location_id",
            )
            .and_then(|mut st| {
                st.query_map([], |r| {
                    Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()
            });
        for (id, title, loc, folder) in rows.unwrap_or_default() {
            found.games.push(Detected {
                key: format!("itch:{id}"),
                title,
                launcher: Some(Launcher::Itch),
                store_id: id.to_string(),
                platform: crate::util::os_name().into(),
                install_dir: Some(Path::new(&loc).join(folder)),
                ..Detected::default()
            });
        }
    }
    found
}
