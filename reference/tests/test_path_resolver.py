from __future__ import annotations

from pathlib import Path

import pytest

from bonfire_ref.pathres.path_resolver import (
    DEFAULT_WINE_USER,
    ResolvedSavePath,
    detect_wine_user,
    normalize_separators,
    resolve_epic_save_path,
    resolve_save_path,
    resolve_windows_native,
    resolve_wine_path,
    resolve_wine_save_path,
)


@pytest.fixture()
def wine_prefix(tmp_path: Path) -> Path:
    prefix = tmp_path / "prefixes" / "game"
    user = prefix / "drive_c" / "users" / "steamuser"
    for rel in (
        "AppData/Roaming",
        "AppData/Local",
        "AppData/LocalLow",
        "Documents",
        "Saved Games",
        "Desktop",
    ):
        (user / rel).mkdir(parents=True)
    (prefix / "drive_c" / "ProgramData").mkdir(parents=True)
    return prefix


class TestNormalizeSeparators:
    def test_backslashes_and_duplicates(self):
        assert normalize_separators("C:\\\\\\Users\\\\John") == "C:/Users/John"

    def test_trailing_slash_stripped(self):
        assert normalize_separators("AppData/Local/") == "AppData/Local"

    def test_quotes_and_whitespace_stripped(self):
        assert normalize_separators('  "AppData/Local"  ') == "AppData/Local"

    def test_root_slash_preserved(self):
        assert normalize_separators("/") == "/"


