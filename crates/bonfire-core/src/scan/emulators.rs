//! Emulator presets: where each emulator keeps saves (memory cards, NAND saves, save
//! states) on native installs, Flatpak and Windows. Each emulator is one backup source.

use std::path::{Path, PathBuf};

use super::{Found, emusplit, existing_dirs};
use crate::model::{Detected, Launcher, Origin, SaveCandidate};
use crate::paths::{config_home, data_home, documents, flatpak_home, home};

/// `(id, name, [(base, relative save dirs...)])`.
struct Preset {
    id: &'static str,
    name: &'static str,
    /// Candidate base folders, including simultaneous native and Flatpak installs.
    bases: Vec<PathBuf>,
    dirs: &'static [&'static str],
}

fn appdata() -> PathBuf {
    std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(config_home)
}

fn presets() -> Vec<Preset> {
    let h = home();
    let cfg = config_home();
    let data = data_home();
    let docs = documents();
    let app = appdata();
    let fp = flatpak_home;
    let yuzu_like = |id: &'static str, name: &'static str, dirname: &str, flatpak: &str| Preset {
        id,
        name,
        bases: vec![data.join(dirname), fp(flatpak).join("data").join(dirname), app.join(dirname)],
        dirs: &["nand/user/save"],
    };
    vec![
        Preset {
            id: "retroarch",
            name: "RetroArch",
            bases: vec![
                cfg.join("retroarch"),
                fp("org.libretro.RetroArch").join("config/retroarch"),
                app.join("RetroArch"),
                data.join("Steam/steamapps/common/RetroArch"),
                fp("com.valvesoftware.Steam").join(".local/share/Steam/steamapps/common/RetroArch"),
            ],
            dirs: &["saves", "states"],
        },
        Preset {
            id: "dolphin",
            name: "Dolphin (GameCube / Wii)",
            bases: vec![
                data.join("dolphin-emu"),
                fp("org.DolphinEmu.dolphin-emu").join("data/dolphin-emu"),
                h.join(".dolphin-emu"),
                app.join("Dolphin Emulator"),
                docs.join("Dolphin Emulator"),
            ],
            dirs: &["GC", "Wii/title", "StateSaves"],
        },
        Preset {
            id: "pcsx2",
            name: "PCSX2 (PlayStation 2)",
            bases: vec![
                cfg.join("PCSX2"),
                cfg.join("pcsx2"),
                fp("net.pcsx2.PCSX2").join("config/PCSX2"),
                docs.join("PCSX2"),
                h.join("Emulation/saves/pcsx2"),
                h.join("Emulation/saves/PCSX2"),
            ],
            dirs: &["memcards", "sstates"],
        },
        Preset {
            id: "rpcs3",
            name: "RPCS3 (PlayStation 3)",
            bases: vec![cfg.join("rpcs3"), fp("net.rpcs3.RPCS3").join("config/rpcs3"), app.join("rpcs3")],
            dirs: &["dev_hdd0/home/00000001/savedata"],
        },
        Preset {
            id: "ppsspp",
            name: "PPSSPP (PSP)",
            bases: vec![cfg.join("ppsspp"), fp("org.ppsspp.PPSSPP").join("config/ppsspp"), docs.join("PPSSPP")],
            dirs: &["PSP/SAVEDATA", "PSP/PPSSPP_STATE"],
        },
        Preset {
            id: "duckstation",
            name: "DuckStation (PlayStation)",
            bases: vec![
                data.join("duckstation"),
                fp("org.duckstation.DuckStation").join("data/duckstation"),
                docs.join("DuckStation"),
            ],
            dirs: &["memcards", "savestates"],
        },
        Preset {
            id: "ryujinx",
            name: "Ryujinx (Switch)",
            bases: vec![
                cfg.join("Ryujinx"),
                fp("io.github.ryubing.Ryujinx").join("config/Ryujinx"),
                fp("org.ryujinx.Ryujinx").join("config/Ryujinx"),
                app.join("Ryujinx"),
            ],
            dirs: &["bis/user/save", "bis/system/save"],
        },
        yuzu_like("eden", "Eden (Switch)", "eden", "dev.eden_emu.eden"),
        yuzu_like("citron", "Citron (Switch)", "citron", "org.citron_emu.citron"),
        yuzu_like("sudachi", "Sudachi (Switch)", "sudachi", "org.sudachi_emu.sudachi"),
        yuzu_like("suyu", "Suyu (Switch)", "suyu", "org.suyu_emu.suyu"),
        yuzu_like("yuzu", "yuzu (Switch)", "yuzu", "org.yuzu_emu.yuzu"),
        Preset {
            id: "cemu",
            name: "Cemu (Wii U)",
            bases: vec![data.join("Cemu"), fp("info.cemu.Cemu").join("data/Cemu"), app.join("Cemu")],
            dirs: &["mlc01/usr/save"],
        },
        Preset {
            id: "azahar",
            name: "Azahar / Citra (3DS)",
            bases: vec![
                data.join("azahar-emu"),
                data.join("citra-emu"),
                data.join("lime3ds-emu"),
                fp("org.azahar_emu.Azahar").join("data/azahar-emu"),
                app.join("Azahar"),
                app.join("Citra"),
            ],
            dirs: &["sdmc/Nintendo 3DS", "states"],
        },
        Preset {
            id: "vita3k",
            name: "Vita3K (PS Vita)",
            bases: vec![data.join("Vita3K/Vita3K"), app.join("Vita3K/Vita3K")],
            dirs: &["ux0/user/00/savedata"],
        },
        Preset {
            id: "scummvm",
            name: "ScummVM",
            bases: vec![data.join("scummvm"), fp("org.scummvm.ScummVM").join("data/scummvm"), app.join("ScummVM")],
            dirs: &["saves", "Saved games"],
        },
        Preset {
            id: "shadps4",
            name: "shadPS4 (PlayStation 4)",
            bases: vec![data.join("shadPS4"), fp("net.shadps4.shadPS4").join("data/shadPS4"), app.join("shadPS4")],
            dirs: &["user/savedata", "savedata"],
        },
        Preset {
            id: "zakuro",
            name: "Zakuro (PlayStation 4)",
            bases: vec![data.join("zakuro"), app.join("zakuro")],
            dirs: &["user/savedata", "savedata"],
        },
        Preset {
            id: "melonds",
            name: "melonDS (Nintendo DS)",
            bases: vec![cfg.join("melonDS"), fp("net.kuribo64.melonDS").join("config/melonDS"), app.join("melonDS")],
            dirs: &["saves", "savestates"],
        },
        Preset {
            id: "mgba",
            name: "mGBA (Game Boy Advance)",
            bases: vec![
                cfg.join("mgba"),
                cfg.join("mgba/mgba"),
                fp("io.mgba.mGBA").join("config/mgba"),
                app.join("mGBA"),
            ],
            dirs: &["saves", "savestates"],
        },
        Preset { id: "xenia", name: "Xenia (Xbox 360)", bases: vec![docs.join("Xenia")], dirs: &["content"] },
    ]
}

