//! Steam: every root (native, Flatpak, Snap, Windows registry), every library folder
//! (gated `steam` port), installed apps, Proton prefixes and the Steam Cloud mirror
//! (`userdata/<user>/<appid>/remote`).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use super::{Found, existing_dirs};
use crate::config::Scan as ScanConfig;
use crate::model::{Detected, Launcher, Origin, SaveCandidate};
use crate::paths::{flatpak_home, home};

/// Steam's own tools and runtimes are not games.
const TOOL_IDS: [u64; 12] =
    [228980, 1070560, 1391110, 1628350, 1493710, 1826330, 2180100, 2348590, 1580130, 1887720, 961940, 1420170];
const TOOL_PREFIXES: [&str; 4] = ["Steam Linux Runtime", "Proton", "Steamworks Common Redistributables", "SteamVR"];

pub fn roots(cfg: &ScanConfig) -> Vec<PathBuf> {
    let h = home();
    let mut c: Vec<PathBuf> = vec![
        h.join(".steam/steam"),
        h.join(".local/share/Steam"),
        h.join(".steam/root"),
        flatpak_home("com.valvesoftware.Steam").join(".local/share/Steam"),
        flatpak_home("com.valvesoftware.Steam").join(".steam/steam"),
        h.join("snap/steam/common/.local/share/Steam"),
        h.join("snap/steam/common/.steam/steam"),
        h.join("Library/Application Support/Steam"),
        PathBuf::from("C:/Program Files (x86)/Steam"),
        PathBuf::from("C:/Program Files/Steam"),
    ];
    #[cfg(windows)]
    c.extend(windows_registry_root());
    c.extend(super::extra_paths(&cfg.extra_steam_roots).map(|p| {
        if p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("steamapps")) {
            p.parent().map(Path::to_owned).unwrap_or(p)
        } else {
            p
        }
    }));
    existing_dirs(c).into_iter().filter(|r| r.join("steamapps").is_dir()).collect()
}

#[cfg(windows)]
fn windows_registry_root() -> Option<PathBuf> {
    let out = std::process::Command::new("reg")
        .args(["query", r"HKCU\Software\Valve\Steam", "/v", "SteamPath"])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    text.lines()
        .find(|l| l.contains("SteamPath"))
        .and_then(|l| l.split("REG_SZ").nth(1))
        .map(|p| PathBuf::from(p.trim()))
}

/// `"installdir"` from an app manifest (the ported parser uses the display name; ADR-012).
fn acf_value(text: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    text.lines().rev().find_map(|l| {
        let l = l.trim();
        if !l.to_ascii_lowercase().starts_with(&needle.to_ascii_lowercase()) {
            return None;
        }
        let rest = l[needle.len()..].trim();
        rest.strip_prefix('"').and_then(|r| r.strip_suffix('"')).map(str::to_string)
    })
}

pub fn scan(cfg: &ScanConfig) -> Found {
    scan_roots(roots(cfg))
}

