"""Tests for the BFR2 backup container format."""

from __future__ import annotations

import hashlib
import io
import tarfile

import pytest
import zstandard

from bonfire_ref.bfr import backup_format as bf


@pytest.fixture
def source(tmp_path):
    src = tmp_path / "saves"
    (src / "sub").mkdir(parents=True)
    (src / "save.dat").write_bytes(b"A" * 50_000)
    (src / "sub" / "cfg.ini").write_bytes(b"[cfg]" * 200)
    (src / "noise.log").write_bytes(b"n" * 1_000)
    (src / "link").symlink_to(src / "save.dat")
    return src


class TestBuildAndRead:
    def test_metadata_readable_without_codec_knowledge(self, source, tmp_path):
        out = tmp_path / "b.bfr"
        meta = bf.build_backup(
            source, out, algorithm="zstd", level=7,
            source={"kind": "game", "registry_key": "steam:1", "name": "G"},
            owner={"machine_id": "m1"},
        )
        read = bf.read_metadata(out)
        assert read.algorithm == "zstd"
        assert read.level == 7
        assert read.file_count == 3  # symlink skipped
        assert sorted(f.path for f in read.files) == [
            "noise.log", "save.dat", "sub/cfg.ini",
        ]
        assert read.source["registry_key"] == "steam:1"
        assert read.owner["machine_id"] == "m1"
        assert read.compressed_size == out.stat().st_size - bf.HEADER_SIZE - len(
            bf.json.dumps(meta.to_dict(), separators=(",", ":"))
        )

    def test_symlinks_excluded(self, source, tmp_path):
        out = tmp_path / "b.bfr"
        meta = bf.build_backup(source, out)
        assert all(f.path != "link" for f in meta.files)

    def test_exclude_and_include(self, source, tmp_path):
        out = tmp_path / "b.bfr"
        meta = bf.build_backup(source, out, exclude=["*.log"])
        assert all(not f.path.endswith(".log") for f in meta.files)

        out2 = tmp_path / "b2.bfr"
        meta2 = bf.build_backup(source, out2, include=["sub/*"])
        assert [f.path for f in meta2.files] == ["sub/cfg.ini"]

    def test_level_clamping(self, source, tmp_path):
        out = tmp_path / "b.bfr"
        meta = bf.build_backup(source, out, algorithm="zstd", level=99)
        assert meta.level == 22
        meta = bf.build_backup(source, out, algorithm="zstd", level=-5)
        assert meta.level == 1

    def test_unknown_algorithm_rejected(self, source, tmp_path):
        with pytest.raises(bf.FormatError):
            bf.build_backup(source, tmp_path / "x.bfr", algorithm="lzma")

    def test_missing_source_rejected(self, tmp_path):
        with pytest.raises(bf.FormatError):
            bf.build_backup(tmp_path / "nope", tmp_path / "x.bfr")

    def test_compression_ratio(self, source, tmp_path):
        out = tmp_path / "b.bfr"
        bf.build_backup(source, out, algorithm="none", level=0)
        meta = bf.read_metadata(out)
        assert meta.compression_ratio == 0.0  # stored verbatim

        out2 = tmp_path / "b2.bfr"
        bf.build_backup(source, out2, algorithm="zstd", level=19)
        meta2 = bf.read_metadata(out2)
        assert 0 < meta2.compression_ratio < 1

    @pytest.mark.parametrize("algorithm,level", [
        ("zstd", 3), ("zstd", 19), ("gzip", 9), ("none", 0), ("brotli", 5),
    ])
    def test_roundtrip_all_codecs(self, source, tmp_path, algorithm, level):
        out = tmp_path / f"{algorithm}{level}.bfr"
        bf.build_backup(source, out, algorithm=algorithm, level=level)
        dest = tmp_path / f"out-{algorithm}{level}"
        written = bf.extract_backup(out, dest)
        assert sorted(written) == ["noise.log", "save.dat", "sub/cfg.ini"]
        assert (dest / "save.dat").read_bytes() == b"A" * 50_000