/// Per-title games for emulators that keep every game's saves in one folder, and what the
/// titles don't cover (shared memory cards, save states by id) — that stays with the emulator.
fn split(id: &str, base: &std::path::Path) -> emusplit::Split {
    match id {
        "retroarch" => emusplit::Split::titles(emusplit::retroarch(base)),
        "dolphin" => emusplit::dolphin(base),
        "ppsspp" => emusplit::Split::titles(emusplit::sfo_games(
            "ppsspp",
            "PPSSPP",
            base,
            &base.join("PSP/SAVEDATA"),
            Some(&base.join("PSP/PPSSPP_STATE")),
        )),
        "pcsx2" => emusplit::pcsx2(base),
        "duckstation" => emusplit::duckstation(base),
        _ => emusplit::Split::default(),
    }
}

pub fn scan(cfg: &crate::config::Scan) -> Found {
    let mut found = Found::new(Launcher::Emulator, true);
    let mut presets = presets();
    for spec in &cfg.extra_emulator_roots {
        if let Some((id, path)) = spec.split_once('=')
            && let Some(p) = presets.iter_mut().find(|p| p.id.eq_ignore_ascii_case(id.trim()))
        {
            let base = crate::util::expand_tilde(Path::new(path.trim()));
            if base.is_absolute() {
                p.bases.push(base);
                continue;
            }
        }
        found.status.error = Some(format!(
            "Invalid emulator location ‘{spec}’. Use an emulator ID and an absolute path, e.g. retroarch=~/Games/RetroArch"
        ));
    }
    for p in presets {
        for base in existing_dirs(p.bases.iter().cloned()) {
            scan_install(&mut found, &p, &base, cfg.split_emulator_saves);
        }
    }
    found
}