fn scan_roots(roots: Vec<PathBuf>) -> Found {
    let mut found = Found::new(Launcher::Steam, true);
    let mut cloud: HashMap<u64, Vec<SaveCandidate>> = HashMap::new();
    // Index the actual cloud directories once per account, instead of opening
    // every userdata directory for every installed game.
    for root in &roots {
        let Ok(users) = std::fs::read_dir(root.join("userdata")) else { continue };
        for user in users.flatten() {
            if user.file_name().to_string_lossy().parse::<u64>().is_err() {
                continue;
            }
            let Ok(apps) = std::fs::read_dir(user.path()) else { continue };
            for app in apps.flatten() {
                let Ok(id) = app.file_name().to_string_lossy().parse::<u64>() else { continue };
                let path = app.path().join("remote");
                if id != 0 && path.is_dir() {
                    cloud.entry(id).or_default().push(SaveCandidate {
                        path,
                        origin: Origin::SteamCloud,
                        tags: vec!["save".into()],
                    });
                }
            }
        }
    }
    // Every library folder of every root; compatdata may live in any of them.
    let mut libraries: Vec<PathBuf> = Vec::new();
    for root in &roots {
        found.root(root);
        let libs = steam::port::get_library_folders(root.clone()).unwrap_or_else(|_| vec![root.clone()]);
        for lib in std::iter::once(root.clone()).chain(libs) {
            let lib = lib.canonicalize().unwrap_or(lib);
            if !libraries.contains(&lib) {
                libraries.push(lib);
            }
        }
    }
    // Steam's local app database: its Auto-Cloud rules say where each game keeps its saves.
    let appinfo =
        roots.iter().find_map(|r| crate::steamdb::read_appinfo(&r.join("appcache/appinfo.vdf"))).unwrap_or_default();
    let mut seen: HashSet<u64> = HashSet::new();
    for lib in &libraries {
        let apps = match steam::port::get_installed_games(lib.clone()) {
            Ok(apps) => apps,
            Err(err) => {
                found.status.error = Some(format!("Some Steam manifests were unreadable: {err}"));
                // Preserve the other games even if one manifest was removed mid-scan.
                std::fs::read_dir(lib.join("steamapps")).into_iter().flatten().flatten()
                    .filter(|e| e.file_name().to_string_lossy().starts_with("appmanifest_") && e.path().extension().is_some_and(|s| s == "acf"))
                    .filter_map(|e| {
                        let text = std::fs::read_to_string(e.path()).ok()?;
                        Some(serde_json::json!({"steam_app_id":acf_value(&text,"appid")?,"name":acf_value(&text,"name")?}))
                    }).collect()
            }
        };
        for app in apps {
            let Some(appid) = app.get("steam_app_id").and_then(|v| v.as_str()).and_then(|s| s.parse::<u64>().ok())
            else {
                continue;
            };
            let name = app.get("name").and_then(|v| v.as_str()).unwrap_or_default().to_string();
            if TOOL_IDS.contains(&appid) || TOOL_PREFIXES.iter().any(|p| name.starts_with(p)) || !seen.insert(appid) {
                continue;
            }
            let acf =
                std::fs::read_to_string(lib.join(format!("steamapps/appmanifest_{appid}.acf"))).unwrap_or_default();
            let installdir = acf_value(&acf, "installdir").unwrap_or_else(|| name.clone());
            if Path::new(&installdir).components().any(|c| !matches!(c, std::path::Component::Normal(_))) {
                continue;
            }
            let install = lib.join("steamapps/common").join(&installdir);
            let prefix = libraries
                .iter()
                .map(|l| l.join(format!("steamapps/compatdata/{appid}/pfx")))
                .find(|p| p.join("drive_c").is_dir());
            let mut saves = cloud.get(&appid).cloned().unwrap_or_default();
            if appid == 1281930 {
                // tModLoader uses Terraria's Steam Cloud namespace and its own local profile.
                let mut profiles: Vec<_> =
                    cloud.get(&105600).into_iter().flatten().map(|s| s.path.join("tModLoader")).collect();
                profiles.extend([
                    crate::paths::data_home().join("Terraria/tModLoader"),
                    flatpak_home("com.valvesoftware.Steam").join(".local/share/Terraria/tModLoader"),
                    crate::paths::documents().join("My Games/Terraria/tModLoader"),
                    home().join("Library/Application Support/Terraria/tModLoader"),
                ]);
                for root in profiles {
                    for name in ["Players", "Worlds", "players", "worlds"] {
                        let path = root.join(name);
                        if path.is_dir()
                            && !saves
                                .iter()
                                .any(|s| s.path.to_string_lossy().eq_ignore_ascii_case(&path.to_string_lossy()))
                        {
                            super::add_candidate(
                                &mut saves,
                                SaveCandidate { path, origin: Origin::Launcher, tags: vec!["save".into()] },
                            );
                        }
                    }
                }
            }
            if let Some(info) = appinfo.get(&appid) {
                for c in crate::steamdb::autocloud_candidates(info, Some(&install), prefix.as_deref()) {
                    super::add_candidate(&mut saves, c);
                }
            }
            found.games.push(Detected {
                key: format!("steam:{appid}"),
                title: if name.is_empty() { format!("Steam app {appid}") } else { name },
                launcher: Some(Launcher::Steam),
                store_id: appid.to_string(),
                steam_app_id: Some(appid),
                platform: if prefix.is_some() { "windows".into() } else { crate::util::os_name().into() },
                install_dir: Some(install),
                wine_prefix: prefix,
                saves,
                roots: std::iter::once(lib.clone()).chain(roots.iter().filter(|r| *r != lib).cloned()).collect(),
                ..Detected::default()
            });
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steam_separate_library_cloud_and_proton() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("client");
        let lib = t.path().join("library");
        for dir in [
            root.join("steamapps"),
            root.join("userdata/5/123/remote"),
            root.join("userdata/6/123/remote"),
            lib.join("steamapps/compatdata/123/pfx/drive_c"),
        ] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(
            lib.join("steamapps/appmanifest_123.acf"),
            "\"appid\" \"123\"\n\"name\" \"A Game\"\n\"installdir\" \"Actual\"",
        )
        .unwrap();
        let f = scan_roots(vec![root, lib]);
        let game = &f.games[0];
        assert_eq!(game.saves.len(), 2);
        assert!(game.wine_prefix.is_some());
        assert!(game.install_dir.as_ref().unwrap().ends_with("Actual"));
    }

    #[test]
    fn reads_installdir() {
        let acf = "\"AppState\"\n{\n\t\"appid\"\t\t\"374320\"\n\t\"name\"\t\t\"DARK SOULS™ III\"\n\t\"installdir\"\t\t\"DARK SOULS III\"\n}";
        assert_eq!(acf_value(acf, "installdir").as_deref(), Some("DARK SOULS III"));
    }
}
