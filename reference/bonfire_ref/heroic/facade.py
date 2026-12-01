"""Function facade over the verbatim ``heroic_scanner.HeroicScanner`` class.

rust-anything bridges module-level functions, not classes with ``@property``; these
wrappers only construct the scanner and return its results as plain dicts so the class
logic can be recorded and ported (rust/DECISIONS.md ADR-010). No logic lives here.
"""

from __future__ import annotations

from pathlib import Path

from bonfire_ref.heroic.heroic_scanner import HeroicScanner


def heroic_scan_configs(config_dir: Path) -> list[dict]:
    """``HeroicScanner(config_dir).scan_configs()`` as dicts."""
    return [
        {
            "app_name": c.app_name,
            "title": c.title,
            "wine_prefix": c.wine_prefix,
            "wine_version": c.wine_version,
            "platform": c.platform,
            "storefront": c.storefront,
            "config_file": c.config_file,
            "cloud_save_folder": c.cloud_save_folder,
            "cloud_saves_supported": c.cloud_saves_supported,
            "is_native_linux": c.is_native_linux,
        }
        for c in HeroicScanner(Path(config_dir)).scan_configs()
    ]


def heroic_resolve_save_targets(config_dir: Path) -> list[dict]:
    """``HeroicScanner(config_dir).resolve_save_targets()`` as dicts."""
    return [
        {
            "app_name": t.app_name,
            "title": t.title,
            "windows_suffix": t.windows_suffix,
            "target_path": t.target_path,
            "exists": t.exists,
        }
        for t in HeroicScanner(Path(config_dir)).resolve_save_targets()
    ]


def heroic_scan(config_dir: Path) -> list[dict]:
    """``HeroicScanner(config_dir).scan()`` (the daemon-facing scan) as dicts."""
    return [
        {
            "app_name": g.app_name,
            "title": g.title,
            "wine_prefix": g.wine_prefix,
            "platform": g.platform,
            "cloud_save_folder": g.cloud_save_folder,
            "cloud_saves_supported": g.cloud_saves_supported,
            "install_path": g.install_path,
            "save_dir": g.save_dir,
            "files": list(g.files),
            "wine_version": g.wine_version,
            "storefront": g.storefront,
        }
        for g in HeroicScanner(Path(config_dir)).scan()
    ]