class TestVerify:
    def test_shallow_and_deep(self, source, tmp_path):
        out = tmp_path / "b.bfr"
        bf.build_backup(source, out)
        whole = hashlib.sha256(out.read_bytes()).hexdigest()
        result = bf.verify_archive(out, expected_hash=whole, deep=True)
        assert result.ok
        assert result.file_hash == whole
        assert result.content_ok is True

    def test_tampered_file_fails_cleanly(self, source, tmp_path):
        out = tmp_path / "b.bfr"
        bf.build_backup(source, out)
        data = bytearray(out.read_bytes())
        data[-1] ^= 0xFF
        bad = tmp_path / "bad.bfr"
        bad.write_bytes(bytes(data))
        result = bf.verify_archive(bad, deep=True)
        assert result.ok is False
        assert result.content_ok is False
        with pytest.raises(bf.FormatError):
            bf.extract_backup(bad, tmp_path / "x")


class TestPartialRestore:
    def test_selected_subtree(self, source, tmp_path):
        out = tmp_path / "b.bfr"
        bf.build_backup(source, out, exclude=["*.log"])
        dest = tmp_path / "restore"
        written = bf.extract_backup(out, dest, selected_paths=["sub"])
        assert written == ["sub/cfg.ini"]
        assert (dest / "sub" / "cfg.ini").exists()
        assert not (dest / "save.dat").exists()

    def test_traversal_rejected(self, tmp_path):
        # hand-craft a tar with an absolute + .. member, wrap as BFR2 "none"
        buf = io.BytesIO()
        with tarfile.open(fileobj=buf, mode="w") as tar:
            evil = tarfile.TarInfo("../../escape.txt")
            evil.size = 4
            tar.addfile(evil, io.BytesIO(b"boom"))
        meta = bf.BackupMetadata(algorithm="none", level=0, original_size=len(buf.getvalue()))
        meta_bytes = bf.json.dumps(meta.to_dict(), separators=(",", ":")).encode()
        header = bf._HEADER.pack(bf.MAGIC, bf.FORMAT_VERSION, 0, 0, len(meta_bytes))
        out = tmp_path / "evil.bfr"
        out.write_bytes(header + meta_bytes + buf.getvalue())
        with pytest.raises(bf.FormatError):
            bf.extract_backup(out, tmp_path / "dest")


class TestLegacySupport:
    def make_legacy(self, tmp_path, paths: dict[str, bytes]) -> Path:
        buf = io.BytesIO()
        with tarfile.open(fileobj=buf, mode="w") as tar:
            for name, content in paths.items():
                info = tarfile.TarInfo(name)
                info.size = len(content)
                tar.addfile(info, io.BytesIO(content))
        legacy = tmp_path / "legacy.bfr"
        legacy.write_bytes(zstandard.ZstdCompressor().compress(buf.getvalue()))
        return legacy

    def test_list_legacy_contents(self, tmp_path):
        legacy = self.make_legacy(tmp_path, {"old.sav": b"x" * 100})
        meta = bf.list_backup_contents(legacy)
        assert meta.algorithm == "zstd"
        assert [f.path for f in meta.files] == ["old.sav"]
        assert meta.version == 1

    def test_extract_legacy(self, tmp_path):
        legacy = self.make_legacy(tmp_path, {"old.sav": b"x" * 100})
        dest = tmp_path / "out"
        written = bf.extract_legacy(legacy, dest)
        assert written == ["old.sav"]
        assert (dest / "old.sav").read_bytes() == b"x" * 100


class TestRecompress:
    def test_content_hash_stable_across_recompress(self, source, tmp_path):
        first = tmp_path / "a.bfr"
        meta1 = bf.build_backup(source, first, algorithm="gzip", level=1)
        second = tmp_path / "b.bfr"
        meta2 = bf.recompress_archive(first, second, "zstd", 19)
        assert meta2.content_hash == meta1.content_hash
        assert meta2.file_count == meta1.file_count
        assert bf.read_metadata(second).algorithm == "zstd"

    def test_legacy_to_bfr2(self, tmp_path):
        legacy = TestLegacySupport().make_legacy(tmp_path, {"s.sav": b"y" * 500})
        out = tmp_path / "converted.bfr"
        meta = bf.recompress_archive(legacy, out, "gzip", 9, source={"kind": "custom"})
        assert meta.algorithm == "gzip"
        assert [f.path for f in meta.files] == ["s.sav"]
        assert bf.verify_archive(out, deep=True).ok


class TestSniff:
    def test_zstd_and_gzip_magic(self):
        assert bf.sniff_algorithm(b"\x28\xb5\x2f\xfd" + b"junk") == "zstd"
        assert bf.sniff_algorithm(b"\x1f\x8b" + b"junk") == "gzip"
        assert bf.sniff_algorithm(b"plain") is None
