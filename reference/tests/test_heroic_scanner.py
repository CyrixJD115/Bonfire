from __future__ import annotations

import json
import os
from pathlib import Path

import pytest

from bonfire_ref.heroic.heroic_scanner import (
    HeroicGameConfig,
    HeroicScanner,
    ResolvedSaveTarget,
    detect_heroic_config_dir,
    heroic_config_candidates,
)


def _write_json(path: Path, payload: object) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(payload), encoding="utf-8")


@pytest.fixture()
def mock_heroic(tmp_path: Path) -> Path:
    """A mock Heroic install: config root, store caches and a Wine prefix."""
    root = tmp_path / "mock"
    prefix = root / "prefixes" / "fake-game"
    save_dir = (
        prefix / "drive_c" / "users" / "steamuser"
        / "AppData" / "LocalLow" / "FakeStudio" / "FakeGame"
    )
    save_dir.mkdir(parents=True)
    (save_dir / "save.sav").write_bytes(b"BONFIRE")
    (save_dir / "nested").mkdir()
    (save_dir / "nested" / "cfg.ini").write_text("k=v", encoding="utf-8")

    cfg_root = root / "heroic"
    _write_json(
        cfg_root / "store_cache" / "legendary_install_info.json",
        {
            "fakegame": {
                "game": {
                    "title": "Fake Epic Game",
                    "cloud_save_folder": "{AppData}/LocalLow/FakeStudio/FakeGame",
                    "cloud_saves_supported": True,
                }
            }
        },
    )
    _write_json(
        cfg_root / "store_cache" / "gog_library.json",
        {"library": [{"app_name": "goggame", "title": "Fake GOG Game"}]},
    )

    _write_json(
        cfg_root / "GamesConfig" / "fakegame.json",
        {
            "version": "0.5.0",
            "explicit": False,
            "fakegame": {
                "appName": "fakegame",
                "winePrefix": str(prefix),
                "wineVersion": {"type": "wine", "name": "GE-Proton9-20"},
                "platform": "Windows",
            },
        },
    )
    _write_json(
        cfg_root / "GamesConfig" / "goggame.json",
        {
            "goggame": {
                "appName": "goggame",
                "winePrefix": str(prefix),
                "wineVersion": "wine-9.0",
                "platform": "Windows",
            }
        },
    )
    _write_json(
        cfg_root / "GamesConfig" / "nativelinux.json",
        {"nativelinux": {"appName": "nativelinux", "platform": "Linux"}},
    )
    return cfg_root


