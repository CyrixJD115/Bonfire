//! Windows registry saves (Ludusavi `registry` rules, ADR-020).
//!
//! Some games keep saves or settings in the registry (`HKEY_CURRENT_USER/Software/...`).
//! Bonfire exports those keys to a file — `<data>/registry/<game>/registry.reg` — which is
//! then backed up like any other save file (diffs, dedupe, hub sync all just work), and
//! imports it back after a restore.
//!
//! * **Wine / Proton prefixes**: the registry is plain text (`user.reg` for HKCU,
//!   `system.reg` for HKLM). The export holds the matching key blocks verbatim; import
//!   replaces those keys' blocks in the hive (a copy of the hive is kept as
//!   `<hive>.bonfire-bak`). The game must not be running while restoring.
//! * **Windows**: the keys are read and written through the Win32 registry API and exported
//!   as JSON.
//!
//! A sidecar `keys.json` records which keys and which prefix an export belongs to.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::engine::Bonfire;
use crate::model::{Detected, Game, Origin, SaveCandidate};
use crate::{Error, Result, util};

const EXPORT: &str = "registry.reg";
const SIDECAR: &str = "keys.json";

/// What an export holds.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Sidecar {
    /// Ludusavi key paths (`HKEY_CURRENT_USER/Software/Foo`).
    pub keys: Vec<String>,
    /// The Wine prefix, or `None` for the real Windows registry.
    pub prefix: Option<PathBuf>,
}

/// `<data>/registry/<game key slug>/`. The same on every device with the same data dir
/// layout, so a backup made elsewhere maps onto it.
pub fn export_dir(engine: &Bonfire, game_key: &str) -> PathBuf {
    engine.paths.data_dir.join("registry").join(util::slug(&game_key.replace(':', "-")))
}

/// During a scan: write the sidecar and a first export for a game with registry rules.
/// Returns the export file as a save location when there was anything to export.
pub fn prepare(engine: &Bonfire, d: &Detected) -> Option<SaveCandidate> {
    if d.registry.is_empty() {
        return None;
    }
    let prefix = d.wine_prefix.clone();
    if prefix.is_none() && !cfg!(windows) {
        return None;
    }
    let dir = export_dir(engine, &d.key);
    let side = Sidecar { keys: d.registry.clone(), prefix };
    let write = || -> Result<bool> {
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join(SIDECAR), serde_json::to_vec_pretty(&side)?)?;
        export_to(&side, &dir.join(EXPORT))
    };
    match write() {
        Ok(true) => {
            Some(SaveCandidate { path: dir.join(EXPORT), origin: Origin::Registry, tags: vec!["registry".into()] })
        }
        Ok(false) => {
            let _ = std::fs::remove_file(dir.join(EXPORT));
            None
        }
        Err(e) => {
            tracing::debug!("registry export for {}: {e}", d.title);
            None
        }
    }
}

/// Before a backup: re-export the game's keys (the file is only rewritten when they changed).
pub fn refresh_export(engine: &Bonfire, game: &Game) -> Result<()> {
    let dir = export_dir(engine, &game.key);
    let Ok(bytes) = std::fs::read(dir.join(SIDECAR)) else { return Ok(()) };
    let side: Sidecar = serde_json::from_slice(&bytes)?;
    export_to(&side, &dir.join(EXPORT))?;
    Ok(())
}

