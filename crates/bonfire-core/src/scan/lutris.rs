//! Lutris: installed games from `pga.db`, Wine prefixes from each game's YAML config.

use std::path::{Path, PathBuf};

use super::{Found, existing_dirs};
use crate::model::{Detected, Launcher};
use crate::paths::{config_home, data_home, flatpak_home};

fn data_roots() -> Vec<PathBuf> {
    existing_dirs([data_home().join("lutris"), flatpak_home("net.lutris.Lutris").join("data/lutris")])
}

fn config_dirs(data_root: &Path) -> Vec<PathBuf> {
    let mut v = vec![data_root.join("games"), config_home().join("lutris/games")];
    if data_root.to_string_lossy().contains("net.lutris.Lutris") {
        v.push(flatpak_home("net.lutris.Lutris").join("config/lutris/games"));
    }
    v
}

/// `(name, slug, runner, directory, configpath)` from `pga.db`.
type LutrisRow = (String, String, String, Option<String>, Option<String>);

fn yaml_str<'a>(v: &'a serde_yaml_ng::Value, path: &[&str]) -> Option<&'a str> {
    let mut cur = v;
    for k in path {
        cur = cur.get(*k)?;
    }
    cur.as_str()
}

pub fn scan() -> Found {
    let mut found = Found::new(Launcher::Lutris, true);
    for root in data_roots() {
        let db = root.join("pga.db");
        if !db.is_file() {
            continue;
        }
        found.root(&root);
        let conn = match rusqlite::Connection::open_with_flags(&db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY) {
            Ok(c) => c,
            Err(e) => {
                found.status.error = Some(format!("pga.db: {e}"));
                continue;
            }
        };
        let rows: Vec<LutrisRow> = match conn
            .prepare(
                "SELECT name, slug, COALESCE(runner, ''), directory, configpath FROM games
                 WHERE installed = 1 AND COALESCE(service, '') != 'steam'",
            )
            .and_then(|mut st| {
                st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
                    .collect::<rusqlite::Result<Vec<_>>>()
            }) {
            Ok(r) => r,
            Err(e) => {
                found.status.error = Some(format!("pga.db: {e}"));
                continue;
            }
        };
        for (name, slug, runner, directory, configpath) in rows {
            // Steam games are found by the Steam scanner; emulator runners by the presets.
            if !matches!(runner.as_str(), "wine" | "linux" | "") {
                continue;
            }
            let cfg = configpath.as_ref().and_then(|cp| {
                config_dirs(&root).into_iter().find_map(|d| {
                    let text = std::fs::read_to_string(d.join(format!("{cp}.yml"))).ok()?;
                    serde_yaml_ng::from_str::<serde_yaml_ng::Value>(&text).ok()
                })
            });
            let prefix = cfg
                .as_ref()
                .and_then(|c| yaml_str(c, &["game", "prefix"]))
                .map(|p| crate::util::expand_tilde(Path::new(p)))
                .filter(|p| p.join("drive_c").is_dir());
            let exe = cfg.as_ref().and_then(|c| yaml_str(c, &["game", "exe"])).map(PathBuf::from);
            let install = directory
                .filter(|d| !d.is_empty())
                .map(PathBuf::from)
                .or_else(|| exe.as_ref().filter(|e| e.is_absolute()).and_then(|e| e.parent()).map(Path::to_path_buf));
            let windows = runner == "wine";
            found.games.push(Detected {
                key: format!("lutris:{slug}"),
                title: name,
                launcher: Some(Launcher::Lutris),
                store_id: slug,
                platform: if windows { "windows".into() } else { "linux".into() },
                install_dir: install,
                wine_prefix: if windows { prefix } else { None },
                ..Detected::default()
            });
        }
    }
    found
}
