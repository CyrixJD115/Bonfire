"""Cross-platform save path resolution for bonfire-daemon.

Resolves Windows-flavoured save path manifests — raw suffixes, environment
variable tokens (``%APPDATA%``), Epic placeholders (``{AppData}``), Ludusavi
tokens (``<winAppData>``) or absolute Windows paths (``C:\\Users\\...``) —
into concrete host paths:

* On a Windows host the tokens expand to the native known folders.
* On a Linux host the same tokens are routed into a game's Wine/Proton prefix
  (``{prefix}/drive_c/users/{wine_user}/...``), with the active Wine user
  directory detected dynamically (``steamuser`` by default).

Standard library only, no dynamic imports and no subprocess calls, so the
module compiles cleanly into the standalone ``bonfire-daemon`` binary (Nuitka).
"""

from __future__ import annotations

import logging
import os
import re
import sys
from collections.abc import Mapping
from dataclasses import dataclass
from pathlib import Path

logger = logging.getLogger("bonfire.path_resolver")

IS_WINDOWS = sys.platform.startswith("win") or os.name == "nt"

DEFAULT_WINE_USER = "steamuser"

# Directories Wine creates inside drive_c/users/ that never hold a player's
# profile and must not be mistaken for the active Wine user.
_WINE_SYSTEM_USER_DIRS = {"public", "all users", "public desktop"}

# Placeholder segments (Ludusavi style) standing in for a store-specific user
# id directory, e.g. .../<storeUserId>/save.dat
_STORE_USER_PARTS = {"<storeuserid>", "<steamid>"}

# Windows drive letter prefix, e.g. "C:\" or "D:/".
_DRIVE_RE = re.compile(r"^[A-Za-z]:[/\\]*(.*)$")

# A "Users/<name>/..." prefix with no drive letter.
_USERS_RE = re.compile(r"^users/([^/]+)(?:/(.*))?$", re.IGNORECASE)

# Leading "environment suffix" forms that arrive without any token, e.g.
# "AppData/LocalLow/Studio/Game" or "Documents/MyGame".
_LEADING_ANCHORS: tuple[tuple[re.Pattern[str], str], ...] = (
    (re.compile(r"^appdata/roaming/", re.IGNORECASE), "drive_c/users/{user}/AppData/Roaming"),
    (re.compile(r"^appdata/local(?!low)/", re.IGNORECASE), "drive_c/users/{user}/AppData/Local"),
    (re.compile(r"^appdata/locallow/", re.IGNORECASE), "drive_c/users/{user}/AppData/LocalLow"),
    (re.compile(r"^appdata/", re.IGNORECASE), "drive_c/users/{user}/AppData/Roaming"),
    (re.compile(r"^documents/", re.IGNORECASE), "drive_c/users/{user}/Documents"),
    (re.compile(r"^saved ?games/", re.IGNORECASE), "drive_c/users/{user}/Saved Games"),
)

