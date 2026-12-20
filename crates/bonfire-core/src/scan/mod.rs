//! Launcher and emulator scanners. Each returns the games it found (with save candidates
//! from its own metadata) and a status line; the orchestrator then adds Ludusavi locations.

pub mod emulators;
pub mod emusplit;
pub mod heroic;
pub mod lutris;
pub mod other;
pub mod recomp;
pub mod steam;

use std::path::{Path, PathBuf};

use crate::config::Scan as ScanConfig;
use crate::ludusavi::{Ctx, Manifest};
use crate::model::{Detected, Launcher, LauncherStatus, SaveCandidate};

/// What one scanner produced.
pub struct Found {
    pub status: LauncherStatus,
    pub games: Vec<Detected>,
}

impl Found {
    pub fn new(launcher: Launcher, enabled: bool) -> Found {
        Found {
            status: LauncherStatus {
                launcher,
                label: launcher.label().into(),
                enabled,
                detected: false,
                roots: Vec::new(),
                games: 0,
                with_saves: 0,
                error: None,
            },
            games: Vec::new(),
        }
    }

    pub fn root(&mut self, p: &Path) {
        self.status.detected = true;
        let s = p.to_string_lossy().into_owned();
        if !self.status.roots.contains(&s) {
            self.status.roots.push(s);
        }
    }
}

/// Run every enabled scanner and attach Ludusavi save locations.
pub fn scan_all(cfg: &ScanConfig, manifest: &Manifest, include_config: bool) -> Vec<Found> {
    let mut all = vec![
        guarded(Launcher::Steam, cfg.steam, || steam::scan(cfg)),
        guarded(Launcher::Heroic, cfg.heroic, || heroic::scan(cfg)),
        guarded(Launcher::Lutris, cfg.lutris, lutris::scan),
        guarded(Launcher::Bottles, cfg.bottles, other::scan_bottles),
        guarded(Launcher::Legendary, cfg.legendary, other::scan_legendary),
        guarded(Launcher::Epic, cfg.epic_windows, || other::scan_epic(cfg)),
        guarded(Launcher::Gog, cfg.gog_windows, other::scan_gog_windows),
        guarded(Launcher::Itch, cfg.itch, || other::scan_itch(cfg)),
        guarded(Launcher::Recomp, cfg.recomp, recomp::scan),
        guarded(Launcher::Minecraft, cfg.minecraft, other::scan_minecraft),
        guarded(Launcher::Emulator, cfg.emulators, || emulators::scan(cfg)),
        guarded(Launcher::Wine, !cfg.extra_wine_prefixes.is_empty(), || other::scan_wine_prefixes(cfg, manifest)),
    ];
    for found in &mut all {
        for game in &mut found.games {
            attach_manifest(game, manifest, include_config);
        }
        merge_games(&mut found.games);
        found.status.games = found.games.len();
        found.status.with_saves = found.games.iter().filter(|g| g.saves.iter().any(|s| s.path.exists())).count();
    }
    all
}

/// A game in two libraries (e.g. native and Flatpak) must not lose the first
/// library's saves when the second record is written to the database.
fn merge_games(games: &mut Vec<Detected>) {
    let mut merged: indexmap::IndexMap<String, Detected> = indexmap::IndexMap::new();
    for game in games.drain(..) {
        if let Some(existing) = merged.get_mut(&game.key) {
            for candidate in game.saves {
                add_candidate(&mut existing.saves, candidate);
            }
            existing.include.extend(game.include);
            existing.include.sort();
            existing.include.dedup();
            existing.install_dir = existing.install_dir.take().or(game.install_dir);
            existing.wine_prefix = existing.wine_prefix.take().or(game.wine_prefix);
        } else {
            merged.insert(game.key.clone(), game);
        }
    }
    *games = merged.into_values().collect();
}

pub fn extra_paths(roots: &[String]) -> impl Iterator<Item = PathBuf> + '_ {
    roots.iter().map(|p| crate::util::expand_tilde(Path::new(p.trim()))).filter(|p| p.is_absolute())
}

