//! Per-title emulator saves (ADR-023): emulators that keep every game's saves in one folder
//! become one Bonfire game per title, so each has its own timeline, restore and sync.
//!
//! * **RetroArch**: `saves/<rom name>.srm|.sav|…` and `states/<rom name>.state*` (also in
//!   per-core subfolders) — one game per ROM name.
//! * **Dolphin**: Wii saves per title folder (`Wii/title/00010000/<id>/data`, the title read
//!   from the save's own `banner.bin`) and GameCube GCI saves (`GC/<region>/Card A/*.gci`,
//!   grouped by game code, the title read from the save's comment).
//! * **PPSSPP / RPCS3**: save folders grouped by game id, the title read from `PARAM.SFO`.
//! * **PCSX2**: folder memory cards (`memcards/<card>.ps2/`) hold one folder per save, named
//!   after the game's serial; grouped by serial, the title read from the save's `icon.sys`
//!   (Shift-JIS), with the save states (`sstates/<serial> (<crc>).NN.p2s`).
//! * **DuckStation**: per-game memory cards (`memcards/<title>_1.mcd`).
//!
//! Games share the emulator's folders and are told apart by include globs.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::model::{Detected, Launcher, Origin, SaveCandidate};

/// Per-title games, and paths that belong to no single title (kept with the emulator).
#[derive(Default)]
pub struct Split {
    pub titles: Vec<Detected>,
    pub rest: Vec<PathBuf>,
}

impl Split {
    pub fn titles(titles: Vec<Detected>) -> Split {
        Split { titles, rest: Vec::new() }
    }
}

/// An fnmatch pattern matching `s` literally.
pub fn glob_escape(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '[' => "[[]".to_string(),
            '*' => "[*]".to_string(),
            '?' => "[?]".to_string(),
            c => c.to_string(),
        })
        .collect()
}

/// `Super Metroid (Japan, USA) (En,Ja)` -> `Super Metroid`.
pub fn clean_title(stem: &str) -> String {
    let mut out = String::new();
    let mut depth = 0i32;
    for c in stem.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = (depth - 1).max(0),
            c if depth == 0 => out.push(c),
            _ => {}
        }
    }
    let t = out.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.is_empty() { stem.trim().to_string() } else { t }
}

fn game(
    emu: &str,
    emu_name: &str,
    id: &str,
    title: String,
    roots: Vec<PathBuf>,
    include: Vec<String>,
    install: &Path,
) -> Detected {
    Detected {
        key: format!("emu:{emu}:{}", crate::util::slug(id)),
        title: format!("{title} ({emu_name})"),
        launcher: Some(Launcher::Emulator),
        store_id: emu.to_string(),
        platform: crate::util::os_name().into(),
        install_dir: Some(install.to_path_buf()),
        saves: roots
            .into_iter()
            .map(|path| SaveCandidate { path, origin: Origin::Launcher, tags: vec!["save".into()] })
            .collect(),
        include,
        ..Detected::default()
    }
}

// ---- RetroArch -------------------------------------------------------------------

const RA_SAVE_EXT: &[&str] = &[
    "srm", "sav", "rtc", "mcd", "eep", "fla", "sra", "mpk", "nv", "dsv", "psrm", "bsv", "nvram", "brm", "mcr", "sram",
];

/// The ROM name a RetroArch save or state file belongs to.
pub fn retroarch_stem(file_name: &str) -> Option<String> {
    let lower = file_name.to_ascii_lowercase();
    let name = lower.strip_suffix(".png").unwrap_or(&lower);
    if let Some(i) = name.rfind(".state") {
        let rest = &name[i + 6..];
        if rest.is_empty() || rest == ".auto" || rest.chars().all(|c| c.is_ascii_digit()) {
            return Some(file_name[..i].to_string()).filter(|s| !s.is_empty());
        }
    }
    let (stem, ext) = name.rsplit_once('.')?;
    RA_SAVE_EXT
        .contains(&ext.to_ascii_lowercase().as_str())
        .then(|| file_name[..stem.len()].to_string())
        .filter(|s| !s.is_empty())
}

