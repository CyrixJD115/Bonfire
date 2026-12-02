//! "Start with the system" for the companion: an XDG autostart entry on Linux
//! (`~/.config/autostart`, run by KDE, GNOME, Xfce, uwsm…), the `Run` key on Windows, a
//! LaunchAgent on macOS. It starts minimized to the tray.

use std::path::PathBuf;

fn exe() -> Result<PathBuf, String> {
    std::env::current_exe().map_err(|e| format!("cannot find the companion's own path: {e}"))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn entry() -> PathBuf {
    bonfire_core::paths::config_home().join("autostart/bonfire-desk.desktop")
}

#[cfg(all(unix, not(target_os = "macos")))]
pub fn enabled() -> bool {
    std::fs::read_to_string(entry()).is_ok_and(|t| !t.lines().any(|l| l.trim() == "Hidden=true"))
}

#[cfg(all(unix, not(target_os = "macos")))]
pub fn set(on: bool) -> Result<(), String> {
    let path = entry();
    if !on {
        return match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        };
    }
    // Desktop-entry quoting: the path in double quotes, `"`, `` ` ``, `$` and `\` escaped.
    let exe =
        exe()?.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"").replace('`', "\\`").replace('$', "\\$");
    let text = format!(
        "[Desktop Entry]\nType=Application\nName=Bonfire\nComment=Keeps your game saves backed up\n\
         Exec=\"{exe}\" --minimized\nIcon=bonfire\nTerminal=false\nX-GNOME-Autostart-enabled=true\n"
    );
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    std::fs::write(&path, text).map_err(|e| e.to_string())
}

#[cfg(target_os = "macos")]
fn agent() -> PathBuf {
    bonfire_core::paths::home().join("Library/LaunchAgents/app.bonfire.desk.plist")
}

#[cfg(target_os = "macos")]
pub fn enabled() -> bool {
    agent().is_file()
}

#[cfg(target_os = "macos")]
pub fn set(on: bool) -> Result<(), String> {
    let path = agent();
    if !on {
        return match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        };
    }
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let text = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>app.bonfire.desk</string>
  <key>ProgramArguments</key><array><string>{}</string><string>--minimized</string></array>
  <key>RunAtLoad</key><true/>
  <key>ProcessType</key><string>Interactive</string>
</dict>
</plist>
"#,
        esc(&exe()?.to_string_lossy())
    );
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    std::fs::write(&path, text).map_err(|e| e.to_string())
}

#[cfg(windows)]
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

#[cfg(windows)]
pub fn enabled() -> bool {
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;
    RegKey::predef(HKEY_CURRENT_USER).open_subkey(RUN).is_ok_and(|k| k.get_value::<String, _>("Bonfire").is_ok())
}

#[cfg(windows)]
pub fn set(on: bool) -> Result<(), String> {
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;
    let (k, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(RUN).map_err(|e| e.to_string())?;
    if on {
        k.set_value("Bonfire", &format!("\"{}\" --minimized", exe()?.display())).map_err(|e| e.to_string())
    } else {
        match k.delete_value("Bonfire") {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        }
    }
}