/// A scanner that panics or is disabled must not take the others down.
fn guarded(launcher: Launcher, enabled: bool, f: impl FnOnce() -> Found) -> Found {
    if !enabled {
        return Found::new(launcher, false);
    }
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(found) => found,
        Err(_) => {
            let mut f = Found::new(launcher, true);
            f.status.error = Some("scanner crashed; see the log".into());
            f
        }
    }
}

/// Look the game up in the manifest and add the locations its rules resolve to.
pub fn attach_manifest(game: &mut Detected, manifest: &Manifest, include_config: bool) {
    if game.launcher == Some(Launcher::Minecraft) {
        return;
    }
    let entry = match (game.launcher, game.steam_app_id) {
        (_, Some(id)) => manifest.by_steam_id(id),
        _ => None,
    }
    .or_else(|| match game.launcher {
        Some(Launcher::Heroic) if game.key.starts_with("heroic:gog:") => {
            game.store_id.parse().ok().and_then(|id| manifest.by_gog_id(id))
        }
        Some(Launcher::Gog) => game.store_id.parse().ok().and_then(|id| manifest.by_gog_id(id)),
        Some(Launcher::Lutris) => manifest.by_lutris_slug(&game.store_id),
        _ => None,
    })
    .or_else(|| game.manifest_name.as_deref().and_then(|n| manifest.by_name(n)))
    .or_else(|| {
        // Emulators, recomps and custom sources are not manifest games.
        (!matches!(game.launcher, Some(Launcher::Emulator | Launcher::Recomp | Launcher::Custom)))
            .then(|| manifest.by_title(&game.title))
            .flatten()
    })
    .or_else(|| {
        game.install_dir
            .as_ref()
            .and_then(|d| d.file_name())
            .and_then(|n| manifest.by_install_dir(&n.to_string_lossy()))
    });
    let Some(entry) = entry else { return };
    game.manifest_name = Some(entry.name.clone());
    let store = match game.launcher {
        Some(Launcher::Steam) => Some("steam"),
        Some(Launcher::Heroic | Launcher::Legendary | Launcher::Epic) => match game.store_id.as_str() {
            _ if game.key.starts_with("heroic:gog") => Some("gog"),
            _ => Some("epic"),
        },
        Some(Launcher::Gog) => Some("gog"),
        Some(Launcher::Itch) => Some("itch"),
        _ => None,
    };
    let roots: Vec<Option<PathBuf>> = if game.roots.is_empty() {
        vec![game.install_dir.as_ref().and_then(|d| d.parent()).map(Path::to_path_buf)]
    } else {
        game.roots.iter().cloned().map(Some).collect()
    };
    for root in roots {
        let ctx = Ctx {
            store: store.map(str::to_string),
            root,
            game_dir: game.install_dir.as_ref().and_then(|d| d.file_name()).map(|n| n.to_string_lossy().into_owned()),
            base: game.install_dir.clone(),
            prefix: game.wine_prefix.clone(),
            // Ludusavi checks native rules too: Proton games often have native saves as well.
            native: true,
            include_config,
        };
        for cand in entry.resolve(&ctx) {
            add_candidate(&mut game.saves, cand);
        }
    }
    // Registry keys apply to Windows games: in a Wine/Proton prefix, or on Windows itself.
    if game.wine_prefix.is_some() || cfg!(windows) {
        game.registry = entry.registry_keys(store, include_config);
    }
}

/// Add a candidate unless it (or a parent of it) is already listed.
pub fn add_candidate(saves: &mut Vec<SaveCandidate>, cand: SaveCandidate) {
    if saves.iter().any(|s| cand.path.starts_with(&s.path)) {
        return;
    }
    saves.retain(|s| !s.path.starts_with(&cand.path));
    saves.push(cand);
}

/// Existing directories among candidates, deduplicated by canonical path.
pub fn existing_dirs(candidates: impl IntoIterator<Item = PathBuf>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let mut seen = Vec::new();
    for c in candidates {
        if let Ok(real) = c.canonicalize()
            && real.is_dir()
            && !seen.contains(&real)
        {
            seen.push(real.clone());
            out.push(real);
        }
    }
    out
}

/// Read and parse a JSON file, `None` on any problem.
pub fn read_json(path: &Path) -> Option<serde_json::Value> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}