/// Portable RetroArch installations can redirect either directory separately.
/// A colon prefix is relative to the RetroArch installation, not the current process.
pub fn retroarch_roots(base: &Path) -> Vec<PathBuf> {
    let cfg = std::fs::read_to_string(base.join("retroarch.cfg")).unwrap_or_default();
    let mut roots = Vec::new();
    for (key, default) in [("savefile_directory", "saves"), ("savestate_directory", "states")] {
        let value = cfg.lines().rev().find_map(|line| {
            let (k, v) = line.split_once('=')?;
            (k.trim() == key).then(|| v.trim().trim_matches('"'))
        });
        let path = match value {
            None | Some("" | "default") => base.join(default),
            Some(v) => {
                let clean = v.replace('\\', "/");
                let rel = clean.strip_prefix(":/").unwrap_or(&clean);
                base.join(crate::util::expand_tilde(Path::new(rel)))
            }
        };
        if path.is_dir() && !roots.contains(&path) {
            roots.push(path);
        }
    }
    roots
}

/// Measure a shared folder once, assigning each file to its own ROM.
pub(crate) fn retroarch_stats(root: &Path) -> std::collections::HashMap<String, crate::util::DirStats> {
    let mut by_title = std::collections::HashMap::<String, crate::util::DirStats>::new();
    for entry in walkdir::WalkDir::new(root).into_iter().filter_map(Result::ok) {
        if entry.file_type().is_file()
            && let Some(stem) = retroarch_stem(&entry.file_name().to_string_lossy())
            && let Ok(m) = entry.metadata()
        {
            let stats = by_title.entry(crate::util::slug(&stem)).or_default();
            stats.files += 1;
            stats.bytes += m.len();
            if let Ok(t) = m.modified() {
                stats.newest = Some(stats.newest.map_or(t, |n| n.max(t)));
            }
        }
    }
    by_title
}

pub fn retroarch(base: &Path) -> Vec<Detected> {
    let roots = retroarch_roots(base);
    let mut stems: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for r in &roots {
        for entry in
            walkdir::WalkDir::new(r).max_depth(8).into_iter().filter_map(Result::ok).filter(|e| e.file_type().is_file())
        {
            let name = entry.file_name().to_string_lossy();
            if let Some(stem) = retroarch_stem(&name) {
                let ext = &name[stem.len()..];
                let pattern = if ext.to_ascii_lowercase().starts_with(".state") {
                    format!("{}{}*", glob_escape(&stem), &ext[..6])
                } else {
                    glob_escape(&name)
                };
                let patterns = stems.entry(stem).or_default();
                patterns.push(format!("*/{pattern}"));
                patterns.push(pattern);
            }
        }
    }
    stems
        .into_iter()
        .map(|(stem, mut include)| {
            // Include future save slots, even when only SRAM exists at scan time.
            let escaped = glob_escape(&stem);
            for ext in RA_SAVE_EXT.iter().copied().chain(["state*"]) {
                include.extend([format!("{escaped}.{ext}"), format!("*/{escaped}.{ext}")]);
            }
            include.sort();
            include.dedup();
            game("retroarch", "RetroArch", &stem, clean_title(&stem), roots.clone(), include, base)
        })
        .collect()
}

// ---- Dolphin ------------------------------------------------------------------------

/// The title in a Wii save's `banner.bin` (UTF-16BE at 0x20).
pub fn wii_banner_title(bytes: &[u8]) -> Option<String> {
    if bytes.len() < 0xA0 || &bytes[..4] != b"WIBN" {
        return None;
    }
    let units: Vec<u16> = bytes[0x20..0x60]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_be_bytes([c[0], c[1]]))
        .take_while(|u| *u != 0)
        .collect();
    let t = String::from_utf16_lossy(&units).trim().to_string();
    (!t.is_empty()).then_some(t)
}

/// `(game id (6), title)` of a GameCube GCI save.
pub fn gci_info(bytes: &[u8]) -> Option<(String, String)> {
    if bytes.len() < 0x40 {
        return None;
    }
    let id: String = bytes[..6].iter().map(|b| *b as char).collect();
    if !id.chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    let addr = u32::from_be_bytes([bytes[0x3C], bytes[0x3D], bytes[0x3E], bytes[0x3F]]) as usize;
    let title = bytes
        .get(0x40 + addr..0x40 + addr + 32)
        .map(|t| {
            let end = t.iter().position(|b| *b == 0).unwrap_or(t.len());
            t[..end].iter().map(|b| *b as char).collect::<String>().trim().to_string()
        })
        .filter(|t| !t.is_empty() && t.chars().all(|c| !c.is_control()))
        .unwrap_or_else(|| id.clone());
    Some((id, title))
}