class TestWineTokenResolution:
    @pytest.mark.parametrize(
        ("raw", "expected_tail"),
        [
            ("%APPDATA%/FakeGame", "AppData/Roaming/FakeGame"),
            ("%LOCALAPPDATA%/FakeGame", "AppData/Local/FakeGame"),
            ("%LOCALLOW%/FakeGame", "AppData/LocalLow/FakeGame"),
            ("%USERPROFILE%/Documents/FakeGame", "Documents/FakeGame"),
            ("%DOCUMENTS%/FakeGame", "Documents/FakeGame"),
            ("%SAVEDGAMES%/FakeGame", "Saved Games/FakeGame"),
            ("%PUBLIC%/FakeGame", "../Public/FakeGame"),
            ("%PROGRAMDATA%/FakeGame", "../../ProgramData/FakeGame"),
            ("{AppData}/FakeGame", "AppData/Roaming/FakeGame"),
            ("{localappdata}/FakeGame", "AppData/Local/FakeGame"),
            ("{LocalLow}/FakeGame", "AppData/LocalLow/FakeGame"),
            ("{UserProfile}/Documents/FakeGame", "Documents/FakeGame"),
            ("<winAppData>/FakeGame", "AppData/Roaming/FakeGame"),
            ("<winLocalAppData>/FakeGame", "AppData/Local/FakeGame"),
            ("<winLocalLow>/FakeGame", "AppData/LocalLow/FakeGame"),
            ("<home>/Documents/FakeGame", "Documents/FakeGame"),
            ("<winDocuments>/FakeGame", "Documents/FakeGame"),
            ("<winSavedGames>/FakeGame", "Saved Games/FakeGame"),
            ("{AppData}/LocalLow/FakeStudio/FakeGame", "AppData/LocalLow/FakeStudio/FakeGame"),
            ("{AppData}/Local/FakeGame", "AppData/Local/FakeGame"),
            ("{AppData}/Roaming/FakeGame", "AppData/Roaming/FakeGame"),
            ("%APPDATA%/Roaming/FakeGame", "AppData/Roaming/FakeGame"),
            ("%LOCALAPPDATA%/LocalLow/FakeGame", "AppData/LocalLow/FakeGame"),
            ("AppData/LocalLow/FakeStudio/FakeGame", "AppData/LocalLow/FakeStudio/FakeGame"),
            ("appdata/local/FakeGame", "AppData/Local/FakeGame"),
            ("appdata/FakeGame", "AppData/Roaming/FakeGame"),
            ("Documents/FakeGame", "Documents/FakeGame"),
            ("Saved Games/FakeGame", "Saved Games/FakeGame"),
            ("My Bare Suffix/Save", "My Bare Suffix/Save"),
        ],
    )
    def test_token_anchors(self, wine_prefix: Path, raw: str, expected_tail: str):
        result = resolve_wine_path(wine_prefix, raw)
        expected = (
            wine_prefix / "drive_c" / "users" / "steamuser" / expected_tail
        ).resolve(strict=False)
        assert result == expected

    def test_backslash_style_input(self, wine_prefix: Path):
        result = resolve_wine_path(wine_prefix, "%LOCALAPPDATA%\\FakeGame\\Saves")
        assert result == (
            wine_prefix / "drive_c" / "users" / "steamuser"
            / "AppData" / "Local" / "FakeGame" / "Saves"
        ).resolve(strict=False)

    def test_drive_letter_absolute_reanchored(self, wine_prefix: Path):
        result = resolve_wine_path(
            wine_prefix, "C:\\Users\\John\\AppData\\LocalLow\\Game"
        )
        # "John" does not exist in the mock prefix -> routed to detected user.
        assert result == (
            wine_prefix / "drive_c" / "users" / "steamuser"
            / "AppData" / "LocalLow" / "Game"
        ).resolve(strict=False)

    def test_drive_letter_keeps_existing_profile_name(self, tmp_path: Path):
        prefix = tmp_path / "p"
        (prefix / "drive_c" / "users" / "John" / "AppData" / "LocalLow" / "Game").mkdir(parents=True)
        result = resolve_wine_path(prefix, "C:\\Users\\John\\AppData\\LocalLow\\Game")
        assert result == (
            prefix / "drive_c" / "users" / "John" / "AppData" / "LocalLow" / "Game"
        ).resolve(strict=False)

    def test_users_prefix_without_drive_letter(self, wine_prefix: Path):
        result = resolve_wine_path(wine_prefix, "Users/steamuser/Documents/Foo")
        assert result == (
            wine_prefix / "drive_c" / "users" / "steamuser" / "Documents" / "Foo"
        ).resolve(strict=False)

    def test_users_public_routes_to_public(self, wine_prefix: Path):
        (wine_prefix / "drive_c" / "users" / "Public").mkdir()
        result = resolve_wine_path(wine_prefix, "C:/Users/Public/Documents/Foo")
        assert result == (
            wine_prefix / "drive_c" / "users" / "Public" / "Documents" / "Foo"
        ).resolve(strict=False)

    def test_rooted_leading_slash_maps_to_drive_c(self, wine_prefix: Path):
        result = resolve_wine_path(wine_prefix, "\\Program Files\\Game")
        assert result == (wine_prefix / "drive_c" / "Program Files" / "Game").resolve(strict=False)

    def test_tilde_input_is_host_path(self, tmp_path: Path):
        result = resolve_wine_path(tmp_path / "prefix", "~/saves")
        assert result == Path.home() / "saves"

    def test_output_is_absolute_and_normalized(self, wine_prefix: Path):
        result = resolve_wine_path(wine_prefix, "%APPDATA%/Game/../Game2")
        assert result.is_absolute()
        assert ".." not in result.parts
        assert result == (
            wine_prefix / "drive_c" / "users" / "steamuser" / "AppData" / "Roaming" / "Game2"
        ).resolve(strict=False)

    def test_store_user_token_substituted(self, wine_prefix: Path):
        shared = (
            wine_prefix / "drive_c" / "users" / "steamuser"
            / "AppData" / "Roaming" / "Shared" / "12345678"
        )
        shared.mkdir(parents=True)
        result = resolve_wine_path(wine_prefix, "<winAppData>/Shared/<storeUserId>/save.dat")
        assert result == (shared / "save.dat").resolve(strict=False)

    def test_empty_input_returns_drive_c(self, wine_prefix: Path):
        assert resolve_wine_path(wine_prefix, "") == wine_prefix / "drive_c"

    def test_resolve_wine_save_path_is_deterministic_alias(self, wine_prefix: Path):
        assert (
            resolve_wine_save_path(wine_prefix, "%APPDATA%/G")
            == resolve_wine_path(wine_prefix, "%APPDATA%/G")
        )


