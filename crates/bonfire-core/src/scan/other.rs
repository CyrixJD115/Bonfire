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
        for folder in [info.get("save_path").and_then(Value::as_str), cloud.as_deref()].into_iter().flatten() {
            if let Some(candidate) = launcher_save(folder, prefix.as_deref()) {
                super::add_candidate(&mut saves, candidate);
            }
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

/// Explicit launcher save paths can name a single file, a native directory,
/// or a Windows folder relative to the actual Wine or Proton prefix.
pub(super) fn launcher_save(folder: &str, prefix: Option<&Path>) -> Option<SaveCandidate> {
    let folder = folder.trim();
    if folder.is_empty() {
        return None;
    }
    let native = crate::util::expand_tilde(Path::new(folder));
    let path = if native.is_absolute() && native.exists() {
        native
    } else if let Some(prefix) = prefix {
        pathres::port::resolve_epic_save_path(prefix.to_owned(), Some(folder.to_owned())).ok()??
    } else if cfg!(windows) {
        let v = pathres::port::resolve_save_path(folder.to_owned(), None).ok()?;
        PathBuf::from(v.pointer("/attrs/target_path/$path")?.as_str()?)
    } else {
        return None;
    };
    (path.is_absolute() && path.exists() && path.parent().is_some()).then(|| SaveCandidate {
        path,
        origin: Origin::Launcher,
        tags: vec!["save".into()],
    })
}

/// Where the Epic Games Launcher keeps its install manifests (`%ProgramData%`).
pub fn epic_manifest_dir() -> PathBuf {
    std::env::var_os("ProgramData")
        .filter(|v| !v.is_empty())
        .map_or_else(|| PathBuf::from("C:/ProgramData"), PathBuf::from)
        .join("Epic/EpicGamesLauncher/Data/Manifests")
}

pub fn scan_epic_windows() -> Found {
    scan_epic(&ScanConfig::default())
}

pub fn scan_epic(cfg: &ScanConfig) -> Found {
    let mut found = Found::new(Launcher::Epic, true);
    for dir in std::iter::once(epic_manifest_dir()).chain(super::extra_paths(&cfg.extra_epic_roots)) {
        epic_dir(&mut found, &dir, None);
    }
    for prefix in super::extra_paths(&cfg.extra_wine_prefixes) {
        let dir = prefix.join("drive_c/ProgramData/Epic/EpicGamesLauncher/Data/Manifests");
        epic_dir(&mut found, &dir, Some(&prefix));
    }
    found
}

fn epic_dir(found: &mut Found, dir: &Path, prefix: Option<&Path>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    found.root(dir);
    for item in rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("item")))
    {
        let Some(v) = read_json(&item) else {
            found.status.error = Some(format!("Cannot read Epic manifest {}", item.display()));
            continue;
        };
        let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().trim();
        let app = s("AppName");
        if app.is_empty()
            || v["bIsApplication"] == false
            || v["bIsIncompleteInstall"] == true
            || v["bIsDLC"] == true
            || (!s("MainGameAppName").is_empty() && s("MainGameAppName") != app)
        {
            continue;
        }
        let raw = s("InstallLocation");
        let install = if let Some(prefix) = prefix {
            pathres::port::resolve_wine_path(prefix.to_owned(), raw.to_owned()).ok()
        } else {
            Some(PathBuf::from(raw))
        };
        if raw.is_empty() {
            continue;
        }
        let mut saves = Vec::new();
        if let Some(save) = launcher_save(s("CloudSaveFolder"), prefix) {
            saves.push(save);
        }
        found.games.push(Detected {
            key: format!("epic:{app}"),
            title: if s("DisplayName").is_empty() { app } else { s("DisplayName") }.into(),
            launcher: Some(Launcher::Epic),
            store_id: app.into(),
            platform: "windows".into(),
            install_dir: install.filter(|p| p.is_absolute()),
            wine_prefix: prefix.map(Path::to_owned),
            saves,
            ..Default::default()
        });
    }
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

/// Instance worlds only. Do not copy auth stores, mods, binaries or the launcher cache.
pub fn scan_minecraft() -> Found {
    let mut found = Found::new(Launcher::Minecraft, true);
    let home = crate::paths::home();
    let mut instances = vec![
        ("Vanilla".to_owned(), home.join(".minecraft")),
        ("Vanilla".to_owned(), config_home().join(".minecraft")),
        ("Vanilla".to_owned(), home.join("Library/Application Support/minecraft")),
    ];
    for root in existing_dirs([
        data_home().join("PrismLauncher/instances"),
        config_home().join("PrismLauncher/instances"),
        flatpak_home("org.prismlauncher.PrismLauncher").join("data/PrismLauncher/instances"),
        data_home().join("multimc/instances"),
        data_home().join("PolyMC/instances"),
        home.join("curseforge/minecraft/Instances"),
        config_home().join("ModrinthApp/profiles"),
    ]) {
        for entry in std::fs::read_dir(root).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            for sub in ["minecraft", ".minecraft", ""] {
                let dir = entry.path().join(sub);
                if dir.join("saves").is_dir() {
                    instances.push((name, dir));
                    break;
                }
            }
        }
    }
    minecraft_worlds(&mut found, instances);
    found
}

