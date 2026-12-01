"""Heroic Launcher scanning subsystem for bonfire-daemon.

Discovers Heroic game configurations across native and Flatpak installs,
parses every ``GamesConfig/*.json`` profile into a validated
:class:`HeroicGameConfig`, and resolves Windows save manifests against each
game's Wine prefix via :mod:`bonfire_client.path_resolver`.

Standard library only (json, logging, os, dataclasses, pathlib, typing) so the
module compiles into the standalone ``bonfire-daemon`` binary (Nuitka).
"""

from __future__ import annotations

import json
import logging
import os
from dataclasses import dataclass
from pathlib import Path

from bonfire_ref.heroic.models import HeroicGame
from bonfire_ref.pathres.path_resolver import (
    detect_wine_user,
    resolve_wine_save_path,
)

logger = logging.getLogger("bonfire.heroic")

HEROIC_FLATPAK_APP_ID = "com.heroicgameslauncher.hgl"

# Heroic store-cache backend -> storefront label for parsed games.
_STOREFRONTS = {"legendary": "epic", "gog": "gog", "nile": "amazon"}

_STORE_CACHE_FILES = {
    "legendary": "store_cache/legendary_install_info.json",
    "gog": "store_cache/gog_install_info.json",
    "nile": "store_cache/nile_install_info.json",
}

_LEGENDARY_INSTALLED = "legendaryConfig/legendary/installed.json"


@dataclass
class HeroicGameConfig:
    """Validated metadata extracted from one Heroic ``GamesConfig`` profile."""

    app_name: str
    title: str
    wine_prefix: Path | None = None
    wine_version: str = ""
    platform: str = "Windows"
    storefront: str = "sideloaded"
    config_file: Path | None = None
    cloud_save_folder: str | None = None
    cloud_saves_supported: bool = False

    @property
    def is_native_linux(self) -> bool:
        """True for Linux-runtime games that have no Wine prefix at all."""
        return self.wine_prefix is None and "linux" in self.platform.lower()


@dataclass
class ResolvedSaveTarget:
    """A save manifest suffix bound to a concrete host path."""

    app_name: str
    title: str
    windows_suffix: str
    target_path: Path
    exists: bool


def heroic_config_candidates() -> list[Path]:
    """Return candidate Heroic config roots, most likely first.

    Ordering: Flatpak (Bazzite / Steam Deck default), then the XDG config
    location (``$XDG_CONFIG_HOME`` falling back to ``~/.config``), then the
    XDG data location (``$XDG_DATA_HOME`` falling back to ``~/.local/share``).
    """
    home = Path.home()
    candidates = [
        home / ".var" / "app" / HEROIC_FLATPAK_APP_ID / "config" / "heroic",
        Path(os.environ.get("XDG_CONFIG_HOME") or (home / ".config")) / "heroic",
        Path(os.environ.get("XDG_DATA_HOME") or (home / ".local" / "share")) / "heroic",
    ]
    unique: list[Path] = []
    seen: set[str] = set()
    for candidate in candidates:
        key = os.path.normpath(str(candidate))
        if key not in seen:
            seen.add(key)
            unique.append(candidate)
    return unique


def detect_heroic_config_dir() -> Path | None:
    """First candidate directory that actually contains a ``GamesConfig`` dir."""
    for candidate in heroic_config_candidates():
        try:
            if (candidate / "GamesConfig").is_dir():
                return candidate
        except OSError as exc:
            logger.debug("Cannot inspect Heroic candidate %s: %s", candidate, exc)
    return None


def _load_json(path: Path) -> dict:
    """Load a JSON object, logging and swallowing every read/parse failure."""
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except FileNotFoundError:
        # A host without a given store (e.g. no GOG cache) is normal.
        logger.debug("Missing file: %s", path)
        return {}
    except json.JSONDecodeError as exc:
        logger.warning("Malformed JSON in %s: %s", path, exc)
        return {}
    except PermissionError:
        logger.warning("Permission denied reading %s", path)
        return {}
    except OSError as exc:
        logger.warning("Cannot read %s: %s", path, exc)
        return {}
    if not isinstance(data, dict):
        logger.debug("Ignoring non-object JSON payload in %s", path)
        return {}
    return data


