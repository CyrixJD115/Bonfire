//! Heroic Games Launcher (Epic via Legendary, GOG, Amazon via Nile, sideloaded) through the
//! gated `heroic` port, for every config root (native, Flatpak, Windows), plus the GOG and
//! Amazon install lists the original never read.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::{Found, add_candidate, existing_dirs, read_json};
use crate::config::Scan as ScanConfig;
use crate::model::{Detected, Launcher};
use crate::paths::{config_home, flatpak_home};

pub fn roots(cfg: &ScanConfig) -> Vec<PathBuf> {
    let mut c = vec![
        flatpak_home("com.heroicgameslauncher.hgl").join("config/heroic"),
        config_home().join("heroic"),
        crate::paths::data_home().join("heroic"),
    ];
    c.extend(super::extra_paths(&cfg.extra_heroic_roots));
    existing_dirs(c)
        .into_iter()
        .filter(|r| {
            r.join("GamesConfig").is_dir()
                || r.join("store_cache").is_dir()
                || INSTALLS.iter().any(|(_, file)| r.join(file).is_file())
        })
        .collect()
}

fn path_of(v: &Value) -> Option<PathBuf> {
    match v {
        Value::Object(o) => o.get("$path").and_then(Value::as_str).map(PathBuf::from),
        Value::String(s) if !s.is_empty() => Some(PathBuf::from(s)),
        _ => None,
    }
}

const INSTALLS: &[(&str, &str)] = &[
    ("epic", "legendaryConfig/legendary/installed.json"),
    ("gog", "gog_store/installed.json"),
    ("amazon", "nile_config/nile/installed.json"),
];

fn field<'a>(v: &'a Value, names: &[&str]) -> Option<&'a str> {
    names.iter().find_map(|k| v.get(k)?.as_str().map(str::trim).filter(|s| !s.is_empty()))
}

/// Index once, including games that have not generated a GamesConfig entry yet.
fn installs(root: &Path) -> std::collections::BTreeMap<(String, String), Value> {
    let mut out = std::collections::BTreeMap::new();
    for &(store, file) in INSTALLS {
        let Some(data) = read_json(&root.join(file)) else { continue };
        let entries = data.get("installed").filter(|v| v.is_array() || v.is_object()).unwrap_or(&data);
        let map = entries.as_object().into_iter().flatten().map(|(key, v)| (key.as_str(), v));
        let list = entries.as_array().into_iter().flatten().map(|v| ("", v));
        for (key, entry) in map.chain(list) {
            let id = field(entry, &["appName", "app_name", "id"])
                .map(str::to_owned)
                .or_else(|| entry["id"].as_u64().map(|id| id.to_string()))
                .unwrap_or_else(|| key.to_owned());
            if id.is_empty() || !entry.is_object() || entry["is_dlc"] == true {
                continue;
            }
            out.insert((store.into(), id), entry.clone());
        }
    }
    out
}

pub fn scan(cfg: &ScanConfig) -> Found {
    let mut found = Found::new(Launcher::Heroic, true);
    for root in roots(cfg) {
        scan_root(&mut found, &root);
    }
    found
}

fn scan_root(found: &mut Found, root: &Path) {
    found.root(root);
    let mut installed = installs(root);
    // Config parsing does not enumerate every save file. The engine does that once.
    let profiles = heroic::port::heroic_scan_configs(root.to_owned()).unwrap_or_else(|err| {
        found.status.error = Some(err);
        Vec::new()
    });
    for profile in profiles {
        let Some(id) = field(&profile, &["app_name"]) else { continue };
        let mut store = field(&profile, &["storefront"]).unwrap_or("sideloaded").to_string();
        if store == "sideloaded"
            && let Some((known, _)) = installed.keys().find(|(_, key)| key == id)
        {
            store.clone_from(known);
        }
        let entry = installed.remove(&(store.clone(), id.into())).unwrap_or_default();
        found.games.push(detected(&store, id, &profile, &entry));
    }
    for ((store, id), entry) in installed {
        if field(&entry, &["install_path", "installPath", "path", "save_path"]).is_some() {
            found.games.push(detected(&store, &id, &Value::Null, &entry));
        }
    }
}

fn detected(store: &str, id: &str, profile: &Value, entry: &Value) -> Detected {
    let title = field(profile, &["title"])
        .filter(|s| *s != id)
        .or_else(|| field(entry, &["title", "name", "appTitle"]))
        .unwrap_or(id);
    let platform =
        field(profile, &["platform"]).or_else(|| field(entry, &["platform"])).unwrap_or("windows").to_lowercase();
    let native = platform.contains("linux") || platform.contains("mac");
    let prefix = profile
        .get("wine_prefix")
        .and_then(path_of)
        .or_else(|| field(entry, &["wine_prefix", "winePrefix"]).map(PathBuf::from))
        .filter(|_| !native)
        .map(|p| if p.join("pfx/drive_c").is_dir() { p.join("pfx") } else { p });
    let install_dir = field(entry, &["install_path", "installPath", "path"])
        .map(|p| crate::util::expand_tilde(Path::new(p)))
        .filter(|p| p.is_absolute())
        .or_else(|| {
            let parent = prefix.as_ref()?.parent()?;
            [id, title]
                .into_iter()
                .filter(|s| Path::new(s).file_name().is_some_and(|n| n == *s))
                .map(|s| parent.join(s))
                .find(|p| p.is_dir())
        });
    let mut saves = Vec::new();
    for folder in
        [field(profile, &["cloud_save_folder"]), field(entry, &["save_path", "savePath", "cloud_save_folder"])]
            .into_iter()
            .flatten()
    {
        if let Some(save) = super::other::launcher_save(folder, prefix.as_deref()) {
            add_candidate(&mut saves, save);
        }
    }
    Detected {
        key: format!("heroic:{store}:{id}"),
        title: title.into(),
        launcher: Some(Launcher::Heroic),
        store_id: id.into(),
        platform: if native { platform } else { "windows".into() },
        install_dir,
        wine_prefix: prefix,
        saves,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn installed_before_first_launch_and_profile_merge() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path();
        let save = root.join("slot.sav");
        std::fs::write(&save, "one").unwrap();
        std::fs::create_dir_all(root.join("legendaryConfig/legendary")).unwrap();
        std::fs::create_dir_all(root.join("GamesConfig")).unwrap();
        std::fs::write(
            root.join("legendaryConfig/legendary/installed.json"),
            serde_json::json!({
                "game":{"title":"My game","install_path":root,"save_path":save},
                "new":{"title":"Just installed","install_path":root}
            })
            .to_string(),
        )
        .unwrap();
        std::fs::write(root.join("GamesConfig/game.json"), r#"{"game":{"appName":"game","platform":"Linux"}}"#)
            .unwrap();
        let mut f = Found::new(Launcher::Heroic, true);
        scan_root(&mut f, root);
        assert_eq!(f.games.len(), 2);
        let g = f.games.iter().find(|g| g.key == "heroic:epic:game").unwrap();
        assert_eq!(g.title, "My game");
        assert_eq!(g.platform, "linux");
        assert_eq!(g.saves[0].path, save);
    }
}
