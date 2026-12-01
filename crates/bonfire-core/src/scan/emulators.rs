//! Emulator presets: where each emulator keeps saves (memory cards, NAND saves, save
//! states) on native installs, Flatpak and Windows. Each emulator is one backup source.

use std::path::PathBuf;

use super::Found;
use crate::model::{Detected, Launcher, Origin, SaveCandidate};
use crate::paths::{config_home, data_home, documents, flatpak_home, home};

/// `(id, name, [(base, relative save dirs...)])`.
struct Preset {
    id: &'static str,
    name: &'static str,
    /// Candidate base folders (first existing wins per relative dir).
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
            bases: vec![cfg.join("PCSX2"), fp("net.pcsx2.PCSX2").join("config/PCSX2"), docs.join("PCSX2")],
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
            bases: vec![cfg.join("Ryujinx"), fp("org.ryujinx.Ryujinx").join("config/Ryujinx"), app.join("Ryujinx")],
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
            dirs: &["user/savedata"],
        },
        Preset { id: "xenia", name: "Xenia (Xbox 360)", bases: vec![docs.join("Xenia")], dirs: &["content"] },
    ]
}

/// Per-title games for emulators that keep every game's saves in one folder.
fn split(id: &str, base: &std::path::Path) -> Vec<Detected> {
    use super::emusplit;
    match id {
        "retroarch" => emusplit::retroarch(base),
        "dolphin" => emusplit::dolphin(base),
        "ppsspp" => emusplit::sfo_games(
            "ppsspp",
            "PPSSPP",
            base,
            &base.join("PSP/SAVEDATA"),
            Some(&base.join("PSP/PPSSPP_STATE")),
        ),
        "rpcs3" => emusplit::sfo_games("rpcs3", "RPCS3", base, &base.join("dev_hdd0/home/00000001/savedata"), None),
        _ => Vec::new(),
    }
}

pub fn scan(split_titles: bool) -> Found {
    let mut found = Found::new(Launcher::Emulator, true);
    for p in presets() {
        let mut saves: Vec<SaveCandidate> = Vec::new();
        let mut install = None;
        for base in p.bases.iter().filter(|b| b.is_dir()) {
            for rel in p.dirs {
                let dir = base.join(rel);
                if dir.is_dir() && !saves.iter().any(|s| s.path == dir) {
                    install.get_or_insert_with(|| base.clone());
                    saves.push(SaveCandidate { path: dir, origin: Origin::Launcher, tags: vec!["save".into()] });
                }
            }
        }
        if saves.is_empty() {
            continue;
        }
        if let Some(b) = &install {
            found.root(b);
        }
        if split_titles && let Some(base) = &install {
            let titles = split(p.id, base);
            if !titles.is_empty() {
                // What the titles don't cover stays with the emulator: Dolphin's raw memory
                // cards and save states.
                if p.id == "dolphin" {
                    let mut rest: Vec<SaveCandidate> = std::fs::read_dir(base.join("GC"))
                        .into_iter()
                        .flatten()
                        .filter_map(Result::ok)
                        .map(|e| e.path())
                        .filter(|f| f.extension().is_some_and(|e| e.eq_ignore_ascii_case("raw")))
                        .map(|path| SaveCandidate { path, origin: Origin::Launcher, tags: vec!["save".into()] })
                        .collect();
                    if base.join("StateSaves").is_dir() {
                        rest.push(SaveCandidate {
                            path: base.join("StateSaves"),
                            origin: Origin::Launcher,
                            tags: vec!["save".into()],
                        });
                    }
                    if !rest.is_empty() {
                        found.games.push(Detected {
                            key: format!("emu:{}", p.id),
                            title: format!("{} — memory cards and states", p.name),
                            launcher: Some(Launcher::Emulator),
                            store_id: p.id.into(),
                            platform: crate::util::os_name().into(),
                            install_dir: install.clone(),
                            saves: rest,
                            ..Detected::default()
                        });
                    }
                }
                found.games.extend(titles);
                continue;
            }
        }
        found.games.push(Detected {
            key: format!("emu:{}", p.id),
            title: p.name.into(),
            launcher: Some(Launcher::Emulator),
            store_id: p.id.into(),
            platform: crate::util::os_name().into(),
            install_dir: install,
            saves,
            ..Detected::default()
        });
    }
    found
}
