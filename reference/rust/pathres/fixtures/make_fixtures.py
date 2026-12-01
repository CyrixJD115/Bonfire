"""Builds the fake Wine/Proton prefixes the pathres recording runs against.

Run before `rust-anything record` and `diff` (idempotent). Paths are absolute in
cases.jsonl, so the tree must stay where it is.
"""
from pathlib import Path
import os, shutil

ROOT = Path(__file__).resolve().parent / "tree"


def mk(*parts, file=None):
    p = ROOT.joinpath(*parts)
    p.mkdir(parents=True, exist_ok=True)
    if file:
        (p / file).write_bytes(b"BONFIRE")


def main():
    if ROOT.exists():
        shutil.rmtree(ROOT)
    for prefix, user in (("steamuser", "steamuser"), ("plainuser", "user"), ("john", "John")):
        base = ("prefixes", prefix, "drive_c", "users", user)
        for rel in ("AppData/Roaming/FakeGame", "AppData/Local/FakeGame",
                    "AppData/LocalLow/FakeStudio/FakeGame", "Documents/FakeGame",
                    "Saved Games/FakeGame", "Desktop", "AppData/Roaming/Shared/12345678",
                    "AppData/Roaming/Shared/99999999", "Documents/My Games/Ünïcødé ゲーム"):
            mk(*base, *rel.split("/"), file="save.sav")
        mk("prefixes", prefix, "drive_c", "users", "Public", "Documents")
        mk("prefixes", prefix, "drive_c", "ProgramData", "FakeGame", file="cfg.ini")
        mk("prefixes", prefix, "drive_c", "Program Files", "Game", file="game.exe")
    mk("prefixes", "multi", "drive_c", "users", "alice", "Documents")
    mk("prefixes", "multi", "drive_c", "users", "bob", "Documents")
    mk("prefixes", "multi", "drive_c", "users", "Public")
    mk("prefixes", "empty")
    mk("prefixes", "nousers", "drive_c")
    mk("prefixes", "steamcase", "drive_c", "users", "SteamUser", "AppData", "Roaming")
    os.symlink(ROOT / "prefixes" / "steamuser", ROOT / "prefixes" / "linked")
    os.symlink(ROOT / "prefixes" / "steamuser" / "drive_c" / "users" / "steamuser" / "Documents",
               ROOT / "prefixes" / "john" / "drive_c" / "users" / "John" / "LinkedDocs")


if __name__ == "__main__":
    main()
