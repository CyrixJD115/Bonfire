//! RecompLauncher (github.com/elripalda/RecompLauncher): installed PC recompilations from
//! its `library.json`, with save folders from (in order) the player's own choice
//! (`save_override`, `save_place`, `more_save_places`), the recomp's own
//! `recomplauncher.json` `saves` templates, the launcher catalog's `saves` templates
//! (`cache/pc-catalog.json`, published by recomplauncher.com since late 2026), and known
//! defaults for popular recomps.
//!
//! Templates: `{install}`, `{data}` (`<install>/recompdata`), `{local}`, `{config}`,
//! `{documents}`, `{home}`, `{appdata}`.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::{Found, add_candidate, existing_dirs, read_json};
use crate::model::{Detected, Launcher, Origin, SaveCandidate};
use crate::paths::{config_home, data_home, data_local_home, documents, flatpak_home, home};

const APP_DIR: &str = "com.recomplauncher.app";

/// Known recomps: `(game id or name fragment, save folder names under {config}/{local})`.
const KNOWN: &[(&str, &[&str])] = &[
    ("zelda64", &["Zelda64Recompiled"]),
    ("majora", &["Zelda64Recompiled"]),
    ("goemon", &["Goemon64Recompiled"]),
    ("mariokart", &["MarioKart64Recompiled"]),
    ("starfox", &["Starfox64Recompiled"]),
    ("banjo", &["BanjoRecompiled"]),
    ("dk64", &["DK64Recompiled"]),
    ("sm64", &["sm64coopdx", "sm64ex"]),
    ("chameleon", &["ChameleonTwistRecompiled"]),
    ("dinosaur", &["DinosaurPlanetRecompiled"]),
];

pub fn library_files() -> Vec<PathBuf> {
    let mut dirs = vec![
        data_home().join(APP_DIR),
        flatpak_home("com.recomplauncher.RecompLauncher").join("data").join(APP_DIR),
        home().join("Library/Application Support").join(APP_DIR),
    ];
    if let Some(app) = std::env::var_os("APPDATA") {
        dirs.push(PathBuf::from(app).join(APP_DIR));
    }
    existing_dirs(dirs).into_iter().map(|d| d.join("library.json")).filter(|f| f.is_file()).collect()
}

/// Template variables. On Linux/macOS `{appdata}` and `{local}` are SDL's pref path root
/// (`~/.local/share`), matching where the recomps really write.
fn vars(install: &Path) -> [(&'static str, PathBuf); 7] {
    let (appdata, local) = if cfg!(windows) {
        (std::env::var_os("APPDATA").map_or_else(config_home, PathBuf::from), data_local_home())
    } else {
        (data_home(), data_home())
    };
    [
        ("{install}", install.to_path_buf()),
        ("{data}", install.join("recompdata")),
        ("{local}", local),
        ("{config}", config_home()),
        ("{documents}", documents()),
        ("{home}", home()),
        ("{appdata}", appdata),
    ]
}

fn expand(template: &str, install: &Path) -> Option<PathBuf> {
    let mut s = template.replace('\\', "/");
    for (k, v) in &vars(install) {
        s = s.replace(k, &v.to_string_lossy());
    }
    (!s.contains('{')).then(|| crate::util::expand_tilde(Path::new(&s)))
}

/// Existing paths a (possibly globbed) template points to.
fn expand_glob(template: &str, install: &Path) -> Vec<PathBuf> {
    let Some(p) = expand(template, install) else { return Vec::new() };
    let s = p.to_string_lossy().into_owned();
    if !s.contains(['*', '?', '[']) {
        return if p.exists() { vec![p] } else { Vec::new() };
    }
    glob::glob(&s).map(|g| g.filter_map(Result::ok).take(200).collect()).unwrap_or_default()
}

/// The save templates RecompLauncher itself used: `spots` of the newest `rlsave.json` in its
/// save backups (`<library>/.backups/<id>/saves/*.zip`, or `<app dir>/saves/<id>/`).
fn launcher_spots(app_dir: &Path, libraries: &[PathBuf], id: &str) -> Vec<String> {
    let mut zips: Vec<PathBuf> = libraries
        .iter()
        .map(|l| l.join(".backups").join(id).join("saves"))
        .chain(std::iter::once(app_dir.join("saves").join(id)))
        .filter_map(|d| std::fs::read_dir(d).ok())
        .flat_map(|rd| rd.filter_map(Result::ok).map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "zip"))
        .collect();
    zips.sort();
    let Some(newest) = zips.last() else { return Vec::new() };
    let read = || -> Option<Vec<String>> {
        let mut z = zip::ZipArchive::new(std::fs::File::open(newest).ok()?).ok()?;
        let mut entry = z.by_name("rlsave.json").ok()?;
        let mut text = String::new();
        std::io::Read::read_to_string(&mut entry, &mut text).ok()?;
        let v: Value = serde_json::from_str(&text).ok()?;
        Some(strings(v.get("spots")))
    };
    read().unwrap_or_default()
}

