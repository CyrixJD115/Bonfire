"""BFR2 fixtures for the bfr recording, built by the ORIGINAL Python module.

Run with the reference venv:  ../../.venv/bin/python fixtures/make_fixtures.py
Regenerating changes archive bytes (gzip header time), so re-record afterwards.
"""
from pathlib import Path
import io, json, os, shutil, struct, sys, tarfile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[2]))
from bonfire_ref.bfr import backup_format as bf  # noqa: E402

ROOT = HERE / "tree"
SRC = ROOT / "src"
ARC = ROOT / "archives"
T0 = 1_700_000_000.123456


def put(rel, data=b"BONFIRE", mtime=None):
    p = SRC / rel
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_bytes(data)
    os.utime(p, (T0, mtime if mtime is not None else T0))
    return p


def bfr2(name, comp_code, meta_bytes, payload, version=2, magic=b"BFR2"):
    hdr = struct.pack(">4sBBHQ", magic, version, comp_code, 0, len(meta_bytes))
    (ARC / name).write_bytes(hdr + meta_bytes + payload)


def main():
    if ROOT.exists():
        shutil.rmtree(ROOT)
    ARC.mkdir(parents=True)
    bf.utc_now_iso = lambda: "2026-01-02T03:04:05+00:00"
    # --- source trees ---
    put("basic/a.txt", b"hello save\n")
    put("basic/sub/b.bin", bytes(range(256)) * 40, mtime=1_600_000_000.0)
    put("basic/sub/deep/c.sav", b"\x00" * 1000, mtime=1_700_000_123.5)
    put("basic/empty.dat", b"")
    put("basic/.hidden", b"h")
    put("basic/a-b/x.txt", b"order test")
    put("basic/a/z.txt", b"order test 2")
    put("unicode/ゲーム/セーブ.dat", "データ".encode())
    put("unicode/café.txt", b"cafe")
    put("long/" + "d" * 60 + "/" + "f" * 70 + ".sav", b"long name")
    put("emu/ROMs/game.rom", b"R" * 5000)
    put("emu/saves/game.srm", b"S" * 512)
    put("emu/states/game.st0", b"T" * 300)
    put("emu/config/retroarch.cfg", b"cfg")
    put("emu/saves/sub/memcard.mcd", b"M" * 128)
    put("links/real.sav", b"real")
    os.symlink(SRC / "links" / "real.sav", SRC / "links" / "link.sav")
    os.symlink(SRC / "basic", SRC / "links" / "dirlink")
    os.link(SRC / "links" / "real.sav", SRC / "links" / "hard.sav")
    (SRC / "emptydir" / "nested").mkdir(parents=True)
    put("notadir.txt", b"x")
    # --- archives built by the original ---
    for algo, level in (("zstd", 3), ("brotli", 5), ("gzip", 6), ("none", 0)):
        bf.build_backup(SRC / "basic", ARC / f"basic_{algo}.bfr", algorithm=algo, level=level,
                        source={"kind": "game", "registry_key": "steam:374320", "name": "DARK SOULS III"},
                        owner={"machine_id": "abc123", "machine_name": "den"})
    bf.build_backup(SRC / "unicode", ARC / "unicode_zstd.bfr", algorithm="zstd", level=19)
    bf.build_backup(SRC / "long", ARC / "long_gzip.bfr", algorithm="gzip", level=9)
    bf.build_backup(SRC / "emu", ARC / "emu_saves.bfr", include=["saves", "*.st0"], exclude=["*.mcd"])
    bf.build_backup(SRC / "links", ARC / "links_zstd.bfr")
    bf.build_backup(SRC / "emptydir", ARC / "empty_zstd.bfr")
    # --- legacy headerless blobs ---
    tar_buf = io.BytesIO()
    with tarfile.open(fileobj=tar_buf, mode="w") as t:
        for name in ("a.txt", "sub/b.bin"):
            t.add(str(SRC / "basic" / name), arcname=name)
    raw_tar = tar_buf.getvalue()
    import zstandard, brotli, gzip
    (ARC / "legacy_zstd.bfr").write_bytes(zstandard.ZstdCompressor().compress(raw_tar))
    (ARC / "legacy.tar.gz").write_bytes(gzip.compress(raw_tar, mtime=0))
    (ARC / "legacy_brotli.bfr").write_bytes(brotli.compress(raw_tar))
    (ARC / "legacy_garbage.bfr").write_bytes(b"definitely not an archive" * 10)
    (ARC / "empty_file.bfr").write_bytes(b"")
    # --- corrupt BFR2 ---
    good = (ARC / "basic_zstd.bfr").read_bytes()
    meta_len = struct.unpack(">Q", good[8:16])[0]
    meta = good[16:16 + meta_len]
    payload = good[16 + meta_len:]
    (ARC / "bad_magic.bfr").write_bytes(b"BFR3" + good[4:])
    (ARC / "too_small.bfr").write_bytes(b"BFR2\x02\x01")
    bfr2("bad_version.bfr", 1, meta, payload, version=3)
    bfr2("bad_code.bfr", 9, meta, payload)
    (ARC / "trunc_meta.bfr").write_bytes(good[:16 + meta_len // 2])
    bfr2("bad_json.bfr", 1, b"{not json", payload)
    bfr2("bad_utf8_meta.bfr", 1, b'{"a": "\xff"}', payload)
    corrupt = bytearray(payload)
    for i in range(10, min(len(corrupt), 60)):
        corrupt[i] ^= 0xFF
    bfr2("corrupt_payload.bfr", 1, meta, bytes(corrupt))
    m2 = json.loads(meta)
    m2["content_hash"] = ""
    bfr2("no_content_hash.bfr", 1, json.dumps(m2).encode(), payload)
    m3 = json.loads(meta)
    m3["content_hash"] = "0" * 64
    bfr2("wrong_content_hash.bfr", 1, json.dumps(m3).encode(), payload)
    bfr2("meta_minimal.bfr", 0, b'{"files": [{"path": "x"}], "source": null, "compression": null}', raw_tar)
    bfr2("meta_list.bfr", 0, b"[1, 2]", raw_tar)
    # --- malicious tar members inside BFR2 (stored, code 0) ---
    for name, member in (("evil_abs.bfr", "/etc/evil.txt"), ("evil_dotdot.bfr", "../../evil.txt"),
                         ("evil_backslash.bfr", "..\\..\\evil.txt")):
        b = io.BytesIO()
        with tarfile.open(fileobj=b, mode="w") as t:
            info = tarfile.TarInfo(member)
            info.size = 4
            t.addfile(info, io.BytesIO(b"evil"))
            ok = tarfile.TarInfo("ok.txt")
            ok.size = 2
            t.addfile(ok, io.BytesIO(b"ok"))
        bfr2(name, 0, b'{"format": "bfr2", "version": 2}', b.getvalue())
    (ARC / "adir.bfr").mkdir()


if __name__ == "__main__":
    main()