# Token -> path inside the Wine prefix. Keys are matched case-insensitively
# against the start of the (separator-normalized) input. "{user}" is filled
# with the dynamically detected Wine user.
_TOKEN_ANCHORS: dict[str, str] = {
    # Windows environment variable style
    "%appdata%": "drive_c/users/{user}/AppData/Roaming",
    "%localappdata%": "drive_c/users/{user}/AppData/Local",
    "%locallow%": "drive_c/users/{user}/AppData/LocalLow",
    "%userprofile%": "drive_c/users/{user}",
    "%home%": "drive_c/users/{user}",
    "%public%": "drive_c/users/Public",
    "%programdata%": "drive_c/ProgramData",
    "%windir%": "drive_c/windows",
    "%systemroot%": "drive_c/windows",
    "%documents%": "drive_c/users/{user}/Documents",
    "%savedgames%": "drive_c/users/{user}/Saved Games",
    "%desktop%": "drive_c/users/{user}/Desktop",
    # Epic games launcher curly style
    "{appdata}": "drive_c/users/{user}/AppData/Roaming",
    "{localappdata}": "drive_c/users/{user}/AppData/Local",
    "{locallow}": "drive_c/users/{user}/AppData/LocalLow",
    "{userprofile}": "drive_c/users/{user}",
    "{home}": "drive_c/users/{user}",
    "{public}": "drive_c/users/Public",
    "{programdata}": "drive_c/ProgramData",
    "{documents}": "drive_c/users/{user}/Documents",
    "{savedgames}": "drive_c/users/{user}/Saved Games",
    # Ludusavi manifest angle style
    "<winappdata>": "drive_c/users/{user}/AppData/Roaming",
    "<winlocalappdata>": "drive_c/users/{user}/AppData/Local",
    "<winlocallow>": "drive_c/users/{user}/AppData/LocalLow",
    "<userprofile>": "drive_c/users/{user}",
    "<home>": "drive_c/users/{user}",
    "<base>": "drive_c",
    "<programdata>": "drive_c/ProgramData",
    "<public>": "drive_c/users/Public",
    "<windocuments>": "drive_c/users/{user}/Documents",
    "<winsavedgames>": "drive_c/users/{user}/Saved Games",
    "<windesktop>": "drive_c/users/{user}/Desktop",
}

# Longest tokens first so e.g. "%localappdata%" never loses to a shorter key.
_SORTED_TOKENS = sorted(_TOKEN_ANCHORS, key=len, reverse=True)

# Epic manifests frequently use "{AppData}/LocalLow/..." where the token means
# the AppData *root*; a following Roaming/Local/LocalLow segment selects the
# subfolder instead of double-nesting under the default (Roaming).
_APPDATA_SUBSEGMENTS = {"roaming": "Roaming", "locallow": "LocalLow", "local": "Local"}

# Known Folder GUIDs (Windows Shell) for the folders game saves live in, used
# as fallbacks when the plain names are not present in the environment.
_WIN_KNOWN_FOLDER_GUIDS = {
    "{3EB685DB-65F9-4CF6-A03A-E3EF65729F7D}": "APPDATA",       # Roaming
    "{F1B32785-6FBA-4FCF-9D55-7B8FD7A43110}": "LOCALAPPDATA",  # Local
    "{A520A1A4-1780-4FF6-BD18-167343C5AF16}": "LOCALLOW",      # LocalLow
    "{5E6C858F-0E22-4760-9AFE-EA3317B67173}": "USERPROFILE",   # Profile
    "{FDD39AD0-238F-46AF-ADB4-6C85480369C7}": "DOCUMENTS",      # Documents
    "{4C5C32FF-BB9D-43B0-B5B4-2D72E54EAAA4}": "SAVEDGAMES",    # Saved Games
    "{B4BFCC3A-DB2C-424C-B029-7FE99A87C641}": "DESKTOP",       # Desktop
    "{62AB5D82-FDC1-4DC3-A9DD-070D1D495D97}": "PROGRAMDATA",   # ProgramData
    "{DFDF76A2-C82A-4D63-906A-5644AC457385}": "PUBLIC",        # Public
}

_PERCENT_RE = re.compile(r"%([^%/<>:]+)%")

# Post-expansion cleanups for duplicated known-folder segments, e.g. when
# "%APPDATA%/Local/Game" expands to ".../AppData/Roaming/Local/Game".
_WIN_APPDATA_COLLAPSE: tuple[tuple[re.Pattern[str], str], ...] = tuple([
    (re.compile(r"(?i)AppData/Roaming/Roaming/"), "AppData/Roaming/"),
    (re.compile(r"(?i)AppData/Roaming/LocalLow/"), "AppData/LocalLow/"),
    (re.compile(r"(?i)AppData/Roaming/Local/"), "AppData/Local/"),
    (re.compile(r"(?i)AppData/Local/LocalLow/"), "AppData/LocalLow/"),
    (re.compile(r"(?i)AppData/Local/Local/"), "AppData/Local/"),
])