class TestConfigDiscovery:
    def test_xdg_config_home_respected(
        self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
    ):
        xdg = tmp_path / "xdg-conf"
        (xdg / "heroic" / "GamesConfig").mkdir(parents=True)
        monkeypatch.setenv("XDG_CONFIG_HOME", str(xdg))
        monkeypatch.setenv("HOME", str(tmp_path / "home"))
        (tmp_path / "home").mkdir()
        assert detect_heroic_config_dir() == xdg / "heroic"

    def test_flatpak_takes_priority(
        self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
    ):
        home = tmp_path / "home"
        (home / ".var" / "app" / "com.heroicgameslauncher.hgl" / "config"
         / "heroic" / "GamesConfig").mkdir(parents=True)
        (home / ".config" / "heroic" / "GamesConfig").mkdir(parents=True)
        monkeypatch.setenv("HOME", str(home))
        monkeypatch.delenv("XDG_CONFIG_HOME", raising=False)
        assert detect_heroic_config_dir() == (
            home / ".var" / "app" / "com.heroicgameslauncher.hgl" / "config" / "heroic"
        )

    def test_no_installation_found(self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
        monkeypatch.setenv("HOME", str(tmp_path / "empty-home"))
        monkeypatch.delenv("XDG_CONFIG_HOME", raising=False)
        monkeypatch.delenv("XDG_DATA_HOME", raising=False)
        (tmp_path / "empty-home").mkdir()
        assert detect_heroic_config_dir() is None

    def test_candidates_deduplicated(
        self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
    ):
        monkeypatch.setenv("HOME", str(tmp_path))
        monkeypatch.setenv("XDG_CONFIG_HOME", str(tmp_path / ".config"))
        candidates = heroic_config_candidates()
        assert len(candidates) == len({str(c) for c in candidates})

    def test_scanner_without_heroic(self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
        monkeypatch.setenv("HOME", str(tmp_path / "home"))
        monkeypatch.delenv("XDG_CONFIG_HOME", raising=False)
        monkeypatch.delenv("XDG_DATA_HOME", raising=False)
        (tmp_path / "home").mkdir()
        scanner = HeroicScanner(None)
        assert scanner.available is False
        assert scanner.scan() == []
        assert scanner.scan_configs() == []


class TestConfigParsing:
    def test_metadata_extraction(self, mock_heroic: Path):
        configs = {c.app_name: c for c in HeroicScanner(mock_heroic).scan_configs()}
        assert set(configs) == {"fakegame", "goggame", "nativelinux"}

        epic = configs["fakegame"]
        assert isinstance(epic, HeroicGameConfig)
        assert epic.title == "Fake Epic Game"
        assert epic.wine_version == "GE-Proton9-20"
        assert epic.storefront == "epic"
        assert epic.platform == "Windows"
        assert epic.wine_prefix is not None
        assert epic.wine_prefix.is_absolute()
        assert epic.cloud_save_folder == "{AppData}/LocalLow/FakeStudio/FakeGame"
        assert epic.cloud_saves_supported is True
        assert epic.is_native_linux is False

        gog = configs["goggame"]
        assert gog.title == "Fake GOG Game"
        assert gog.storefront == "gog"
        assert gog.wine_version == "wine-9.0"

        native = configs["nativelinux"]
        assert native.storefront == "sideloaded"
        assert native.wine_prefix is None
        assert native.is_native_linux is True

    def test_malformed_json_skipped(self, mock_heroic: Path):
        (mock_heroic / "GamesConfig" / "broken.json").write_text(
            "{definitely not json", encoding="utf-8"
        )
        configs = HeroicScanner(mock_heroic).scan_configs()
        assert "broken" not in {c.app_name for c in configs}
        assert len(configs) == 3

    def test_empty_file_skipped(self, mock_heroic: Path):
        (mock_heroic / "GamesConfig" / "empty.json").write_text("", encoding="utf-8")
        configs = HeroicScanner(mock_heroic).scan_configs()
        assert "empty" not in {c.app_name for c in configs}

    def test_non_object_payload_skipped(self, mock_heroic: Path):
        (mock_heroic / "GamesConfig" / "list.json").write_text("[1, 2, 3]", encoding="utf-8")
        configs = HeroicScanner(mock_heroic).scan_configs()
        assert "list" not in {c.app_name for c in configs}

    @pytest.mark.skipif(
        not hasattr(os, "geteuid") or os.geteuid() == 0,
        reason="file permission bits are ignored when running as root",
    )
    def test_permission_denied_skipped(self, mock_heroic: Path):
        locked = mock_heroic / "GamesConfig" / "locked.json"
        locked.write_text('{"locked": {"appName": "locked"}}', encoding="utf-8")
        locked.chmod(0o000)
        configs = HeroicScanner(mock_heroic).scan_configs()
        assert "locked" not in {c.app_name for c in configs}


class TestSaveResolution:
    def test_resolve_save_targets(self, mock_heroic: Path):
        scanner = HeroicScanner(mock_heroic)
        targets = scanner.resolve_save_targets()
        assert len(targets) == 1  # gog + native have no save manifests
        target = targets[0]
        assert isinstance(target, ResolvedSaveTarget)
        assert target.app_name == "fakegame"
        assert target.windows_suffix == "{AppData}/LocalLow/FakeStudio/FakeGame"
        assert target.exists is True
        assert target.target_path == (
            mock_heroic.parent / "prefixes" / "fake-game" / "drive_c" / "users"
            / "steamuser" / "AppData" / "LocalLow" / "FakeStudio" / "FakeGame"
        ).resolve(strict=False)

    def test_non_steamuser_profile_detected(self, tmp_path: Path):
        root = tmp_path / "mock2"
        prefix = root / "prefix"
        save_dir = (
            prefix / "drive_c" / "users" / "user"
            / "AppData" / "Roaming" / "OtherGame"
        )
        save_dir.mkdir(parents=True)
        (save_dir / "save.dat").write_bytes(b"x")

        cfg_root = root / "heroic"
        _write_json(
            cfg_root / "store_cache" / "legendary_install_info.json",
            {"other": {"game": {"title": "Other", "cloud_save_folder": "{AppData}/OtherGame"}}},
        )
        _write_json(
            cfg_root / "GamesConfig" / "other.json",
            {"other": {"appName": "other", "winePrefix": str(prefix), "platform": "Windows"}},
        )

        targets = HeroicScanner(cfg_root).resolve_save_targets()
        assert len(targets) == 1
        assert targets[0].target_path == save_dir.resolve(strict=False)
        assert targets[0].exists is True

    def test_scan_locates_save_files(self, mock_heroic: Path):
        games = {g.app_name: g for g in HeroicScanner(mock_heroic).scan()}
        epic = games["fakegame"]
        assert epic.save_dir is not None
        assert epic.save_dir.is_dir()
        assert {f.name for f in epic.files} == {"save.sav", "cfg.ini"}
        assert all(f.is_file() for f in epic.files)
        assert epic.storefront == "epic"
        assert epic.wine_version == "GE-Proton9-20"

        native = games["nativelinux"]
        assert native.save_dir is None
        assert native.files == []

    def test_legendary_installed_save_path_fallback(self, tmp_path: Path):
        root = tmp_path / "mock3"
        prefix = root / "prefix"
        save_dir = (
            prefix / "drive_c" / "users" / "steamuser" / "Documents" / "Fallback"
        )
        save_dir.mkdir(parents=True)
        (save_dir / "s.txt").write_text("x", encoding="utf-8")

        cfg_root = root / "heroic"
        (root / "install").mkdir()
        _write_json(
            cfg_root / "legendaryConfig" / "legendary" / "installed.json",
            {"fallback": {"save_path": "Users/John/Documents/Fallback", "install_path": str(root / "install")}},
        )
        _write_json(
            cfg_root / "GamesConfig" / "fallback.json",
            {"fallback": {"appName": "fallback", "winePrefix": str(prefix), "platform": "Windows"}},
        )

        games = {g.app_name: g for g in HeroicScanner(cfg_root).scan()}
        game = games["fallback"]
        assert game.save_dir == save_dir.resolve(strict=False)
        assert [f.name for f in game.files] == ["s.txt"]
        assert game.install_path == root / "install"

    def test_native_linux_posix_cloud_folder(self, tmp_path: Path):
        cfg_root = tmp_path / "heroic"
        real_save = tmp_path / "native-saves"
        real_save.mkdir()
        (real_save / "slot1.dat").write_bytes(b"1")
        _write_json(
            cfg_root / "GamesConfig" / "native.json",
            {
                "native": {
                    "appName": "native",
                    "platform": "Linux",
                    "cloud_save_folder": str(real_save),
                }
            },
        )
        games = {g.app_name: g for g in HeroicScanner(cfg_root).scan()}
        assert games["native"].save_dir == real_save
        assert [f.name for f in games["native"].files] == ["slot1.dat"]

    def test_broken_symlink_save_dir_skipped(self, tmp_path: Path):
        root = tmp_path / "mock4"
        prefix = root / "prefix"
        ghost = prefix / "drive_c" / "users" / "steamuser" / "AppData" / "Roaming" / "Ghost"
        ghost.parent.mkdir(parents=True)
        ghost.symlink_to(prefix / "nowhere")

        cfg_root = root / "heroic"
        _write_json(
            cfg_root / "store_cache" / "legendary_install_info.json",
            {"ghost": {"game": {"title": "Ghost", "cloud_save_folder": "{AppData}/Ghost"}}},
        )
        _write_json(
            cfg_root / "GamesConfig" / "ghost.json",
            {"ghost": {"appName": "ghost", "winePrefix": str(prefix), "platform": "Windows"}},
        )

        games = {g.app_name: g for g in HeroicScanner(cfg_root).scan()}
        assert games["ghost"].save_dir is None
        assert games["ghost"].files == []