fn minecraft_worlds(found: &mut Found, instances: Vec<(String, PathBuf)>) {
    for (name, dir) in instances {
        let saves = dir.join("saves");
        if !std::fs::read_dir(&saves).into_iter().flatten().flatten().any(|e| e.path().join("level.dat").is_file()) {
            continue;
        }
        found.root(&saves);
        found.games.push(Detected {
            key: format!("minecraft:{}", crate::util::slug(&name)),
            title: format!("Minecraft · {name}"),
            launcher: Some(Launcher::Minecraft),
            platform: crate::util::os_name().into(),
            install_dir: Some(dir),
            exclude: vec!["*/session.lock".into()],
            saves: vec![SaveCandidate { path: saves, origin: Origin::Launcher, tags: vec!["save".into()] }],
            ..Default::default()
        });
    }
}

#[test]
fn only_minecraft_profiles_with_worlds() {
    let tmp = tempfile::tempdir().unwrap();
    let world = tmp.path().join("saves/world");
    std::fs::create_dir_all(&world).unwrap();
    let mut found = Found::new(Launcher::Minecraft, true);
    let profile = || vec![("Prism 1".into(), tmp.path().to_owned())];
    minecraft_worlds(&mut found, profile());
    assert!(found.games.is_empty());
    std::fs::write(world.join("level.dat"), b"world").unwrap();
    minecraft_worlds(&mut found, profile());
    assert_eq!(found.games.len(), 1);
    assert_eq!(found.games[0].saves[0].path, tmp.path().join("saves"));
}

pub fn scan_itch(cfg: &ScanConfig) -> Found {
    let mut found = Found::new(Launcher::Itch, true);
    let mut roots = vec![
        config_home().join("itch"),
        data_home().join("itch"),
        crate::paths::data_local_home().join("itch"),
        flatpak_home("io.itch.itch").join("config/itch"),
        flatpak_home("io.itch.itch").join("data/itch"),
    ];
    roots.extend(super::extra_paths(&cfg.extra_itch_roots));
    for root in existing_dirs(roots) {
        for db in [root.join("db/butler.db"), root.join("butler.db")].iter().filter(|p| p.is_file()) {
            found.root(db);
            if let Err(e) = itch_db(&mut found, db) {
                found.status.error = Some(format!("{}: {e}", db.display()));
            }
        }
    }
    found
}

fn itch_db(found: &mut Found, db: &Path) -> rusqlite::Result<()> {
    let conn = rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut statement = conn.prepare(
        "SELECT g.id, g.title, il.path, c.install_folder_name FROM caves c
         JOIN games g ON g.id = c.game_id JOIN install_locations il ON il.id = c.install_location_id",
    )?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let (Ok(id), Ok(title), Ok(loc), Ok(folder)) =
            (row.get::<_, i64>(0), row.get::<_, String>(1), row.get::<_, String>(2), row.get::<_, String>(3))
        else {
            continue;
        };
        if folder.is_empty() || !Path::new(&folder).components().all(|c| matches!(c, std::path::Component::Normal(_))) {
            continue;
        }
        let install = crate::util::expand_tilde(Path::new(&loc)).join(folder);
        if !install.is_absolute() {
            continue;
        }
        // Local Ren'Py, RPG Maker and portable games often keep progress under the game.
        let candidates = ["game/saves", "www/save", "saves", "Saves", "Saved/SaveGames"]
            .iter()
            .map(|d| install.join(d))
            .filter(|p| !p.is_symlink());
        let saves = super::existing_dirs(candidates)
            .into_iter()
            .map(|path| SaveCandidate { path, origin: Origin::Launcher, tags: vec!["save".into()] })
            .collect();
        found.games.push(Detected {
            key: format!("itch:{id}"),
            title,
            launcher: Some(Launcher::Itch),
            store_id: id.to_string(),
            platform: crate::util::os_name().into(),
            install_dir: Some(install),
            saves,
            ..Default::default()
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn itch_skips_bad_records_and_finds_local_saves() {
        let t = tempfile::tempdir().unwrap();
        let db = t.path().join("butler.db");
        let c = rusqlite::Connection::open(&db).unwrap();
        c.execute_batch(
            "CREATE TABLE games(id INTEGER, title TEXT);
                         CREATE TABLE install_locations(id INTEGER,path TEXT);
                         CREATE TABLE caves(game_id INTEGER,install_location_id INTEGER,install_folder_name TEXT);
                         INSERT INTO games VALUES(1,'Novel'),(2,'Bad');
                         INSERT INTO caves VALUES(2,1,NULL),(1,1,'novel');",
        )
        .unwrap();
        c.execute("INSERT INTO install_locations VALUES(1,?1)", [t.path().to_str().unwrap()]).unwrap();
        std::fs::create_dir_all(t.path().join("novel/game/saves")).unwrap();
        let mut f = Found::new(Launcher::Itch, true);
        itch_db(&mut f, &db).unwrap();
        assert_eq!(f.games.len(), 1);
        assert!(f.games[0].saves[0].path.ends_with("novel/game/saves"));
    }

    #[test]
    fn epic_skips_partial_installs_and_dlc() {
        let t = tempfile::tempdir().unwrap();
        for (name, partial, dlc) in [("base", false, false), ("unfinished", true, false), ("addon", false, true)] {
            std::fs::write(
                t.path().join(format!("{name}.ITEM")),
                serde_json::json!({
                    "AppName":name, "bIsIncompleteInstall":partial, "bIsDLC":dlc,
                    "InstallLocation":t.path(),"CloudSaveFolder":t.path()
                })
                .to_string(),
            )
            .unwrap();
        }
        let mut f = Found::new(Launcher::Epic, true);
        epic_dir(&mut f, t.path(), None);
        assert_eq!(f.games.len(), 1);
        assert_eq!(f.games[0].title, "base");
        assert_eq!(f.games[0].saves.len(), 1);
    }
}
