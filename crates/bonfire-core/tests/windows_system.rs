//! Real Windows, real launchers: installs an Epic Games Launcher manifest (`%ProgramData%`)
//! and a GOG Galaxy registry entry (`HKLM`) for a made-up game, then checks that Bonfire
//! finds both and resolves their Ludusavi save rules on the Windows host (`<winAppData>`,
//! `<base>`) to the real save folders.
//!
//! It changes machine-wide state (and needs admin rights for `HKLM`), so it only runs with
//! `BONFIRE_CI_SYSTEM_TESTS=1` — set on the Windows CI runner, never on a person's PC.
#![cfg(windows)]

use std::path::PathBuf;

use bonfire_core::ludusavi::Manifest;
use bonfire_core::scan::{attach_manifest, other};

const YAML: &str = r#"
Bonfire CI Game:
  files:
    <winAppData>/BonfireCIGame:
      tags: [save]
    <base>/userdata:
      tags: [save]
  gog:
    id: 1999999999
  installDir:
    BonfireCIGame: {}
"#;

struct Cleanup(Vec<Box<dyn Fn()>>);
impl Drop for Cleanup {
    fn drop(&mut self) {
        for f in &self.0 {
            f();
        }
    }
}

#[test]
fn epic_and_gog_installs_are_found_and_their_saves_resolve() {
    if std::env::var_os("BONFIRE_CI_SYSTEM_TESTS").is_none() {
        eprintln!("skipped: set BONFIRE_CI_SYSTEM_TESTS=1 (changes ProgramData and HKLM)");
        return;
    }
    use winreg::RegKey;
    use winreg::enums::HKEY_LOCAL_MACHINE;
    let mut cleanup = Cleanup(Vec::new());

    // A game installed by both launchers, with saves in AppData and in its install folder.
    let install = std::env::temp_dir().join("BonfireCIGame");
    std::fs::create_dir_all(install.join("userdata")).unwrap();
    std::fs::write(install.join("userdata/profile.sav"), b"base save").unwrap();
    let appdata = PathBuf::from(std::env::var_os("APPDATA").unwrap()).join("BonfireCIGame");
    std::fs::create_dir_all(&appdata).unwrap();
    std::fs::write(appdata.join("slot0.sav"), b"appdata save").unwrap();
    {
        let (a, b) = (install.clone(), appdata.clone());
        cleanup.0.push(Box::new(move || {
            let _ = std::fs::remove_dir_all(&a);
            let _ = std::fs::remove_dir_all(&b);
        }));
    }

    // Epic: an install manifest.
    let manifests = other::epic_manifest_dir();
    std::fs::create_dir_all(&manifests).unwrap();
    let item = manifests.join("BONFIRECI0000.item");
    std::fs::write(
        &item,
        serde_json::json!({
            "AppName": "BonfireCI", "DisplayName": "Bonfire CI Game", "bIsApplication": true,
            "InstallLocation": install.to_string_lossy(),
        })
        .to_string(),
    )
    .unwrap();
    cleanup.0.push(Box::new(move || {
        let _ = std::fs::remove_file(&item);
    }));

    // GOG Galaxy: its registry entry (32-bit view, as Galaxy writes it).
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let key = r"SOFTWARE\WOW6432Node\GOG.com\Games\1999999999";
    let (k, _) = hklm.create_subkey(key).unwrap();
    k.set_value("gameID", &"1999999999").unwrap();
    k.set_value("gameName", &"Bonfire CI Game").unwrap();
    k.set_value("path", &install.to_string_lossy().to_string()).unwrap();
    cleanup.0.push(Box::new(move || {
        let _ = RegKey::predef(HKEY_LOCAL_MACHINE).delete_subkey_all(key);
    }));

    let manifest = Manifest::from_entries(Manifest::parse_yaml(YAML).unwrap());
    let epic = other::scan_epic_windows();
    let gog = other::scan_gog_windows();
    for (name, found) in [("Epic", epic), ("GOG Galaxy", gog)] {
        let mut g = found
            .games
            .into_iter()
            .find(|g| g.title == "Bonfire CI Game")
            .unwrap_or_else(|| panic!("{name}: the game was not found"));
        assert_eq!(g.install_dir.as_deref(), Some(install.as_path()), "{name}");
        attach_manifest(&mut g, &manifest, true);
        assert_eq!(g.manifest_name.as_deref(), Some("Bonfire CI Game"), "{name}");
        let same = |a: &std::path::Path, b: &std::path::Path| {
            a.canonicalize().ok().zip(b.canonicalize().ok()).is_some_and(|(x, y)| x == y)
        };
        for want in [&appdata, &install.join("userdata")] {
            assert!(g.saves.iter().any(|s| same(&s.path, want)), "{name}: {want:?} not in {:?}", g.saves);
        }
    }
}