/// The catalog's save templates for a recomp (`apps[].saves` in the launcher's cached
/// `pc-catalog.json`). Templates only an Android build or the launcher itself can fill
/// (`{storage}`, `{pad}`, `{game}`) are skipped.
pub fn catalog_saves(catalog: Option<&Value>, id: &str) -> Vec<String> {
    let Some(apps) = catalog.and_then(|c| c.get("apps")).and_then(Value::as_array) else { return Vec::new() };
    apps.iter()
        .find(|a| a.get("id").and_then(Value::as_str) == Some(id))
        .map(|a| strings(a.get("saves")))
        .unwrap_or_default()
        .into_iter()
        .filter(|t| !t.contains("{storage}") && !t.contains("{pad}") && !t.contains("{game}"))
        .collect()
}

fn strings(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::String(s)) if !s.is_empty() => vec![s.clone()],
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(|x| {
                x.as_str().map(str::to_string).or_else(|| x.get("path").and_then(Value::as_str).map(str::to_string))
            })
            .collect(),
        _ => Vec::new(),
    }
}

pub fn scan() -> Found {
    let mut found = Found::new(Launcher::Recomp, true);
    for lib in library_files() {
        if let Some(p) = lib.parent() {
            found.root(p);
        }
        let app_dir = lib.parent().map(Path::to_path_buf).unwrap_or_default();
        let Some(v) = read_json(&lib) else {
            found.status.error = Some(format!("cannot read {}", lib.display()));
            continue;
        };
        let catalog = read_json(&app_dir.join("cache/pc-catalog.json"));
        let settings = v.get("settings");
        let mut libraries: Vec<PathBuf> = strings(settings.and_then(|s| s.get("library_dirs")))
            .into_iter()
            .chain(strings(settings.and_then(|s| s.get("library_dir"))))
            .map(PathBuf::from)
            .collect();
        libraries.push(if cfg!(windows) {
            PathBuf::from("C:/Recomp Library")
        } else {
            home().join("Games/Recomp Library")
        });
        for (id, g) in v.get("installed").and_then(Value::as_object).into_iter().flatten() {
            let s = |k: &str| g.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
            let install = PathBuf::from(s("path"));
            let name = if s("name").is_empty() { id.clone() } else { s("name") };
            let mut saves = Vec::new();
            let mut add = |p: PathBuf, origin: Origin| {
                if p.exists() {
                    add_candidate(&mut saves, SaveCandidate { path: p, origin, tags: vec!["save".into()] });
                }
            };
            // 1. The player's own folders.
            for t in strings(g.get("save_override"))
                .into_iter()
                .chain(strings(g.get("save_place")))
                .chain(strings(g.get("more_save_places")))
            {
                if let Some(p) = expand(&t, &install) {
                    add(p, Origin::User);
                }
            }
            // 2. The templates the launcher itself backs up (from its own save backups).
            for t in launcher_spots(&app_dir, &libraries, id) {
                for p in expand_glob(&t, &install) {
                    add(p, Origin::Launcher);
                }
            }
            // 3. The catalog's templates (RecompLauncher's own list for the recomp).
            for t in catalog_saves(catalog.as_ref(), id) {
                for p in expand_glob(&t, &install) {
                    add(p, Origin::Launcher);
                }
            }
            // 4. The developer's templates.
            if let Some(manifest) = read_json(&install.join("recomplauncher.json")) {
                for t in strings(manifest.get("saves")) {
                    for p in expand_glob(&t, &install) {
                        add(p, Origin::Launcher);
                    }
                }
            }
            // 5. Known defaults.
            let hay = format!("{} {}", id.to_lowercase(), name.to_lowercase().replace(' ', ""));
            for (frag, folders) in KNOWN {
                if hay.contains(frag) {
                    for f in *folders {
                        for base in [config_home(), data_local_home(), data_home()] {
                            add(base.join(f).join("saves"), Origin::Launcher);
                        }
                    }
                }
            }
            add(install.join("recompdata").join("saves"), Origin::Launcher);
            found.games.push(Detected {
                key: format!("recomp:{id}"),
                title: name,
                launcher: Some(Launcher::Recomp),
                store_id: id.clone(),
                platform: crate::util::os_name().into(),
                install_dir: Some(install).filter(|p| !p.as_os_str().is_empty()),
                saves,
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
    fn templates_expand() {
        let p = expand("{data}/saves", Path::new("/games/zelda")).unwrap();
        assert_eq!(p, PathBuf::from("/games/zelda/recompdata/saves"));
        assert!(expand("{storage}/x", Path::new("/g")).is_none());
    }

    #[test]
    fn catalog_templates() {
        let cat = serde_json::json!({"apps": [
            {"id": "zelda64", "saves": ["{local}/Zelda64Recompiled/saves", "{storage}/x"]},
            {"id": "other"}
        ]});
        assert_eq!(catalog_saves(Some(&cat), "zelda64"), vec!["{local}/Zelda64Recompiled/saves".to_string()]);
        assert!(catalog_saves(Some(&cat), "other").is_empty());
        assert!(catalog_saves(None, "zelda64").is_empty());
    }
}
