//! "Open dashboard": the Bonfire desktop window (Tauri) when it is installed and preferred,
//! otherwise the default browser. On this machine the dashboard needs no login.

use std::path::PathBuf;

fn desktop_app() -> Option<PathBuf> {
    let name = if cfg!(windows) { "bonfire-desktop.exe" } else { "bonfire-desktop" };
    let beside = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join(name)));
    if let Some(p) = beside.filter(|p| p.is_file()) {
        return Some(p);
    }
    std::env::var_os("PATH").and_then(|paths| std::env::split_paths(&paths).map(|d| d.join(name)).find(|p| p.is_file()))
}

/// Open the dashboard. Returns where it opened (`app` or `browser`).
pub fn open(url: &str, prefer_app: bool) -> Result<&'static str, String> {
    if prefer_app && let Some(app) = desktop_app() {
        // The desktop app sees the running engine and only opens its window onto it.
        std::process::Command::new(app).arg("--dashboard").spawn().map_err(|e| e.to_string())?;
        return Ok("app");
    }
    open::that_detached(url).map_err(|e| e.to_string())?;
    Ok("browser")
}