@dataclass
class ResolvedSavePath:
    """Outcome of one path resolution, regardless of the host OS."""

    source_os: str  # host OS the resolution ran under: "windows" or "linux"
    target_path: Path
    is_wine: bool
    exists: bool


def _as_absolute(path: Path) -> Path:
    expanded = path.expanduser()
    try:
        return expanded.resolve(strict=False)
    except (OSError, RuntimeError):
        return Path(os.path.normpath(str(expanded)))


def normalize_separators(path: str) -> str:
    """Normalize a path string: unify slashes, drop quotes and trailing slashes."""
    cleaned = path.strip().strip('"').strip("'")
    cleaned = cleaned.replace("\\", "/")
    cleaned = re.sub(r"/{2,}", "/", cleaned)
    if len(cleaned) > 1:
        cleaned = cleaned.rstrip("/")
    return cleaned


def detect_wine_user(wine_prefix: Path) -> str:
    """Detect the active Wine user folder inside ``drive_c/users/``.

    Checks for ``steamuser``, then ``user``, then the current system ``$USER``
    (case-insensitively); defaults to ``steamuser`` when nothing matches.
    """
    users_dir = Path(wine_prefix) / "drive_c" / "users"
    try:
        entries = [e.name for e in users_dir.iterdir() if e.is_dir()]
    except OSError:
        return DEFAULT_WINE_USER

    profiles = [n for n in entries if n.lower() not in _WINE_SYSTEM_USER_DIRS]
    by_lower = {n.lower(): n for n in profiles}
    for candidate in (DEFAULT_WINE_USER, "user", os.environ.get("USER", "")):
        if candidate and candidate.lower() in by_lower:
            return by_lower[candidate.lower()]
    if len(profiles) == 1:
        return profiles[0]
    return DEFAULT_WINE_USER


def _existing_user_dir(users_root: Path, name: str) -> str | None:
    try:
        entries = [e.name for e in users_root.iterdir() if e.is_dir()]
    except OSError:
        return None
    if name in entries:
        return name
    lowered = name.lower()
    for entry in entries:
        if entry.lower() == lowered:
            return entry
    return None


def _substitute_store_user(path: Path) -> Path:
    """Replace ``<storeUserId>``/``<steamId>`` segments with the single child
    directory found under their parent, when one exists."""
    lowered_parts = [p.lower() for p in path.parts]
    if not any(p in _STORE_USER_PARTS for p in lowered_parts):
        return path

    out: list[str] = []
    for part in path.parts:
        if part.lower() in _STORE_USER_PARTS:
            parent = Path(*out) if out else path
            child: str | None = None
            try:
                dirs = sorted(c.name for c in parent.iterdir() if c.is_dir())
                child = dirs[0] if dirs else None
            except OSError:
                child = None
            out.append(child or part)
        else:
            out.append(part)
    return Path(*out)