pub fn dolphin(base: &Path) -> Split {
    let mut out = Vec::new();
    let states = base.join("StateSaves");
    // Wii: one folder per title.
    if let Ok(rd) = std::fs::read_dir(base.join("Wii/title/00010000")) {
        let mut titles: Vec<PathBuf> = rd.filter_map(Result::ok).map(|e| e.path()).collect();
        titles.sort();
        for t in titles {
            let data = t.join("data");
            let Some(hex) = t.file_name().map(|n| n.to_string_lossy().into_owned()) else { continue };
            if !data.is_dir() {
                continue;
            }
            let Ok(raw) = hex::decode(&hex) else { continue };
            let id: String = raw.iter().map(|b| *b as char).collect();
            if id.len() != 4 || !id.chars().all(|c| c.is_ascii_alphanumeric()) {
                continue;
            }
            let title = std::fs::read(data.join("banner.bin"))
                .ok()
                .and_then(|b| wii_banner_title(&b))
                .unwrap_or_else(|| id.clone());
            // The whole title folder (globs would apply to every root, so states stay with
            // the emulator).
            out.push(game("dolphin", "Dolphin", &id, title, vec![data], Vec::new(), base));
        }
    }
    // GameCube: GCI folders, grouped by game id.
    let mut gc: BTreeMap<String, (String, Vec<PathBuf>)> = BTreeMap::new();
    if let Ok(regions) = std::fs::read_dir(base.join("GC")) {
        for region in regions.filter_map(Result::ok).map(|e| e.path()).filter(|p| p.is_dir()) {
            for card in ["Card A", "Card B"] {
                let dir = region.join(card);
                let Ok(rd) = std::fs::read_dir(&dir) else { continue };
                for f in rd.filter_map(Result::ok).map(|e| e.path()) {
                    if !f.extension().is_some_and(|e| e.eq_ignore_ascii_case("gci")) {
                        continue;
                    }
                    let Some((id, title)) = std::fs::read(&f).ok().and_then(|b| gci_info(&b)) else { continue };
                    let entry = gc.entry(id).or_insert_with(|| (title, Vec::new()));
                    if !entry.1.contains(&dir) {
                        entry.1.push(dir.clone());
                    }
                }
            }
        }
    }
    for (id, (title, mut roots)) in gc {
        // Dolphin names GCI files `<maker>-<game code>-<name>.gci`.
        let mut include = vec![format!("{}-{}-*", glob_escape(&id[4..]), glob_escape(&id[..4]))];
        if states.is_dir() {
            roots.push(states.clone());
            include.push(format!("{}.s*", glob_escape(&id)));
        }
        out.push(game("dolphin", "Dolphin", &id, title, roots, include, base));
    }
    // Raw memory cards and save states (Wii titles' states are not split) stay together.
    let mut rest: Vec<PathBuf> = std::fs::read_dir(base.join("GC"))
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|f| f.extension().is_some_and(|e| e.eq_ignore_ascii_case("raw")))
        .collect();
    if states.is_dir() {
        rest.push(states);
    }
    Split { titles: out, rest }
}

// ---- PCSX2 (folder memory cards) ------------------------------------------------------

/// Full-width forms (as PS2 saves write Latin letters) to plain ASCII.
fn narrow(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '\u{FF01}'..='\u{FF5E}' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
            '\u{3000}' => ' ',
            c => c,
        })
        .collect()
}

/// The title in a PS2 save's `icon.sys` (Shift-JIS at 0xC0, its two lines joined).
pub fn ps2_icon_title(bytes: &[u8]) -> Option<String> {
    if bytes.len() < 0xC0 + 68 || &bytes[..4] != b"PS2D" {
        return None;
    }
    let raw = &bytes[0xC0..0xC0 + 68];
    let end = raw.iter().position(|b| *b == 0).unwrap_or(raw.len());
    let brk = (u16::from_le_bytes([bytes[6], bytes[7]]) as usize).min(end);
    let decode = |b: &[u8]| narrow(&encoding_rs::SHIFT_JIS.decode_without_bom_handling(b).0);
    let t = format!("{} {}", decode(&raw[..brk]), decode(&raw[brk..end]));
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    (!t.is_empty()).then_some(t)
}