fn scan_install(found: &mut Found, p: &Preset, base: &Path, split_titles: bool) {
    let dirs: Vec<_> = match p.id {
        "retroarch" => emusplit::retroarch_roots(base),
        "pcsx2" => {
            let (cards, states, mut external) = emusplit::pcsx2_paths(base);
            external.extend([cards, states].into_iter().filter(|p| p.is_dir()));
            external
        }
        "mgba" | "melonds" => {
            let mut paths: Vec<_> = p.dirs.iter().map(|d| base.join(d)).collect();
            let file = if p.id == "mgba" { "config.ini" } else { "melonDS.toml" };
            if let Ok(config) = std::fs::read_to_string(base.join(file)) {
                for line in config.lines() {
                    let Some((key, value)) = line.split_once('=') else { continue };
                    let value = value.trim().trim_matches('"');
                    if !value.is_empty()
                        && matches!(key.trim(), "savegamePath" | "savestatePath" | "SaveFilePath" | "SavestatePath")
                    {
                        paths.push(base.join(crate::util::expand_tilde(Path::new(value))));
                    }
                }
            }
            existing_dirs(paths)
        }
        "rpcs3" => std::fs::read_dir(base.join("dev_hdd0/home"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path().join("savedata"))
            .filter(|p| p.is_dir())
            .collect(),
        _ => p.dirs.iter().map(|d| base.join(d)).filter(|d| d.is_dir()).collect(),
    };
    if dirs.is_empty() {
        return;
    }
    found.root(base);
    let mut shared = dirs;
    let mut split_any = false;
    if split_titles && p.id == "rpcs3" {
        shared.retain(|dir| {
            let titles = emusplit::sfo_games("rpcs3", "RPCS3", base, dir, None);
            let empty = titles.is_empty();
            split_any |= !empty;
            found.games.extend(titles);
            empty
        });
    } else if split_titles {
        let parts = split(p.id, base);
        if !parts.titles.is_empty() {
            found.games.extend(parts.titles);
            shared = parts.rest;
            split_any = true;
        }
    }
    if !shared.is_empty() {
        found.games.push(Detected {
            key: format!("emu:{}", p.id),
            title: if split_any { format!("{} — shared cards and states", p.name) } else { p.name.into() },
            launcher: Some(Launcher::Emulator),
            store_id: p.id.into(),
            platform: crate::util::os_name().into(),
            install_dir: Some(base.to_owned()),
            include: match p.id {
                "mgba" => vec!["*.sav".into(), "*.ss?".into(), "*.rtc".into()],
                "melonds" => vec!["*.sav".into(), "*.ml?".into(), "*.ml??".into()],
                _ => vec![],
            },
            saves: shared
                .into_iter()
                .map(|path| SaveCandidate { path, origin: Origin::Launcher, tags: vec!["save".into()] })
                .collect(),
            ..Default::default()
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn portable_retroarch_custom_directories_and_duplicate_installs() {
        let t = tempfile::tempdir().unwrap();
        let p = presets().into_iter().find(|p| p.id == "retroarch").unwrap();
        let mut f = Found::new(Launcher::Emulator, true);
        for name in ["native", "portable"] {
            let base = t.path().join(name);
            std::fs::create_dir_all(base.join("cards/core/roms")).unwrap();
            std::fs::create_dir_all(base.join("snapshots")).unwrap();
            std::fs::write(
                base.join("retroarch.cfg"),
                "savefile_directory = \":/cards\"\nsavestate_directory = \"snapshots\"",
            )
            .unwrap();
            std::fs::write(base.join("cards/core/roms/Game.SRM"), "one").unwrap();
            std::fs::write(base.join("snapshots/Game.STATE3"), "two").unwrap();
            scan_install(&mut f, &p, &base, true);
        }
        super::super::merge_games(&mut f.games);
        assert_eq!(f.games.len(), 1);
        assert_eq!(f.games[0].saves.len(), 4);
        let g = &f.games[0];
        for save in &g.saves {
            assert_eq!(
                bfr::port::iter_backup_files(save.path.clone(), Some(g.include.clone()), None).unwrap().len(),
                1
            );
        }
    }
}
