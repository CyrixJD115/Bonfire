"""The old Bonfire's slow path, on the fixture trees: scan Heroic, resolve save paths in Wine
prefixes, match titles for artwork, build and verify BFR2 archives. Used by
`rust-anything go` / `profile` (see rust/HANDOFF.md)."""
from pathlib import Path
import sys, tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
from bonfire_ref.bfr import backup_format as bf
from bonfire_ref.heroic.facade import heroic_scan
from bonfire_ref.pathres import path_resolver as pr
from bonfire_ref.sgdb_match import matching as m
from bonfire_ref.steam import steam_library as st

R = Path(__file__).resolve().parent / "rust"
prefix = R / "pathres/fixtures/tree/prefixes/steamuser"
suffixes = ["%APPDATA%/FakeGame", "{AppData}/LocalLow/FakeStudio/FakeGame", "<winDocuments>/FakeGame",
            "C:\\Users\\John\\Saved Games\\FakeGame", "AppData/Local/FakeGame", "<winAppData>/Shared/<storeUserId>"]
titles = ["DARK SOULS™ III", "Elden Ring: Shadow of the Erdtree", "Pokémon Legends: Arceus",
          "The Witcher 3: Wild Hunt - Game of the Year Edition", "Skyrim Special Edition", "Baldur's Gate 3"]

for _ in range(30):
    heroic_scan(R / "heroic/fixtures/tree/heroic_full")
    st.get_installed_games(R / "steam/fixtures/tree/lib2")
    for s in suffixes:
        pr.resolve_wine_path(prefix, s)
for _ in range(400):
    for a in titles:
        for b in titles:
            m.title_score(a, b)
with tempfile.TemporaryDirectory() as td:
    for i in range(20):
        out = Path(td) / f"b{i}.bfr"
        bf.build_backup(R / "bfr/fixtures/tree/src/emu", out, algorithm="zstd", level=3)
        bf.verify_archive(out, deep=True)
        bf.extract_backup(out, Path(td) / f"x{i}")
print("ok")