/// After a restore: import every restored export of this game. Returns the keys imported.
pub fn import_restored(engine: &Bonfire, game_id: i64, dests: &[PathBuf]) -> usize {
    let Ok(game) = engine.game(game_id) else { return 0 };
    let dir = export_dir(engine, &game.key);
    let mut n = 0;
    for d in dests.iter().filter(|d| d.starts_with(&dir) && d.file_name().is_some_and(|f| f == EXPORT)) {
        let side = std::fs::read(dir.join(SIDECAR)).ok().and_then(|b| serde_json::from_slice::<Sidecar>(&b).ok());
        let Some(side) = side else { continue };
        if engine.is_running(game_id) {
            engine.log(
                "warning",
                "restore",
                Some(game_id),
                &format!("{} is running: its registry keys were not restored (quit it and restore again)", game.title),
                serde_json::json!({}),
            );
            continue;
        }
        // Wine keeps the registry in memory and writes it back when its server exits: an
        // import while it runs would be overwritten. It exits a few seconds after the last
        // program in the prefix, so wait a little before giving up.
        if let Some(prefix) = &side.prefix
            && !wine::wait_until_idle(prefix, std::time::Duration::from_secs(30))
        {
            engine.log(
                "warning",
                "restore",
                Some(game_id),
                &format!(
                    "Wine is still running in {}'s prefix, so its registry keys were not restored. Close every program \
                     using it (or run `WINEPREFIX=\"{}\" wineserver -k`) and restore again.",
                    game.title,
                    prefix.display()
                ),
                serde_json::json!({"prefix": prefix}),
            );
            continue;
        }
        match import_from(&side, d) {
            Ok(k) => n += k,
            Err(e) => engine.log(
                "error",
                "restore",
                Some(game_id),
                &format!("Restoring the registry keys of {} failed: {e}", game.title),
                serde_json::json!({}),
            ),
        }
    }
    n
}

/// Write the export; `Ok(false)` when none of the keys exist. Only rewrites on change.
fn export_to(side: &Sidecar, out: &Path) -> Result<bool> {
    let text = match &side.prefix {
        Some(prefix) => wine::export(prefix, &side.keys)?,
        None => native::export(&side.keys)?,
    };
    let Some(text) = text else { return Ok(false) };
    if std::fs::read_to_string(out).ok().as_deref() != Some(text.as_str()) {
        let tmp = out.with_extension("reg.tmp");
        std::fs::write(&tmp, &text)?;
        std::fs::rename(tmp, out)?;
    }
    Ok(true)
}

fn import_from(side: &Sidecar, file: &Path) -> Result<usize> {
    let text = std::fs::read_to_string(file)?;
    match &side.prefix {
        Some(prefix) => wine::import(prefix, &side.keys, &text),
        None => native::import(&text),
    }
}

/// `HKEY_CURRENT_USER/Software/Foo` -> `(hive, path)`, `hive` = `HKCU` / `HKLM`.
pub fn split_key(key: &str) -> Option<(&'static str, String)> {
    let k = key.replace('\\', "/");
    let (root, rest) = k.split_once('/').unwrap_or((k.as_str(), ""));
    let hive = match root.to_ascii_uppercase().as_str() {
        "HKEY_CURRENT_USER" | "HKCU" => "HKCU",
        "HKEY_LOCAL_MACHINE" | "HKLM" => "HKLM",
        _ => return None,
    };
    let rest = rest.trim_matches('/');
    (!rest.is_empty()).then(|| (hive, rest.replace('/', "\\")))
}

/// The registry as Wine stores it in a prefix.
mod wine {
    use super::*;

    /// One `[key] timestamp` block of a hive file, verbatim.
    #[derive(Debug, Clone, PartialEq)]
    pub struct Block {
        /// Unescaped key path (`Software\Valve\Steam`).
        pub key: String,
        pub text: String,
    }

    /// Where a prefix's wineserver keeps its socket: `<tmp>/.wine-<uid>/server-<dev>-<inode>`
    /// of the prefix folder (`uid`: its owner — Wine refuses prefixes of other users).
    #[cfg(unix)]
    pub fn server_dir(prefix: &Path, tmp: &Path) -> Option<PathBuf> {
        use std::os::unix::fs::MetadataExt;
        let m = std::fs::metadata(prefix).ok()?;
        Some(tmp.join(format!(".wine-{}", m.uid())).join(format!("server-{:x}-{:x}", m.dev(), m.ino())))
    }