/// `BASLUS-21005KH1` -> `SLUS-21005`: a save folder's game serial.
pub fn ps2_serial(dir_name: &str) -> Option<String> {
    let s = dir_name.get(2..12)?;
    let (a, b) = s.split_at_checked(4)?;
    (a.chars().all(|c| c.is_ascii_alphabetic()) && b.starts_with('-') && b[1..].chars().all(|c| c.is_ascii_digit()))
        .then(|| s.to_string())
}

/// PCSX2 can move its two save directories independently.
pub fn pcsx2_paths(base: &Path) -> (PathBuf, PathBuf, Vec<PathBuf>) {
    let mut cards = base.join("memcards");
    let mut states = base.join("sstates");
    let mut slots = Vec::new();
    let ini = ["inis/PCSX2.ini", "PCSX2.ini", "inis/PCSX2_ui.ini"]
        .into_iter()
        .find_map(|name| std::fs::read_to_string(base.join(name)).ok())
        .unwrap_or_default();
    let mut section = "";
    for line in ini.trim_start_matches('\u{feff}').lines().map(str::trim) {
        if line.starts_with('[') {
            section = line.trim_matches(['[', ']']);
        } else if let Some((k, v)) = line.split_once('=') {
            let value = v.trim().trim_matches('"');
            if value.is_empty() || value == "." {
                continue;
            }
            let path = crate::util::expand_tilde(Path::new(value));
            let resolve = || {
                let dir = base.join(&path);
                dir.canonicalize().unwrap_or(dir)
            };
            match (section, k.trim()) {
                ("Folders", "MemoryCards") => cards = resolve(),
                ("Folders", "Savestates" | "SaveStates") => states = resolve(),
                ("MemoryCards", name) if name.ends_with("_Filename") && path.is_absolute() => slots.push(path),
                _ => {}
            }
        }
    }
    slots.retain(|p| p.exists() && !p.starts_with(&cards));
    (cards, states, slots)
}

pub fn pcsx2(base: &Path) -> Split {
    let (card_path, states, external) = pcsx2_paths(base);
    let mut games: BTreeMap<String, (Option<String>, Vec<PathBuf>)> = BTreeMap::new();
    let mut rest = Vec::new();
    let cards = std::fs::read_dir(&card_path).into_iter().flatten().flatten().map(|e| e.path());
    for card in cards.chain(external) {
        if card.is_file() {
            // A raw 8 MB card holds every game in one file.
            if card.extension().is_some_and(|e| e.eq_ignore_ascii_case("ps2")) {
                rest.push(card);
            }
            continue;
        }
        let Ok(saves) = std::fs::read_dir(&card) else { continue };
        for save in saves.filter_map(Result::ok).map(|e| e.path()).filter(|p| p.is_dir()) {
            let Some(serial) = save.file_name().and_then(|n| ps2_serial(&n.to_string_lossy())) else {
                rest.push(save);
                continue;
            };
            let title = std::fs::read(save.join("icon.sys")).ok().and_then(|b| ps2_icon_title(&b));
            let g = games.entry(serial).or_insert((None, Vec::new()));
            if g.0.is_none() {
                g.0 = title;
            }
            if !g.1.contains(&card) {
                g.1.push(card.clone());
            }
        }
    }
    // A game can have a state and no folder card.
    for entry in std::fs::read_dir(&states).into_iter().flatten().flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if let Some((serial, _)) = name.split_once(" (")
            && serial.len() == 10
            && ps2_serial(&format!("XX{serial}")).is_some()
            && name.to_ascii_lowercase().contains(".p2s")
        {
            games.entry(serial.to_owned()).or_default();
        } else {
            rest.push(path);
        }
    }
    let titles = games
        .into_iter()
        .map(|(serial, (title, mut roots))| {
            let e = glob_escape(&serial);
            // Save folders are `<2-letter region><serial>…`, states `<serial> (<crc>).NN.p2s`.
            let mut include = vec![format!("??{e}*")];
            if states.is_dir() {
                roots.push(states.clone());
                include.push(format!("{e} (*"));
            }
            game("pcsx2", "PCSX2", &serial, title.unwrap_or_else(|| serial.clone()), roots, include, base)
        })
        .collect();
    Split { titles, rest }
}

// ---- DuckStation (per-game memory cards) ------------------------------------------------

