"""Verbatim Steam library parsing pieces of old_py/client/bonfire_client/scanner.py.

The Ludusavi path resolution in that file (_resolve_proton_path /
_resolve_native_path) is NOT ported: it is replaced by a full manifest
rule engine (see rust/DECISIONS.md).
"""
from __future__ import annotations

import platform as _platform
from pathlib import Path


STEAM_TOOL_IDS: set[str] = {
    "228980",    # Steamworks Common Redistributables
}

STEAM_TOOL_PREFIXES: tuple[str, ...] = (
    "Steam Linux Runtime",
    "Proton",
    "Steamworks Common Redistributables",
)


def _is_steam_tool(name: str, app_id: str) -> bool:
    if app_id in STEAM_TOOL_IDS:
        return True
    return any(name.startswith(prefix) for prefix in STEAM_TOOL_PREFIXES)


def _build_steam_index(manifest: dict) -> dict[str, dict]:
    index: dict[str, dict] = {}
    for game_name, entry in manifest.items():
        if not isinstance(entry, dict):
            continue
        steam_data = entry.get("steam", {})
        if isinstance(steam_data, dict):
            sid = steam_data.get("id")
            if sid is not None:
                index[str(sid)] = entry
            for extra_id in steam_data.get("extra", []):
                index[str(extra_id)] = entry
        elif steam_data is not None:
            index[str(steam_data)] = entry
    return index


def find_steam_roots() -> list[Path]:
    system = _platform.system()
    seen: set[Path] = set()
    roots: list[Path] = []

    if system == "Windows":
        import winreg
        try:
            key = winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, r"SOFTWARE\WOW6432Node\Valve\Steam")
            steam_path = Path(winreg.QueryValueEx(key, "InstallPath")[0])
            if steam_path not in seen:
                seen.add(steam_path)
                roots.append(steam_path)
        except Exception:
            default = Path("C:/Program Files (x86)/Steam")
            if default.exists() and default not in seen:
                seen.add(default)
                roots.append(default)
    elif system == "Linux":
        candidates = [
            Path.home() / ".steam" / "steam",
            Path.home() / ".local" / "share" / "Steam",
            Path.home() / ".var" / "app" / "com.valvesoftware.Steam" / ".steam" / "steam",
            Path("/usr/share/steam"),
            Path.home() / "snap" / "steam" / "common" / ".steam" / "steam",
        ]
        for c in candidates:
            resolved = c.resolve()
            if resolved.exists() and resolved not in seen:
                seen.add(resolved)
                roots.append(resolved)

    return roots


def get_library_folders(steam_root: Path) -> list[Path]:
    vdf_path = steam_root / "steamapps" / "libraryfolders.vdf"
    if not vdf_path.exists():
        return [steam_root]

    import re
    text = vdf_path.read_text(encoding="utf-8", errors="replace")
    paths: list[Path] = []

    for m in re.finditer(r'"path"\s+"(.*?)"', text):
        p = Path(m.group(1))
        if p.exists():
            paths.append(p)

    if not paths:
        for m in re.finditer(r'"(\d+)"\s+"(.*?)"', text):
            p = Path(m.group(2))
            if p.exists():
                paths.append(p)

    if not paths:
        paths.append(steam_root)

    return paths


def get_installed_games(steam_root_or_lib: Path) -> list[dict]:
    apps_dir = steam_root_or_lib / "steamapps"
    if not apps_dir.exists():
        return []

    games: list[dict] = []
    for acf in sorted(apps_dir.glob("appmanifest_*.acf")):
        text = acf.read_text(encoding="utf-8", errors="replace")
        app_id = ""
        name = ""
        import re
        for m in re.finditer(r'"appid"\s+"(.*?)"', text):
            app_id = m.group(1)
        for m in re.finditer(r'"name"\s+"(.*?)"', text):
            name = m.group(1)
        if app_id:
            games.append({
                "steam_app_id": app_id,
                "name": name,
                "install_dir": str(apps_dir / "common" / name) if name else "",
            })
    return games


def _find_steam_cloud_saves(steam_id: str, roots: list[Path]) -> tuple[Path | None, list[Path]]:
    for root in roots:
        userdata = root / "userdata"
        if not userdata.exists():
            continue
        for uid_dir in userdata.iterdir():
            if not uid_dir.is_dir():
                continue
            remote = uid_dir / steam_id / "remote"
            if remote.exists():
                files = [f for f in sorted(remote.rglob("*")) if f.is_file()]
                if files:
                    return remote, files
    return None, []


def _find_proton_prefix(steam_id: str, search_dirs: list[Path]) -> Path | None:
    for apps_dir in search_dirs:
        candidate = apps_dir / "compatdata" / steam_id / "pfx" / "drive_c"
        if candidate.exists():
            users = candidate / "users"
            if users.exists():
                steamuser = users / "steamuser"
                if steamuser.exists() and (
                    (steamuser / "AppData").exists() or
                    (steamuser / "Documents").exists()
                ):
                    return steamuser
                for user_dir in users.iterdir():
                    if user_dir.name == "steamuser":
                        continue
                    if (user_dir / "AppData").exists() or (user_dir / "Documents").exists():
                        return user_dir
    return None