class TestDetectWineUser:
    def test_prefers_steamuser(self, wine_prefix: Path):
        assert detect_wine_user(wine_prefix) == "steamuser"

    def test_falls_back_to_user(self, tmp_path: Path):
        prefix = tmp_path / "p"
        (prefix / "drive_c" / "users" / "user").mkdir(parents=True)
        assert detect_wine_user(prefix) == "user"

    def test_uses_system_user(self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
        monkeypatch.setenv("USER", "corvo")
        prefix = tmp_path / "p"
        (prefix / "drive_c" / "users" / "Corvo").mkdir(parents=True)
        assert detect_wine_user(prefix) == "Corvo"

    def test_defaults_when_only_public(self, tmp_path: Path):
        prefix = tmp_path / "p"
        (prefix / "drive_c" / "users" / "Public").mkdir(parents=True)
        assert detect_wine_user(prefix) == DEFAULT_WINE_USER

    def test_defaults_when_users_dir_missing(self, tmp_path: Path):
        assert detect_wine_user(tmp_path / "nope") == DEFAULT_WINE_USER

    def test_single_profile_directory_used(self, tmp_path: Path):
        prefix = tmp_path / "p"
        (prefix / "drive_c" / "users" / "link").mkdir(parents=True)
        assert detect_wine_user(prefix) == "link"


class TestWindowsNativeResolution:
    ENV = {"USERPROFILE": "C:/Users/gamer", "USERNAME": "gamer", "SystemDrive": "C:"}

    @pytest.mark.parametrize(
        ("raw", "expected"),
        [
            ("%APPDATA%/FakeGame", "C:/Users/gamer/AppData/Roaming/FakeGame"),
            ("%LOCALAPPDATA%/FakeGame", "C:/Users/gamer/AppData/Local/FakeGame"),
            ("%LOCALLOW%/FakeGame", "C:/Users/gamer/AppData/LocalLow/FakeGame"),
            ("%USERPROFILE%/Documents/FakeGame", "C:/Users/gamer/Documents/FakeGame"),
            ("%DOCUMENTS%/FakeGame", "C:/Users/gamer/Documents/FakeGame"),
            ("%SAVEDGAMES%/FakeGame", "C:/Users/gamer/Saved Games/FakeGame"),
            ("%PROGRAMDATA%/FakeGame", "C:/ProgramData/FakeGame"),
            ("%PUBLIC%/FakeGame", "C:/Users/Public/FakeGame"),
            ("%APPDATA%/Roaming/FakeGame", "C:/Users/gamer/AppData/Roaming/FakeGame"),
            ("%LOCALAPPDATA%/LocalLow/FakeGame", "C:/Users/gamer/AppData/LocalLow/FakeGame"),
            ("AppData/LocalLow/FakeStudio/Game", "C:/Users/gamer/AppData/LocalLow/FakeStudio/Game"),
            ("MyGame/Saves", "C:/Users/gamer/MyGame/Saves"),
        ],
    )
    def test_env_and_suffix_forms(self, raw: str, expected: str):
        assert str(resolve_windows_native(raw, env=self.ENV)) == expected

    def test_absolute_windows_path_passthrough_normalized(self):
        result = resolve_windows_native(
            "C:\\Users\\gamer\\AppData\\Roaming\\FakeGame", env=self.ENV
        )
        assert str(result) == "C:/Users/gamer/AppData/Roaming/FakeGame"

    def test_known_folder_guid_fallback(self):
        result = resolve_windows_native(
            "%{FDD39AD0-238F-46AF-ADB4-6C85480369C7}%/FakeGame", env=self.ENV
        )
        assert str(result) == "C:/Users/gamer/Documents/FakeGame"

    def test_real_environment_used_by_default(self, monkeypatch: pytest.MonkeyPatch):
        monkeypatch.setenv("USERPROFILE", "C:/Users/real")
        monkeypatch.setenv("APPDATA", "C:/Users/real/AppData/Roaming")
        assert str(resolve_windows_native("%APPDATA%/X")) == "C:/Users/real/AppData/Roaming/X"

    def test_userprofile_derived_when_env_sparse(self):
        env = {"USERNAME": "solo", "SystemDrive": "D:"}
        assert str(resolve_windows_native("%APPDATA%/X", env=env)) == (
            "D:/Users/solo/AppData/Roaming/X"
        )


class TestOsAwareRouter:
    def test_linux_host_routes_into_wine(self, wine_prefix: Path):
        save_dir = (
            wine_prefix / "drive_c" / "users" / "steamuser"
            / "AppData" / "Roaming" / "FakeGame"
        )
        save_dir.mkdir(parents=True)
        result = resolve_save_path("%APPDATA%/FakeGame", wine_prefix=wine_prefix)
        assert isinstance(result, ResolvedSavePath)
        assert result.source_os == "linux"
        assert result.is_wine is True
        assert result.exists is True
        assert result.target_path == save_dir.resolve(strict=False)

    def test_missing_dir_reported_not_existing(self, wine_prefix: Path):
        result = resolve_save_path("%APPDATA%/Missing", wine_prefix=wine_prefix)
        assert result.exists is False
        assert result.target_path.name == "Missing"

    def test_linux_host_requires_prefix(self):
        with pytest.raises(ValueError):
            resolve_save_path("%APPDATA%/Game")


class TestEpicBackwardCompatibility:
    def test_epic_tokens_resolved(self, wine_prefix: Path):
        result = resolve_epic_save_path(wine_prefix, "{AppData}/LocalLow/Studio/Game")
        assert result == (
            wine_prefix / "drive_c" / "users" / "steamuser"
            / "AppData" / "LocalLow" / "Studio" / "Game"
        ).resolve(strict=False)

    def test_user_profile_token_maps_to_profile_root(self, wine_prefix: Path):
        result = resolve_epic_save_path(wine_prefix, "{UserProfile}/Saved Games/Game")
        assert result == (
            wine_prefix / "drive_c" / "users" / "steamuser" / "Saved Games" / "Game"
        ).resolve(strict=False)

    def test_empty_returns_none(self, wine_prefix: Path):
        assert resolve_epic_save_path(wine_prefix, "") is None
        assert resolve_epic_save_path(wine_prefix, None) is None