/// `Crash Bandicoot (USA)_1.mcd` -> `Crash Bandicoot (USA)`; shared cards -> `None`.
pub fn duckstation_card(file_name: &str) -> Option<String> {
    let stem = file_name.strip_suffix(".mcd").or_else(|| file_name.strip_suffix(".MCD"))?;
    let (name, slot) = stem.rsplit_once('_')?;
    (slot.chars().all(|c| c.is_ascii_digit()) && !name.is_empty() && !name.eq_ignore_ascii_case("shared_card"))
        .then(|| name.to_string())
}

pub fn duckstation(base: &Path) -> Split {
    let cards = base.join("memcards");
    let Ok(rd) = std::fs::read_dir(&cards) else { return Split::default() };
    let mut names: Vec<String> = Vec::new();
    let mut rest = Vec::new();
    for f in rd.filter_map(Result::ok).map(|e| e.path()).filter(|p| p.is_file()) {
        let n = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        match duckstation_card(&n) {
            Some(name) if !names.contains(&name) => names.push(name),
            Some(_) => {}
            None => rest.push(f),
        }
    }
    names.sort();
    if base.join("savestates").is_dir() {
        rest.push(base.join("savestates"));
    }
    let titles = names
        .into_iter()
        .map(|name| {
            game(
                "duckstation",
                "DuckStation",
                &name,
                clean_title(&name),
                vec![cards.clone()],
                vec![format!("{}_*.mcd", glob_escape(&name))],
                base,
            )
        })
        .collect();
    Split { titles, rest }
}

// ---- PPSSPP / RPCS3 (PARAM.SFO) -------------------------------------------------------

/// A value of a PlayStation `PARAM.SFO`.
pub fn sfo_value(bytes: &[u8], key: &str) -> Option<String> {
    if bytes.len() < 20 || &bytes[..4] != b"\0PSF" {
        return None;
    }
    let u32_at = |o: usize| bytes.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let u16_at = |o: usize| bytes.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize);
    let (keys, data, n) = (u32_at(8)?, u32_at(12)?, u32_at(16)?);
    for i in 0..n.min(256) {
        let e = 20 + i * 16;
        let k = keys + u16_at(e)?;
        let name_end = bytes.get(k..)?.iter().position(|b| *b == 0)? + k;
        if &bytes[k..name_end] != key.as_bytes() {
            continue;
        }
        let len = u32_at(e + 4)?;
        let off = data + u32_at(e + 12)?;
        let v = bytes.get(off..off + len)?;
        let end = v.iter().position(|b| *b == 0).unwrap_or(v.len());
        let s = String::from_utf8_lossy(&v[..end]).trim().to_string();
        return (!s.is_empty()).then_some(s);
    }
    None
}