    /// Is a wineserver serving this prefix right now?
    #[cfg(unix)]
    pub fn server_running_in(prefix: &Path, tmp: &Path) -> bool {
        // A live server accepts connections; a stale socket file refuses them.
        let by_socket =
            server_dir(prefix, tmp).is_some_and(|d| std::os::unix::net::UnixStream::connect(d.join("socket")).is_ok());
        by_socket || server_process_for(prefix)
    }

    /// Fallback (Linux): a `wineserver` process whose `WINEPREFIX` is this prefix (Proton
    /// runs it inside the Steam runtime container, where `/tmp` may differ).
    #[cfg(target_os = "linux")]
    fn server_process_for(prefix: &Path) -> bool {
        let want = prefix.canonicalize().unwrap_or_else(|_| prefix.to_path_buf());
        let Ok(procs) = std::fs::read_dir("/proc") else { return false };
        procs.filter_map(std::result::Result::ok).any(|p| {
            let dir = p.path();
            let comm = std::fs::read_to_string(dir.join("comm")).unwrap_or_default();
            if !comm.trim().starts_with("wineserver") {
                return false;
            }
            let env = std::fs::read(dir.join("environ")).unwrap_or_default();
            env.split(|b| *b == 0).any(|kv| {
                kv.strip_prefix(b"WINEPREFIX=").is_some_and(|v| {
                    let p = PathBuf::from(String::from_utf8_lossy(v).trim_end_matches('/'));
                    p.canonicalize().unwrap_or(p) == want
                })
            })
        })
    }

    #[cfg(all(unix, not(target_os = "linux")))]
    fn server_process_for(_prefix: &Path) -> bool {
        false
    }