def resolve_wine_path(wine_prefix: Path, windows_path_or_suffix: str) -> Path:
    """Map a Windows path/token/suffix into a Wine or Proton prefix on Linux.

    Accepts ``%VAR%``, ``{token}``, ``<token>`` and Ludusavi styles, bare
    environment suffixes (``AppData/Local/Game``), ``Users/<name>/...`` forms
    and absolute Windows paths (the drive letter is stripped and the path
    re-anchored to ``drive_c``).
    """
    prefix = _as_absolute(Path(wine_prefix))
    raw = normalize_separators(windows_path_or_suffix)
    if not raw:
        return prefix / "drive_c"
    if raw.startswith("~"):
        # Already a host (POSIX) path, e.g. a native Linux save location.
        return _as_absolute(Path(raw))

    wine_user = detect_wine_user(prefix)
    users_root = prefix / "drive_c" / "users"

    anchor: str | None = None
    rest = raw
    lowered = raw.lower()
    for token in _SORTED_TOKENS:
        if lowered.startswith(token):
            anchor = _TOKEN_ANCHORS[token]
            rest = raw[len(token):].lstrip("/")
            if "AppData/" in anchor:
                lowered_rest = rest.lower()
                for segment, subfolder in _APPDATA_SUBSEGMENTS.items():
                    if lowered_rest.startswith(segment + "/"):
                        head, _, _ = anchor.partition("AppData/")
                        anchor = f"{head}AppData/{subfolder}"
                        rest = rest[len(segment) + 1:]
                        break
            break

    drive = _DRIVE_RE.match(raw)
    if anchor is None and drive:
        anchor = "drive_c"
        rest = drive.group(1)
    if anchor is None and raw.startswith("/"):
        # Windows "rooted on current drive" form, e.g. "\Program Files\...".
        anchor = "drive_c"
        rest = raw.lstrip("/")

    def _users_relative(value: str) -> str | None:
        """Re-anchor a "Users/<name>/..." path to the real Wine profile dir."""
        m = _USERS_RE.match(value)
        if m is None:
            return None
        name = m.group(1)
        tail = m.group(2) or ""
        if name.lower() in _WINE_SYSTEM_USER_DIRS:
            actual = _existing_user_dir(users_root, name) or "Public"
        else:
            actual = _existing_user_dir(users_root, name) or wine_user
        return f"drive_c/users/{actual}/{tail}" if tail else f"drive_c/users/{actual}"

    rel: str
    users_rel = _users_relative(rest) if anchor == "drive_c" else None
    if anchor is not None and users_rel is not None:
        rel = users_rel
    elif anchor is not None:
        rel = anchor.replace("{user}", wine_user)
        if rest:
            rel = f"{rel}/{rest}"
    else:
        users_rel = _users_relative(raw)
        if users_rel is not None:
            rel = users_rel
        else:
            for pattern, prefix_rel in _LEADING_ANCHORS:
                match = pattern.match(raw)
                if match:
                    tail = raw[match.end():]
                    rel = prefix_rel.replace("{user}", wine_user)
                    if tail:
                        rel = f"{rel}/{tail}"
                    break
            else:
                # Bare suffix: stitch under the Wine user's profile root.
                rel = f"drive_c/users/{wine_user}/{raw}"

    target = _as_absolute(prefix / rel)
    return _substitute_store_user(target)


def resolve_wine_save_path(wine_prefix: Path, windows_suffix: str) -> Path:
    """Deterministic Windows-suffix translator required by the scanner contract.

    Equivalent to :func:`resolve_wine_path`; normalizes separators, strips
    leading environment variables and returns a resolved absolute path routed
    through ``{wine_prefix}/drive_c/users/{wine_user}/``.
    """
    return resolve_wine_path(wine_prefix, windows_suffix)


def _win_fallback_env(env: Mapping[str, str]) -> dict[str, str]:
    """Derive known-folder values for names missing from ``env``."""
    system_drive = env.get("SystemDrive", "C:")
    userprofile = env.get("USERPROFILE") or f"{system_drive}/Users/{env.get('USERNAME') or 'user'}"
    programdata = env.get("ProgramData") or f"{system_drive}/ProgramData"
    public = env.get("PUBLIC") or f"{system_drive}/Users/Public"
    fallbacks = {
        "USERPROFILE": userprofile,
        "APPDATA": f"{userprofile}/AppData/Roaming",
        "LOCALAPPDATA": f"{userprofile}/AppData/Local",
        "LOCALLOW": f"{userprofile}/AppData/LocalLow",
        "PROGRAMDATA": programdata,
        "PUBLIC": public,
        "DOCUMENTS": f"{userprofile}/Documents",
        "SAVEDGAMES": f"{userprofile}/Saved Games",
        "DESKTOP": f"{userprofile}/Desktop",
    }
    for guid, name in _WIN_KNOWN_FOLDER_GUIDS.items():
        fallbacks[guid] = fallbacks[name]
    return fallbacks


