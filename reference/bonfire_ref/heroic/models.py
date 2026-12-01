"""Verbatim copy of the models heroic_scanner.py needs (old_py/client/bonfire_client/models.py)."""
from __future__ import annotations

from dataclasses import dataclass, field
from enum import Enum
from pathlib import Path


class SyncStatus(str, Enum):
    LOCAL_ONLY = "local_only"
    SYNCED = "synced"
    OUTDATED = "outdated"
    UNWATCHED = "unwatched"


@dataclass
class HeroicGame:
    app_name: str
    title: str
    wine_prefix: Path | None
    platform: str
    cloud_save_folder: str | None
    cloud_saves_supported: bool
    install_path: Path | None
    save_dir: Path | None
    files: list[Path] = field(default_factory=list)
    sync_status: SyncStatus = SyncStatus.UNWATCHED
    server_hash: str = ""
    server_last_modified: str = ""
    wine_version: str = ""
    storefront: str = ""