    /// Wait up to `max` for the prefix's wineserver to exit. `true`: nothing runs there.
    pub fn wait_until_idle(prefix: &Path, max: std::time::Duration) -> bool {
        #[cfg(unix)]
        {
            let tmp = Path::new("/tmp");
            let start = std::time::Instant::now();
            while server_running_in(prefix, tmp) {
                if start.elapsed() >= max {
                    return false;
                }
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
            true
        }
        #[cfg(not(unix))]
        {
            let _ = (prefix, max);
            true
        }
    }

    pub fn hive_file(prefix: &Path, hive: &str) -> PathBuf {
        prefix.join(if hive == "HKCU" { "user.reg" } else { "system.reg" })
    }

    /// Key paths in a hive for a Ludusavi key (HKLM software also under Wow6432Node).
    fn wanted(hive: &str, path: &str) -> Vec<String> {
        let mut v = vec![path.to_lowercase()];
        if hive == "HKLM"
            && let Some(rest) = path.strip_prefix("Software\\").or_else(|| path.strip_prefix("SOFTWARE\\"))
        {
            v.push(format!("software\\wow6432node\\{}", rest.to_lowercase()));
        }
        v
    }

    fn under(key: &str, wanted: &[String]) -> bool {
        let k = key.to_lowercase();
        wanted.iter().any(|w| k == *w || k.starts_with(&format!("{w}\\")))
    }

    /// Split a hive (or an export section) into its preamble and key blocks.
    pub fn parse(text: &str) -> (String, Vec<Block>) {
        let mut preamble = String::new();
        let mut blocks: Vec<Block> = Vec::new();
        for line in text.split_inclusive('\n') {
            if let Some(rest) = line.strip_prefix('[') {
                let inner = rest.rsplit_once(']').map_or("", |(k, _)| k);
                blocks.push(Block { key: inner.replace("\\\\", "\\"), text: line.to_string() });
            } else if let Some(b) = blocks.last_mut() {
                b.text.push_str(line);
            } else {
                preamble.push_str(line);
            }
        }
        // A block ends with one blank line (the separator belongs to it).
        for b in &mut blocks {
            if !b.text.ends_with("\n\n") {
                if !b.text.ends_with('\n') {
                    b.text.push('\n');
                }
                b.text.push('\n');
            }
        }
        (preamble, blocks)
    }

    pub fn export(prefix: &Path, keys: &[String]) -> Result<Option<String>> {
        let mut out = String::from("; Bonfire registry export (Wine)\n");
        let mut any = false;
        for hive in ["HKCU", "HKLM"] {
            let wanted: Vec<String> = keys
                .iter()
                .filter_map(|k| split_key(k))
                .filter(|(h, _)| *h == hive)
                .flat_map(|(h, p)| wanted(h, &p))
                .collect();
            if wanted.is_empty() {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(hive_file(prefix, hive)) else { continue };
            let (_, blocks) = parse(&text);
            let hits: Vec<&Block> = blocks.iter().filter(|b| under(&b.key, &wanted)).collect();
            if hits.is_empty() {
                continue;
            }
            any = true;
            out.push_str(&format!("@hive {hive}\n"));
            for b in hits {
                out.push_str(&b.text);
            }
        }
        Ok(any.then_some(out))
    }

    pub fn import(prefix: &Path, keys: &[String], export: &str) -> Result<usize> {
        // `@hive X` sections of the export.
        let mut sections: Vec<(String, String)> = Vec::new();
        for line in export.split_inclusive('\n') {
            if let Some(h) = line.strip_prefix("@hive ") {
                sections.push((h.trim().to_string(), String::new()));
            } else if let Some((_, body)) = sections.last_mut() {
                body.push_str(line);
            }
        }
        let mut imported = 0;
        for (hive, body) in sections {
            if hive != "HKCU" && hive != "HKLM" {
                continue;
            }
            let file = hive_file(prefix, &hive);
            let text = std::fs::read_to_string(&file).map_err(|e| {
                Error::other(format!("cannot read {}: {e} (is the Wine prefix still there?)", file.display()))
            })?;
            let wanted: Vec<String> = keys
                .iter()
                .filter_map(|k| split_key(k))
                .filter(|(h, _)| *h == hive)
                .flat_map(|(h, p)| wanted(h, &p))
                .collect();
            let (preamble, blocks) = parse(&text);
            let (_, restored) = parse(&body);
            let mut out = preamble;
            for b in blocks.iter().filter(|b| !under(&b.key, &wanted)) {
                out.push_str(&b.text);
            }
            for b in &restored {
                out.push_str(&b.text);
            }
            std::fs::copy(&file, file.with_extension("reg.bonfire-bak"))?;
            let tmp = file.with_extension("reg.bonfire-tmp");
            std::fs::write(&tmp, out)?;
            std::fs::rename(&tmp, &file)?;
            imported += restored.len();
        }
        Ok(imported)
    }
}

/// The real registry (Windows only; elsewhere there is none to read).
#[cfg(not(windows))]
mod native {
    use super::*;

    pub fn export(_keys: &[String]) -> Result<Option<String>> {
        Ok(None)
    }

    pub fn import(_text: &str) -> Result<usize> {
        Err(Error::invalid("this backup holds Windows registry keys; they can only be restored on Windows"))
    }
}

#[cfg(windows)]
mod native {
    use super::*;
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WRITE};

    #[derive(Serialize, Deserialize)]
    struct Value {
        name: String,
        vtype: u32,
        data: String,
    }

    #[derive(Serialize, Deserialize)]
    struct Key {
        hive: String,
        path: String,
        values: Vec<Value>,
    }

    fn root(hive: &str) -> RegKey {
        RegKey::predef(if hive == "HKCU" { HKEY_CURRENT_USER } else { HKEY_LOCAL_MACHINE })
    }

    fn walk(hive: &str, path: &str, out: &mut Vec<Key>) {
        let Ok(k) = root(hive).open_subkey_with_flags(path, KEY_READ) else { return };
        let mut values: Vec<Value> = k
            .enum_values()
            .filter_map(std::result::Result::ok)
            .map(|(name, v)| Value { name, vtype: v.vtype as u32, data: hex::encode(&v.bytes) })
            .collect();
        values.sort_by(|a, b| a.name.cmp(&b.name));
        out.push(Key { hive: hive.into(), path: path.into(), values });
        let mut subs: Vec<String> = k.enum_keys().filter_map(std::result::Result::ok).collect();
        subs.sort();
        for s in subs {
            walk(hive, &format!("{path}\\{s}"), out);
        }
    }

    pub fn export(keys: &[String]) -> Result<Option<String>> {
        let mut all = Vec::new();
        for (hive, path) in keys.iter().filter_map(|k| split_key(k)) {
            walk(hive, &path, &mut all);
        }
        if all.is_empty() {
            return Ok(None);
        }
        Ok(Some(serde_json::to_string_pretty(&all)?))
    }

    pub fn import(text: &str) -> Result<usize> {
        let keys: Vec<Key> = serde_json::from_str(text)
            .map_err(|_| Error::invalid("these registry keys were exported from Wine; restore them inside a prefix"))?;
        for k in &keys {
            let (key, _) = root(&k.hive).create_subkey_with_flags(&k.path, KEY_WRITE)?;
            for v in &k.values {
                let bytes = hex::decode(&v.data).map_err(|_| Error::other("corrupt registry export"))?;
                let vtype = reg_type(v.vtype);
                key.set_raw_value(&v.name, &winreg::RegValue { bytes: bytes.into(), vtype })?;
            }
        }
        Ok(keys.len())
    }

    fn reg_type(n: u32) -> winreg::enums::RegType {
        use winreg::enums::RegType::*;
        match n {
            1 => REG_SZ,
            2 => REG_EXPAND_SZ,
            3 => REG_BINARY,
            4 => REG_DWORD,
            5 => REG_DWORD_BIG_ENDIAN,
            6 => REG_LINK,
            7 => REG_MULTI_SZ,
            8 => REG_RESOURCE_LIST,
            9 => REG_FULL_RESOURCE_DESCRIPTOR,
            10 => REG_RESOURCE_REQUIREMENTS_LIST,
            11 => REG_QWORD,
            _ => REG_NONE,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HIVE: &str = "WINE REGISTRY Version 2\n;; All keys relative to \\\\User\\\\S-1-5-21\n\n#arch=win64\n\n\
[Software\\\\Other] 1700000000\n#time=1\n\"x\"=\"1\"\n\n\
[Software\\\\Game\\\\Saves] 1700000001\n#time=2\n\"slot\"=dword:00000002\n\n\
[Software\\\\Game\\\\Saves\\\\Deep] 1700000002\n\"a\"=hex:01,02\n\n\
[Software\\\\GameX] 1700000003\n\"y\"=\"no\"\n";

    #[test]
    fn keys_split() {
        assert_eq!(split_key("HKEY_CURRENT_USER/Software/Game"), Some(("HKCU", "Software\\Game".into())));
        assert_eq!(split_key("HKEY_LOCAL_MACHINE/SOFTWARE/X/Y"), Some(("HKLM", "SOFTWARE\\X\\Y".into())));
        assert_eq!(split_key("HKEY_CLASSES_ROOT/x"), None);
        assert_eq!(split_key("HKEY_CURRENT_USER"), None);
    }

    #[test]
    fn wine_export_and_import() {
        let t = tempfile::tempdir().unwrap();
        let prefix = t.path();
        std::fs::write(prefix.join("user.reg"), HIVE).unwrap();
        let keys = vec!["HKEY_CURRENT_USER/Software/Game/Saves".to_string()];
        let export = wine::export(prefix, &keys).unwrap().unwrap();
        assert!(export.contains("[Software\\\\Game\\\\Saves] 1700000001"));
        assert!(export.contains("Deep"));
        assert!(!export.contains("GameX"), "a sibling with a common prefix is not the key");
        assert!(!export.contains("Other"));
        // The game changes its keys; restoring brings the exported ones back, others stay.
        let changed = HIVE.replace("dword:00000002", "dword:00000009").replace("\"a\"=hex:01,02\n", "")
            + "\n[Software\\\\Game\\\\Saves\\\\New] 1\n\"n\"=\"1\"\n";
        std::fs::write(prefix.join("user.reg"), changed).unwrap();
        let n = wine::import(prefix, &keys, &export).unwrap();
        assert_eq!(n, 2);
        let now = std::fs::read_to_string(prefix.join("user.reg")).unwrap();
        assert!(now.contains("dword:00000002"));
        assert!(now.contains("\"a\"=hex:01,02"));
        assert!(!now.contains("Saves\\\\New"), "keys created after the backup are removed");
        assert!(now.contains("[Software\\\\Other]") && now.contains("[Software\\\\GameX]"));
        assert!(now.starts_with("WINE REGISTRY Version 2"));
        assert!(prefix.join("user.reg.bonfire-bak").exists());
        // Exporting again gives the same bytes (no spurious backups).
        assert_eq!(wine::export(prefix, &keys).unwrap().unwrap(), export);
    }

    /// The real Windows registry: export a key tree, change it, import the export back.
    #[cfg(windows)]
    #[test]
    fn windows_registry_roundtrip() {
        use winreg::RegKey;
        use winreg::enums::HKEY_CURRENT_USER;
        let path = format!("Software\\BonfireTest-{}", std::process::id());
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let (k, _) = hkcu.create_subkey(&path).unwrap();
        k.set_value("Slot", &7u32).unwrap();
        k.set_value("Name", &"Ashen One").unwrap();
        let (sub, _) = k.create_subkey("Deep").unwrap();
        let raw = winreg::RegValue { bytes: vec![1u8, 2, 3].into(), vtype: winreg::enums::RegType::REG_BINARY };
        sub.set_raw_value("Bytes", &raw).unwrap();
        let keys = vec![format!("HKEY_CURRENT_USER/{}", path.replace('\\', "/"))];
        let export = native::export(&keys).unwrap().expect("the key exists");
        // The game changes its keys; restoring puts the exported values back.
        k.set_value("Slot", &9u32).unwrap();
        k.delete_value("Name").unwrap();
        assert_eq!(native::import(&export).unwrap(), 2);
        assert_eq!(k.get_value::<u32, _>("Slot").unwrap(), 7);
        assert_eq!(k.get_value::<String, _>("Name").unwrap(), "Ashen One");
        sub.delete_value("Bytes").unwrap();
        native::import(&export).unwrap();
        let back = hkcu.open_subkey(format!("{path}\\Deep")).unwrap().get_raw_value("Bytes").unwrap();
        assert_eq!((back.bytes.to_vec(), back.vtype), (vec![1u8, 2, 3], winreg::enums::RegType::REG_BINARY));
        // Same keys, same export (no spurious backups).
        assert_eq!(native::export(&keys).unwrap().unwrap(), export);
        // Wine exports are refused here with a clear message.
        assert!(native::import("; Bonfire registry export (Wine)\n@hive HKCU\n").is_err());
        hkcu.delete_subkey_all(&path).unwrap();
    }

    /// A live wineserver for a prefix is detected by its socket; a stale socket file is not.
    #[cfg(unix)]
    #[test]
    fn wineserver_socket_detection() {
        let t = tempfile::tempdir().unwrap();
        let prefix = t.path().join("pfx");
        std::fs::create_dir_all(&prefix).unwrap();
        let tmp = t.path().join("tmp");
        let dir = wine::server_dir(&prefix, &tmp).unwrap();
        assert!(dir.to_string_lossy().contains(".wine-"));
        assert!(!wine::server_running_in(&prefix, &tmp));
        std::fs::create_dir_all(&dir).unwrap();
        let listener = std::os::unix::net::UnixListener::bind(dir.join("socket")).unwrap();
        assert!(wine::server_running_in(&prefix, &tmp));
        drop(listener);
        // The socket file stays behind after the server is gone: not running.
        assert!(dir.join("socket").exists());
        assert!(!wine::server_running_in(&prefix, &tmp));
    }
}