/// Save folders named `<9-character game id><anything>`, grouped by game.
pub fn sfo_games(emu: &str, emu_name: &str, base: &Path, savedata: &Path, states: Option<&Path>) -> Vec<Detected> {
    let mut groups: BTreeMap<String, (Option<String>, Vec<String>)> = BTreeMap::new();
    let Ok(rd) = std::fs::read_dir(savedata) else { return Vec::new() };
    for d in rd.filter_map(Result::ok).map(|e| e.path()).filter(|p| p.is_dir()) {
        let Some(name) = d.file_name().map(|n| n.to_string_lossy().into_owned()) else { continue };
        let Some(serial) = name.get(..9).filter(|s| s.chars().all(|c| c.is_ascii_alphanumeric())) else { continue };
        let id = serial.to_string();
        let title = std::fs::read(d.join("PARAM.SFO")).ok().and_then(|b| sfo_value(&b, "TITLE"));
        let g = groups.entry(id).or_insert((None, Vec::new()));
        if g.0.is_none() {
            g.0 = title;
        }
        g.1.push(name);
    }
    groups
        .into_iter()
        .map(|(id, (title, _dirs))| {
            let mut roots = vec![savedata.to_path_buf()];
            let mut include = vec![format!("{}*", glob_escape(&id))];
            if let Some(s) = states.filter(|s| s.is_dir()) {
                roots.push(s.to_path_buf());
                include.push(format!("{}*", glob_escape(&id)));
            }
            include.dedup();
            game(emu, emu_name, &id, title.unwrap_or_else(|| id.clone()), roots, include, base)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retroarch_names() {
        assert_eq!(retroarch_stem("Super Metroid (USA).srm").as_deref(), Some("Super Metroid (USA)"));
        assert_eq!(retroarch_stem("Mr. Do! (USA).state3").as_deref(), Some("Mr. Do! (USA)"));
        assert_eq!(retroarch_stem("Zelda.state.auto").as_deref(), Some("Zelda"));
        assert_eq!(retroarch_stem("Zelda.state.png").as_deref(), Some("Zelda"));
        assert_eq!(retroarch_stem("Zelda.state").as_deref(), Some("Zelda"));
        assert_eq!(retroarch_stem("notes.txt"), None);
        assert_eq!(clean_title("Super Metroid (Japan, USA) (En,Ja)"), "Super Metroid");
        assert_eq!(clean_title("[BIOS] (x)"), "[BIOS] (x)");
        assert_eq!(glob_escape("A [b] *c?"), "A [[]b] [*]c[?]");
    }

    #[test]
    fn retroarch_split_backs_up_only_its_own_files() {
        let t = tempfile::tempdir().unwrap();
        let base = t.path();
        std::fs::create_dir_all(base.join("saves/Snes9x")).unwrap();
        std::fs::create_dir_all(base.join("states")).unwrap();
        std::fs::write(base.join("saves/Snes9x/Super Metroid (USA).srm"), b"a").unwrap();
        std::fs::write(base.join("saves/Chrono [T] (USA).srm"), b"b").unwrap();
        std::fs::write(base.join("states/Super Metroid (USA).state1"), b"c").unwrap();
        let games = retroarch(base);
        assert_eq!(games.len(), 2);
        let sm = games.iter().find(|g| g.title.starts_with("Super Metroid")).unwrap();
        assert_eq!(sm.title, "Super Metroid (RetroArch)");
        let mut files: Vec<String> = Vec::new();
        for root in sm.saves.iter().map(|s| s.path.clone()) {
            for f in bfr::port::iter_backup_files(root.clone(), Some(sm.include.clone()), Some(vec![])).unwrap() {
                files.push(f.file_name().unwrap().to_string_lossy().into_owned());
            }
        }
        files.sort();
        assert_eq!(files, vec!["Super Metroid (USA).srm", "Super Metroid (USA).state1"]);
        let ct = games.iter().find(|g| g.title.starts_with("Chrono")).unwrap();
        let got = bfr::port::iter_backup_files(base.join("saves"), Some(ct.include.clone()), Some(vec![])).unwrap();
        assert_eq!(got.len(), 1, "brackets in names are matched literally");
    }

    #[test]
    fn sfo_and_gci_and_banner() {
        // PARAM.SFO with one key: TITLE = "Patapon".
        let mut sfo = Vec::new();
        sfo.extend_from_slice(b"\0PSF");
        sfo.extend_from_slice(&0x0101u32.to_le_bytes());
        sfo.extend_from_slice(&(20u32 + 16).to_le_bytes()); // key table
        sfo.extend_from_slice(&(20u32 + 16 + 8).to_le_bytes()); // data table
        sfo.extend_from_slice(&1u32.to_le_bytes());
        sfo.extend_from_slice(&0u16.to_le_bytes());
        sfo.extend_from_slice(&0x0204u16.to_le_bytes());
        sfo.extend_from_slice(&8u32.to_le_bytes());
        sfo.extend_from_slice(&8u32.to_le_bytes());
        sfo.extend_from_slice(&0u32.to_le_bytes());
        sfo.extend_from_slice(b"TITLE\0\0\0");
        sfo.extend_from_slice(b"Patapon\0");
        assert_eq!(sfo_value(&sfo, "TITLE").as_deref(), Some("Patapon"));
        assert_eq!(sfo_value(&sfo, "SUB_TITLE"), None);

        let mut gci = vec![0u8; 0x40 + 64];
        gci[..6].copy_from_slice(b"GALE01");
        gci[0x40..0x40 + 15].copy_from_slice(b"Super Smash Bro");
        assert_eq!(gci_info(&gci), Some(("GALE01".into(), "Super Smash Bro".into())));

        let mut banner = vec![0u8; 0xA0];
        banner[..4].copy_from_slice(b"WIBN");
        for (i, c) in "Wii Sports".encode_utf16().enumerate() {
            banner[0x20 + i * 2..0x22 + i * 2].copy_from_slice(&c.to_be_bytes());
        }
        assert_eq!(wii_banner_title(&banner).as_deref(), Some("Wii Sports"));
    }

    #[test]
    fn pcsx2_folder_cards_by_serial() {
        let t = tempfile::tempdir().unwrap();
        let base = t.path();
        let card = base.join("memcards/Mcd001.ps2");
        let kh = card.join("BASLUS-21005KH1");
        let ff = card.join("BASLUS-20963FF12");
        std::fs::create_dir_all(&kh).unwrap();
        std::fs::create_dir_all(&ff).unwrap();
        std::fs::write(card.join("_pcsx2_superblock"), b"x").unwrap();
        std::fs::write(kh.join("data"), b"kh").unwrap();
        std::fs::write(ff.join("data"), b"ff").unwrap();
        // icon.sys with a full-width Shift-JIS title on two lines.
        let mut icon = vec![0u8; 0xC0 + 68];
        icon[..4].copy_from_slice(b"PS2D");
        let (line1, _, _) = encoding_rs::SHIFT_JIS.encode("ＫＩＮＧＤＯＭ");
        let (line2, _, _) = encoding_rs::SHIFT_JIS.encode("ＨＥＡＲＴＳ");
        icon[6..8].copy_from_slice(&(line1.len() as u16).to_le_bytes());
        icon[0xC0..0xC0 + line1.len()].copy_from_slice(&line1);
        icon[0xC0 + line1.len()..0xC0 + line1.len() + line2.len()].copy_from_slice(&line2);
        std::fs::write(kh.join("icon.sys"), &icon).unwrap();
        std::fs::create_dir_all(base.join("sstates")).unwrap();
        std::fs::write(base.join("sstates/SLUS-21005 (C0FFEE00).01.p2s"), b"state").unwrap();
        std::fs::write(base.join("memcards/Mcd002.ps2"), b"raw card").unwrap();

        let split = pcsx2(base);
        assert_eq!(split.titles.len(), 2);
        let kh_game = split.titles.iter().find(|g| g.key == "emu:pcsx2:slus-21005").unwrap();
        assert_eq!(kh_game.title, "KINGDOM HEARTS (PCSX2)");
        let mut files = Vec::new();
        for root in kh_game.saves.iter().map(|s| s.path.clone()) {
            for f in bfr::port::iter_backup_files(root.clone(), Some(kh_game.include.clone()), Some(vec![])).unwrap() {
                files.push(f.strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/"));
            }
        }
        files.sort();
        assert_eq!(
            files,
            [
                "memcards/Mcd001.ps2/BASLUS-21005KH1/data",
                "memcards/Mcd001.ps2/BASLUS-21005KH1/icon.sys",
                "sstates/SLUS-21005 (C0FFEE00).01.p2s"
            ]
        );
        assert_eq!(split.rest, vec![base.join("memcards/Mcd002.ps2")]);
        assert_eq!(ps2_serial("BASLUS-21005KH1").as_deref(), Some("SLUS-21005"));
        assert_eq!(ps2_serial("_pcsx2_superblock"), None);
    }

    #[test]
    fn duckstation_per_game_cards() {
        let t = tempfile::tempdir().unwrap();
        let base = t.path();
        let cards = base.join("memcards");
        std::fs::create_dir_all(&cards).unwrap();
        for f in [
            "Crash Bandicoot (USA)_1.mcd",
            "Crash Bandicoot (USA)_2.mcd",
            "Spyro [Greatest Hits]_1.mcd",
            "shared_card_1.mcd",
        ] {
            std::fs::write(cards.join(f), b"card").unwrap();
        }
        let split = duckstation(base);
        let titles: Vec<&str> = split.titles.iter().map(|g| g.title.as_str()).collect();
        assert_eq!(titles, ["Crash Bandicoot (DuckStation)", "Spyro (DuckStation)"]);
        let spyro = &split.titles[1];
        let got = bfr::port::iter_backup_files(cards.clone(), Some(spyro.include.clone()), Some(vec![])).unwrap();
        assert_eq!(got.len(), 1, "brackets in names are matched literally");
        assert_eq!(split.rest, vec![cards.join("shared_card_1.mcd")]);
        assert_eq!(duckstation_card("shared_card_2.mcd"), None);
    }
}