def resolve_windows_native(windows_path: str, env: Mapping[str, str] | None = None) -> Path:
    """Resolve a Windows save path on a Windows host.

    ``%VAR%`` tokens expand through the real environment first
    (``os.path.expandvars``) and fall back to Known Folder GUID mappings when
    a name (e.g. ``%DOCUMENTS%``) is not an actual environment variable.
    Pass ``env`` to inject a fake environment (used by the test harness and
    the ``__main__`` demo when running on Linux).
    """
    source_env: Mapping[str, str] = os.environ if env is None else env
    raw = normalize_separators(windows_path)

    fallbacks = _win_fallback_env(source_env)

    def _expand(match: re.Match[str]) -> str:
        name = match.group(1)
        value = source_env.get(name)
        if value is None:
            value = source_env.get(name.upper())
        if value is None:
            value = fallbacks.get(name.upper())
        return normalize_separators(value) if value is not None else match.group(0)

    expanded = _PERCENT_RE.sub(_expand, normalize_separators(os.path.expandvars(raw)))
    if expanded.startswith("~"):
        expanded = f"{fallbacks['USERPROFILE']}{expanded[1:]}"
    for pattern, replacement in _WIN_APPDATA_COLLAPSE:
        expanded = pattern.sub(replacement, expanded, count=1)

    # Absolute Windows paths (drive letter / UNC) need no anchoring, and must
    # not be run through POSIX resolve() when this code runs on a Linux host.
    if _DRIVE_RE.match(expanded) or expanded.startswith("//"):
        return Path(expanded)

    for pattern, anchor in (
        (re.compile(r"^appdata/roaming/", re.IGNORECASE), f"{fallbacks['USERPROFILE']}/AppData/Roaming"),
        (re.compile(r"^appdata/local(?!low)/", re.IGNORECASE), f"{fallbacks['USERPROFILE']}/AppData/Local"),
        (re.compile(r"^appdata/locallow/", re.IGNORECASE), f"{fallbacks['USERPROFILE']}/AppData/LocalLow"),
        (re.compile(r"^appdata/", re.IGNORECASE), f"{fallbacks['USERPROFILE']}/AppData/Roaming"),
        (re.compile(r"^documents/", re.IGNORECASE), f"{fallbacks['USERPROFILE']}/Documents"),
        (re.compile(r"^saved ?games/", re.IGNORECASE), f"{fallbacks['USERPROFILE']}/Saved Games"),
    ):
        match = pattern.match(expanded)
        if match:
            tail = expanded[match.end():]
            return Path(f"{anchor}/{tail}" if tail else anchor)

    if expanded.startswith("/"):
        return Path(expanded)
    return Path(f"{fallbacks['USERPROFILE']}/{expanded}")


def resolve_save_path(
    windows_path: str, wine_prefix: Path | None = None
) -> ResolvedSavePath:
    """OS-aware router: native resolution on Windows, Wine routing on Linux."""
    if IS_WINDOWS:
        target = resolve_windows_native(windows_path)
        return ResolvedSavePath(
            source_os="windows", target_path=target, is_wine=False, exists=target.exists()
        )
    if wine_prefix is None:
        raise ValueError(
            "wine_prefix is required to resolve Windows save paths on a Linux host"
        )
    target = resolve_wine_path(wine_prefix, windows_path)
    return ResolvedSavePath(
        source_os="linux", target_path=target, is_wine=True, exists=target.exists()
    )


def resolve_epic_save_path(
    wine_prefix: Path, cloud_save_folder: str | None
) -> Path | None:
    """Backward-compatible Epic ``cloud_save_folder`` resolver.

    Maps Epic tokens (``{AppData}``, ``{UserProfile}``, ...) into the Wine
    prefix using the full token engine. Returns ``None`` for empty input or
    unusable prefixes instead of raising.
    """
    if not cloud_save_folder:
        return None
    try:
        return resolve_wine_path(wine_prefix, cloud_save_folder)
    except (OSError, ValueError) as exc:
        logger.debug("Epic save path resolution failed for %r: %s", cloud_save_folder, exc)
        return None

# (old_py's `if __name__ == "__main__"` demo harness removed in staging: it only printed
# sample resolutions and is not app behavior. See rust/DECISIONS.md ADR-009.)
