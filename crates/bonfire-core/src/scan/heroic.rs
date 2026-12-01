//! Heroic Games Launcher (Epic via Legendary, GOG, Amazon via Nile, sideloaded) through the
//! gated `heroic` port, for every config root (native, Flatpak, Windows), plus the GOG and
//! Amazon install lists the original never read.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::{Found, add_candidate, existing_dirs, read_json};
use crate::config::Scan as ScanConfig;
use crate::model::{Detected, Launcher, Origin, SaveCandidate};
use crate::paths::{config_home, flatpak_home};

pub fn roots(cfg: &ScanConfig) -> Vec<PathBuf> {
    let mut c = vec![
        flatpak_home("com.heroicgameslauncher.hgl").join("config/heroic"),
        config_home().join("heroic"),
        crate::paths::data_home().join("heroic"),
    ];
    c.extend(cfg.extra_heroic_roots.iter().map(|r| crate::util::expand_tilde(Path::new(r))));
    existing_dirs(c).into_iter().filter(|r| r.join("GamesConfig").is_dir() || r.join("store_cache").is_dir()).collect()
}

fn path_of(v: &Value) -> Option<PathBuf> {
    match v {
        Value::Object(o) => o.get("$path").and_then(Value::as_str).map(PathBuf::from),
        Value::String(s) if !s.is_empty() => Some(PathBuf::from(s)),
        _ => None,
    }
}

/// `{appName -> install path}` from GOG's and Amazon's install lists.
fn extra_install_paths(root: &Path) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    if let Some(v) = read_json(&root.join("gog_store/installed.json")) {
        for item in v.get("installed").and_then(Value::as_array).into_iter().flatten() {
            if let (Some(id), Some(p)) =
                (item.get("appName").and_then(Value::as_str), item.get("install_path").and_then(Value::as_str))
            {
                out.push((id.to_string(), PathBuf::from(p)));
            }
        }
    }
    if let Some(v) = read_json(&root.join("nile_config/nile/installed.json")) {
        for item in v.as_array().into_iter().flatten() {
            if let (Some(id), Some(p)) =
                (item.get("id").and_then(Value::as_str), item.get("path").and_then(Value::as_str))
            {
                out.push((id.to_string(), PathBuf::from(p)));
            }
        }
    }
    out
}

pub fn scan(cfg: &ScanConfig) -> Found {
    let mut found = Found::new(Launcher::Heroic, true);
    for root in roots(cfg) {
        found.root(&root);
        let games = match heroic::port::heroic_scan(root.clone()) {
            Ok(g) => g,
            Err(e) => {
                found.status.error = Some(e);
                continue;
            }
        };
        let extra = extra_install_paths(&root);
        for g in games {
            let s = |k: &str| g.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
            let app_name = s("app_name");
            let storefront = s("storefront");
            let prefix = g.get("wine_prefix").and_then(path_of);
            let install = g
                .get("install_path")
                .and_then(path_of)
                .or_else(|| extra.iter().find(|(id, _)| *id == app_name).map(|(_, p)| p.clone()));
            let mut saves = Vec::new();
            if let Some(dir) = g.get("save_dir").and_then(path_of) {
                add_candidate(
                    &mut saves,
                    SaveCandidate { path: dir, origin: Origin::Launcher, tags: vec!["save".into()] },
                );
            }
            let native = s("platform").to_lowercase().contains("linux");
            found.games.push(Detected {
                key: format!("heroic:{storefront}:{app_name}"),
                title: s("title"),
                launcher: Some(Launcher::Heroic),
                store_id: app_name,
                platform: if native { "linux".into() } else { "windows".into() },
                install_dir: install,
                wine_prefix: if native { None } else { prefix },
                saves,
                ..Detected::default()
            });
        }
    }
    found
}