def _parse_wine_prefix(value: object) -> Path | None:
    if not isinstance(value, str) or not value.strip():
        return None
    return Path(value.strip()).expanduser()


def _parse_wine_version(value: object) -> str:
    if isinstance(value, str):
        return value.strip()
    if isinstance(value, dict):
        name = value.get("name") or value.get("bin") or ""
        version = value.get("version") or ""
        if name and version:
            return f"{name} {version}".strip()
        return str(name or version or "").strip()
    return ""


class HeroicScanner:
    """Scans a Heroic configuration root and resolves game save paths."""

    def __init__(self, config_dir: Path | None = None) -> None:
        self._config_dir = config_dir or detect_heroic_config_dir()

    @property
    def available(self) -> bool:
        return self._config_dir is not None

    def scan_configs(self) -> list[HeroicGameConfig]:
        """Parse every ``GamesConfig/*.json`` profile into validated configs."""
        if not self.available:
            return []

        games_config_dir = self._config_dir / "GamesConfig"
        try:
            if not games_config_dir.is_dir():
                return []
            cfg_files = sorted(games_config_dir.glob("*.json"))
        except OSError as exc:
            logger.warning("Cannot list %s: %s", games_config_dir, exc)
            return []

        configs: list[HeroicGameConfig] = []
        for cfg_file in cfg_files:
            config = self._parse_config(cfg_file)
            if config is not None:
                configs.append(config)
        return configs

    def resolve_save_targets(
        self, configs: list[HeroicGameConfig] | None = None
    ) -> list[ResolvedSaveTarget]:
        """Bind every Wine game's save manifest to a concrete host path."""
        targets: list[ResolvedSaveTarget] = []
        for config in configs if configs is not None else self.scan_configs():
            suffix = self._save_suffix(config)
            if config.wine_prefix is None or not suffix:
                continue
            target = resolve_wine_save_path(config.wine_prefix, suffix)
            targets.append(
                ResolvedSaveTarget(
                    app_name=config.app_name,
                    title=config.title,
                    windows_suffix=suffix,
                    target_path=target,
                    exists=target.exists(),
                )
            )
        return targets

    def scan(self) -> list[HeroicGame]:
        """Daemon-facing scan: HeroicGame records with located save files."""
        games: list[HeroicGame] = []
        for config in self.scan_configs():
            save_dir, files = self._locate_save_dir(config)
            install_path = self._resolve_install_path(config)
            games.append(
                HeroicGame(
                    app_name=config.app_name,
                    title=config.title or config.app_name,
                    wine_prefix=config.wine_prefix,
                    wine_version=config.wine_version,
                    platform=config.platform,
                    storefront=config.storefront,
                    cloud_save_folder=config.cloud_save_folder,
                    cloud_saves_supported=config.cloud_saves_supported,
                    install_path=install_path,
                    save_dir=save_dir,
                    files=files,
                )
            )
        return games

    def _parse_config(self, cfg_file: Path) -> HeroicGameConfig | None:
        data = _load_json(cfg_file)
        # A GamesConfig file looks like {"version": ..., "explicit": ...,
        # "<appName>": {...game settings...}}.
        uuids = [k for k in data if k not in ("version", "explicit")]
        if not uuids:
            logger.debug("No game entry found in %s", cfg_file)
            return None
        game_cfg = data.get(uuids[0])
        if not isinstance(game_cfg, dict):
            logger.debug("Ignoring non-object game entry in %s", cfg_file)
            return None

        app_name = str(game_cfg.get("appName") or cfg_file.stem)
        wine_prefix = _parse_wine_prefix(game_cfg.get("winePrefix"))
        wine_version = _parse_wine_version(game_cfg.get("wineVersion"))
        platform = str(game_cfg.get("platform") or "Windows")

        title, cloud_save_folder, cloud_saves_supported, storefront = (
            self._lookup_metadata(app_name)
        )
        if cloud_save_folder is None:
            # Sideloaded profiles sometimes carry their save folder inline.
            raw_folder = game_cfg.get("cloud_save_folder") or game_cfg.get("saveFolder")
            if isinstance(raw_folder, str) and raw_folder.strip():
                cloud_save_folder = raw_folder

        return HeroicGameConfig(
            app_name=app_name,
            title=title or app_name,
            wine_prefix=wine_prefix,
            wine_version=wine_version,
            platform=platform,
            storefront=storefront,
            config_file=cfg_file,
            cloud_save_folder=cloud_save_folder,
            cloud_saves_supported=cloud_saves_supported,
        )

    def _lookup_metadata(
        self, app_name: str
    ) -> tuple[str, str | None, bool, str]:
        """Find title / cloud-save info / storefront from Heroic store caches."""
        for backend, rel_path in _STORE_CACHE_FILES.items():
            cache = _load_json(self._config_dir / rel_path)
            entry = cache.get(app_name)
            if entry is None:
                continue
            game_info = entry if isinstance(entry, dict) else {}
            inner = game_info.get("game", game_info)
            if not isinstance(inner, dict):
                continue
            title = str(inner.get("title") or "")
            cloud_save_folder = inner.get("cloud_save_folder")
            cloud_saves_supported = bool(inner.get("cloud_saves_supported", False))
            if title or cloud_save_folder:
                return title, cloud_save_folder, cloud_saves_supported, _STOREFRONTS[backend]

        for backend, storefront in _STOREFRONTS.items():
            library = _load_json(self._config_dir / f"store_cache/{backend}_library.json")
            for item in library.get("library", []):
                if isinstance(item, dict) and item.get("app_name") == app_name:
                    return str(item.get("title") or ""), None, False, storefront

        # Not present in any store cache: a manually sideloaded install.
        return "", None, False, "sideloaded"

    def _save_suffix(self, config: HeroicGameConfig) -> str | None:
        if config.cloud_save_folder:
            return config.cloud_save_folder
        installed = _load_json(self._config_dir / _LEGENDARY_INSTALLED)
        entry = installed.get(config.app_name)
        if isinstance(entry, dict):
            save_path = entry.get("save_path")
            if isinstance(save_path, str) and save_path.strip():
                return save_path
        return None

    def _locate_save_dir(
        self, config: HeroicGameConfig
    ) -> tuple[Path | None, list[Path]]:
        if config.wine_prefix is None:
            # Native Linux runtime: cloud_save_folder, when present, is
            # already a POSIX path under the host home.
            if config.cloud_save_folder:
                native = Path(config.cloud_save_folder).expanduser()
                try:
                    if native.is_dir():
                        return native, self._collect_files(native)
                except OSError:
                    pass
            return None, []

        suffix = self._save_suffix(config)
        if not suffix:
            return None, []

        target = resolve_wine_save_path(config.wine_prefix, suffix)
        try:
            if not (target.is_dir() or target.is_file()):
                return None, []
            if target.is_file():
                return target.parent, [target]
            return target, self._collect_files(target)
        except OSError as exc:
            logger.warning("Cannot inspect save path %s: %s", target, exc)
            return None, []

    @staticmethod
    def _collect_files(save_dir: Path) -> list[Path]:
        try:
            return [f for f in sorted(save_dir.rglob("*")) if f.is_file()]
        except OSError as exc:
            logger.warning("Cannot walk save directory %s: %s", save_dir, exc)
            return []

    def _resolve_install_path(self, config: HeroicGameConfig) -> Path | None:
        installed = _load_json(self._config_dir / _LEGENDARY_INSTALLED)
        entry = installed.get(config.app_name)
        if isinstance(entry, dict) and entry.get("install_path"):
            candidate = Path(str(entry["install_path"])).expanduser()
            if candidate.exists():
                return candidate

        wine_prefix = config.wine_prefix
        if wine_prefix is None:
            return None
        try:
            for child in wine_prefix.parent.iterdir():
                if child.name in (config.app_name, config.title):
                    return child
        except OSError as exc:
            logger.debug("Cannot list %s: %s", wine_prefix.parent, exc)
        return None

# (old_py's `if __name__ == "__main__"` demo harness removed in staging: it only printed
# sample resolutions and is not app behavior. See rust/DECISIONS.md ADR-009.)
