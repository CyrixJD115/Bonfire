"""Bonfire backup archive format (BFR2).

A BFR2 file is a self-describing backup container::

    +--------+---------+-----------------+--------------------------+
    | "BFR2" | version | comp code | ... | metadata length (uint64) |
    +--------+---------+----------+-----+--------------------------+
    | metadata JSON (UTF-8, uncompressed)                           |
    +---------------------------------------------------------------+
    | compressed payload (tar bytes)                                |
    +---------------------------------------------------------------+

The header and metadata are always readable without the compression
codec installed, so any Bonfire component (client or server) can list a
backup's contents, sizes and compression info cheaply.  Only
extraction/deep verification requires the codec.

This module is mirrored in the server package
(``bonfire.storage.archive_format``); keep both implementations in sync
and update ``docs/backup-format-bfr2.md`` when the format changes.
"""

from __future__ import annotations

import fnmatch
import hashlib
import io
import json
import shutil
import struct
import tarfile
import tempfile
from dataclasses import dataclass, field
from datetime import datetime, timezone
from pathlib import Path
from typing import IO, Iterable

MAGIC = b"BFR2"
FORMAT_VERSION = 2
_HEADER = struct.Struct(">4sBBHQ")
HEADER_SIZE = _HEADER.size  # magic + version + comp code + reserved u16 + meta len u64

ALGORITHM_NONE = "none"
ALGORITHM_ZSTD = "zstd"
ALGORITHM_BROTLI = "brotli"
ALGORITHM_GZIP = "gzip"

COMPRESSION_CODES = {
    ALGORITHM_NONE: 0,
    ALGORITHM_ZSTD: 1,
    ALGORITHM_BROTLI: 2,
    ALGORITHM_GZIP: 3,
}
CODE_TO_ALGORITHM = {code: name for name, code in COMPRESSION_CODES.items()}

# (min, max, default) compression level per algorithm
LEVEL_RANGES = {
    ALGORITHM_NONE: (0, 0, 0),
    ALGORITHM_ZSTD: (1, 22, 3),
    ALGORITHM_BROTLI: (0, 11, 3),
    ALGORITHM_GZIP: (0, 9, 6),
}

DEFAULT_ALGORITHM = ALGORITHM_ZSTD
DEFAULT_LEVEL = 3
CHUNK_SIZE = 256 * 1024


class FormatError(ValueError):
    """Raised when an archive is not a valid BFR2 container."""


class CodecUnavailable(RuntimeError):
    """Raised when the codec required for an operation is not installed."""

    def __init__(self, algorithm: str):
        extra = {
            ALGORITHM_ZSTD: "pip install zstandard",
            ALGORITHM_BROTLI: "pip install brotli",
        }.get(algorithm, f"support for '{algorithm}'")
        super().__init__(
            f"Compression codec '{algorithm}' is not available in this build ({extra})"
        )


@dataclass
class FileEntry:
    path: str  # posix-style, relative to the backup root
    size: int
    mtime: float

    def to_dict(self) -> dict:
        return {"path": self.path, "size": self.size, "mtime": self.mtime}

    @classmethod
    def from_dict(cls, data: dict) -> FileEntry:
        return cls(
            path=str(data.get("path", "")),
            size=int(data.get("size", 0)),
            mtime=float(data.get("mtime", 0.0)),
        )


@dataclass
class BackupMetadata:
    version: int = FORMAT_VERSION
    created_at: str = ""
    algorithm: str = DEFAULT_ALGORITHM
    level: int = DEFAULT_LEVEL
    original_size: int = 0  # uncompressed tar payload size
    content_hash: str = ""  # sha256 of the uncompressed tar payload
    file_count: int = 0
    files: list[FileEntry] = field(default_factory=list)
    source: dict = field(default_factory=dict)  # {kind, registry_key, name, ...}
    owner: dict = field(default_factory=dict)  # {machine_id, machine_name}
    compressed_size: int | None = None  # populated when read from disk
    archive_name: str = ""  # populated when read from disk

    def to_dict(self) -> dict:
        return {
            "format": "bfr2",
            "version": self.version,
            "created_at": self.created_at,
            "compression": {"algorithm": self.algorithm, "level": self.level},
            "original_size": self.original_size,
            "content_hash": self.content_hash,
            "file_count": self.file_count,
            "files": [f.to_dict() for f in self.files],
            "source": self.source,
            "owner": self.owner,
        }

    @classmethod
    def from_dict(cls, data: dict) -> BackupMetadata:
        compression = data.get("compression", {}) or {}
        files = data.get("files", []) or []
        return cls(
            version=int(data.get("version", FORMAT_VERSION)),
            created_at=str(data.get("created_at", "")),
            algorithm=str(compression.get("algorithm", DEFAULT_ALGORITHM)),
            level=int(compression.get("level", DEFAULT_LEVEL)),
            original_size=int(data.get("original_size", 0)),
            content_hash=str(data.get("content_hash", "")),
            file_count=int(data.get("file_count", len(files))),
            files=[FileEntry.from_dict(f) for f in files],
            source=dict(data.get("source", {}) or {}),
            owner=dict(data.get("owner", {}) or {}),
        )

    @property
    def compression_ratio(self) -> float:
        """Fraction of the original size saved by compression (0.0-1.0).

        1.2 GB -> 430 MB reports 0.642, i.e. 64.2% saved.
        """
        if self.original_size <= 0:
            return 0.0
        ref = self.compressed_size if self.compressed_size is not None else 0
        if ref <= 0:
            return 0.0
        return 1.0 - (ref / self.original_size)


def utc_now_iso() -> str:
    return datetime.now(timezone.utc).isoformat(timespec="seconds")


def supported_algorithms() -> list[str]:
    return list(COMPRESSION_CODES)


def normalize_level(algorithm: str, level: int | None) -> int:
    lo, hi, default = LEVEL_RANGES.get(algorithm, (0, 0, 0))
    if level is None:
        return default
    return max(lo, min(hi, int(level)))


def normalize_algorithm(algorithm: str | None) -> str:
    name = (algorithm or "").strip().lower()
    if name in ("zstandard", "zst"):
        name = ALGORITHM_ZSTD
    if name == "gz":
        name = ALGORITHM_GZIP
    if name not in COMPRESSION_CODES:
        raise FormatError(
            f"Unknown compression algorithm '{algorithm}'; "
            f"supported: {', '.join(supported_algorithms())}"
        )
    return name


def is_bfr2(path: Path) -> bool:
    try:
        with open(path, "rb") as f:
            return f.read(len(MAGIC)) == MAGIC
    except OSError:
        return False


# ---------------------------------------------------------------------------
# Codec streaming primitives
# ---------------------------------------------------------------------------

def _copy_chunks(src: IO[bytes], dst: IO[bytes]) -> None:
    shutil.copyfileobj(src, dst, CHUNK_SIZE)


def compress_stream(src: IO[bytes], dst: IO[bytes], algorithm: str, level: int) -> None:
    algorithm = normalize_algorithm(algorithm)
    level = normalize_level(algorithm, level)
    if algorithm == ALGORITHM_NONE:
        _copy_chunks(src, dst)
    elif algorithm == ALGORITHM_GZIP:
        import gzip

        with gzip.GzipFile(
            fileobj=dst, mode="wb", compresslevel=level or 6
        ) as gz:
            _copy_chunks(src, gz)
    elif algorithm == ALGORITHM_ZSTD:
        try:
            import zstandard
        except ImportError:
            raise CodecUnavailable(ALGORITHM_ZSTD)
        cctx = zstandard.ZstdCompressor(level=level)
        cctx.copy_stream(src, dst, read_size=CHUNK_SIZE, write_size=CHUNK_SIZE)
    elif algorithm == ALGORITHM_BROTLI:
        try:
            import brotli
        except ImportError:
            raise CodecUnavailable(ALGORITHM_BROTLI)
        compressor = brotli.Compressor(quality=level)
        while chunk := src.read(CHUNK_SIZE):
            out = compressor.process(chunk)
            if out:
                dst.write(out)
        dst.write(compressor.finish())


def decompress_stream(src: IO[bytes], dst: IO[bytes], algorithm: str) -> None:
    algorithm = normalize_algorithm(algorithm)
    if algorithm == ALGORITHM_NONE:
        _copy_chunks(src, dst)
    elif algorithm == ALGORITHM_GZIP:
        import gzip

        with gzip.GzipFile(fileobj=src, mode="rb") as gz:
            _copy_chunks(gz, dst)
    elif algorithm == ALGORITHM_ZSTD:
        try:
            import zstandard
        except ImportError:
            raise CodecUnavailable(ALGORITHM_ZSTD)
        dctx = zstandard.ZstdDecompressor()
        dctx.copy_stream(src, dst, read_size=CHUNK_SIZE, write_size=CHUNK_SIZE)
    elif algorithm == ALGORITHM_BROTLI:
        try:
            import brotli
        except ImportError:
            raise CodecUnavailable(ALGORITHM_BROTLI)
        decompressor = brotli.Decompressor()
        while chunk := src.read(CHUNK_SIZE):
            out = decompressor.process(chunk)
            if out:
                dst.write(out)


def decompress_bytes(data: bytes, algorithm: str) -> bytes:
    src = io.BytesIO(data)
    dst = io.BytesIO()
    decompress_stream(src, dst, algorithm)
    return dst.getvalue()


def sniff_algorithm(data: bytes) -> str | None:
    """Best-effort detection for legacy (headerless) blobs."""
    if data[:4] == b"\x28\xb5\x2f\xfd":
        return ALGORITHM_ZSTD
    if data[:2] == b"\x1f\x8b":
        return ALGORITHM_GZIP
    return None


# ---------------------------------------------------------------------------
# Include / exclude matching
# ---------------------------------------------------------------------------

def _match_any(relpath: str, patterns: Iterable[str]) -> bool:
    relpath = relpath.replace("\\", "/")
    for pat in patterns:
        pat = pat.replace("\\", "/").strip()
        if not pat:
            continue
        if fnmatch.fnmatch(relpath, pat):
            return True
        # Directory-style patterns: "ROMs" should match "ROMs/anything"
        stem = pat.rstrip("/")
        if relpath == stem or relpath.startswith(stem + "/"):
            return True
        if fnmatch.fnmatch(relpath, stem + "/*"):
            return True
    return False


def iter_backup_files(
    source_dir: Path,
    include: Iterable[str] | None = None,
    exclude: Iterable[str] | None = None,
) -> list[Path]:
    """Regular files under *source_dir* matching include/exclude globs."""
    include = list(include or [])
    exclude = list(exclude or [])
    out: list[Path] = []
    for entry in sorted(source_dir.rglob("*")):
        if entry.is_symlink() or not entry.is_file():
            continue
        rel = entry.relative_to(source_dir).as_posix()
        if include and not _match_any(rel, include):
            continue
        if exclude and _match_any(rel, exclude):
            continue
        out.append(entry)
    return out


# ---------------------------------------------------------------------------
# Build / read / extract / verify
# ---------------------------------------------------------------------------

def build_backup(
    source_dir: Path,
    output_path: Path,
    *,
    algorithm: str = DEFAULT_ALGORITHM,
    level: int | None = DEFAULT_LEVEL,
    source: dict | None = None,
    owner: dict | None = None,
    include: Iterable[str] | None = None,
    exclude: Iterable[str] | None = None,
) -> BackupMetadata:
    """Archive *source_dir* into a BFR2 container at *output_path*."""
    algorithm = normalize_algorithm(algorithm)
    level = normalize_level(algorithm, level)
    source_dir = Path(source_dir)
    output_path = Path(output_path)
    if not source_dir.is_dir():
        raise FormatError(f"Backup source is not a directory: {source_dir}")

    files = iter_backup_files(source_dir, include=include, exclude=exclude)
    entries: list[FileEntry] = []
    output_path.parent.mkdir(parents=True, exist_ok=True)

    with tempfile.TemporaryDirectory(prefix="bonfire-bfr-") as td:
        tmp_dir = Path(td)
        tar_path = tmp_dir / "payload.tar"
        payload_path = tmp_dir / "payload.bin"

        with tarfile.open(tar_path, "w") as tar:
            for path in files:
                rel = path.relative_to(source_dir).as_posix()
                stat = path.stat()
                entries.append(FileEntry(path=rel, size=stat.st_size, mtime=stat.st_mtime))
                tar.add(str(path), arcname=rel, recursive=False)

        original_size = tar_path.stat().st_size
        content_hash = _hash_file(tar_path)

        with open(tar_path, "rb") as src, open(payload_path, "wb") as dst:
            compress_stream(src, dst, algorithm, level)

        meta = BackupMetadata(
            created_at=utc_now_iso(),
            algorithm=algorithm,
            level=level,
            original_size=original_size,
            content_hash=content_hash,
            file_count=len(entries),
            files=entries,
            source=dict(source or {}),
            owner=dict(owner or {}),
        )
        meta_bytes = json.dumps(meta.to_dict(), separators=(",", ":")).encode("utf-8")

        header = _HEADER.pack(
            MAGIC,
            FORMAT_VERSION,
            COMPRESSION_CODES[algorithm],
            0,
            len(meta_bytes),
        )
        tmp_out = output_path.with_suffix(output_path.suffix + ".tmp")
        with open(tmp_out, "wb") as out, open(payload_path, "rb") as payload:
            out.write(header)
            out.write(meta_bytes)
            _copy_chunks(payload, out)
        tmp_out.replace(output_path)

    return meta


def read_metadata(archive_path: Path) -> BackupMetadata:
    """Read BFR2 metadata without needing the compression codec."""
    archive_path = Path(archive_path)
    try:
        size = archive_path.stat().st_size
        with open(archive_path, "rb") as f:
            header = f.read(HEADER_SIZE)
            if len(header) < HEADER_SIZE:
                raise FormatError(f"File too small to be a BFR2 archive: {archive_path}")
            magic, version, comp_code, _reserved, meta_len = _HEADER.unpack(header)
            if magic != MAGIC:
                raise FormatError(f"Not a BFR2 archive (bad magic): {archive_path}")
            if version != FORMAT_VERSION:
                raise FormatError(
                    f"Unsupported BFR2 version {version} (expected {FORMAT_VERSION})"
                )
            if comp_code not in CODE_TO_ALGORITHM:
                raise FormatError(f"Unknown compression code {comp_code}")
            meta_bytes = f.read(meta_len)
            if len(meta_bytes) != meta_len:
                raise FormatError("Truncated metadata section")
            data = json.loads(meta_bytes.decode("utf-8"))
    except OSError as exc:
        raise FormatError(f"Cannot read archive {archive_path}: {exc}") from exc
    except json.JSONDecodeError as exc:
        raise FormatError(f"Corrupt metadata JSON in {archive_path}: {exc}") from exc

    meta = BackupMetadata.from_dict(data)
    meta.version = version
    meta.algorithm = CODE_TO_ALGORITHM[comp_code]
    meta.compressed_size = max(0, size - HEADER_SIZE - meta_len)
    meta.archive_name = archive_path.name
    return meta


def read_metadata_or_none(archive_path: Path) -> BackupMetadata | None:
    try:
        return read_metadata(archive_path)
    except FormatError:
        return None


def _open_tar(archive_path: Path) -> tuple[tempfile.TemporaryDirectory, Path]:
    """Decompress the payload into a temp tar file; caller must clean up."""
    meta = read_metadata(archive_path)
    tmp = tempfile.TemporaryDirectory(prefix="bonfire-extract-")
    tar_path = Path(tmp.name) / "payload.tar"
    try:
        with open(archive_path, "rb") as src, open(tar_path, "wb") as dst:
            header = src.read(HEADER_SIZE)
            meta_len = _HEADER.unpack(header)[4]
            src.seek(HEADER_SIZE + meta_len)
            decompress_stream(src, dst, meta.algorithm)
    except CodecUnavailable:
        tmp.cleanup()
        raise
    except FormatError:
        raise
    except Exception as exc:
        tmp.cleanup()
        raise FormatError(
            f"Failed to decompress archive {archive_path} "
            f"({meta.algorithm}): {exc}"
        ) from exc
    return tmp, tar_path


def _resolve_selection(members: list[tarfile.TarInfo], selected: Iterable[str] | None) -> list[tarfile.TarInfo]:
    if not selected:
        return [m for m in members if m.isfile() or m.isdir()]
    wanted = [s.replace("\\", "/").strip("/") for s in selected if s.strip()]
    chosen: list[tarfile.TarInfo] = []
    for member in members:
        name = member.name.replace("\\", "/")
        for sel in wanted:
            if name == sel or name.startswith(sel + "/") or fnmatch.fnmatch(name, sel):
                chosen.append(member)
                break
    return chosen


def extract_backup(
    archive_path: Path,
    output_dir: Path,
    selected_paths: Iterable[str] | None = None,
) -> list[str]:
    """Extract a BFR2 archive (or a subset of paths) into *output_dir*.

    Returns the posix-relative paths that were written.  Extraction is
    sandboxed: absolute paths and ``..`` traversal are rejected.
    """
    output_dir = Path(output_dir)
    output_dir.mkdir(parents=True, exist_ok=True)
    tmp, tar_path = _open_tar(archive_path)
    try:
        with tarfile.open(tar_path, "r:") as tar:
            members = tar.getmembers()
            chosen = _resolve_selection(members, selected_paths)
            for member in chosen:
                _validate_member(member)
            tar.extractall(path=str(output_dir), members=chosen, filter="data")
            return [m.name for m in chosen if m.isfile()]
    finally:
        tmp.cleanup()


def _validate_member(member: tarfile.TarInfo) -> None:
    name = member.name.replace("\\", "/")
    if name.startswith("/") or name.startswith("\\"):
        raise FormatError(f"Archive member has absolute path: {name}")
    parts = [p for p in name.split("/") if p not in ("", ".")]
    if any(p == ".." for p in parts):
        raise FormatError(f"Archive member escapes destination: {name}")


@dataclass
class VerifyResult:
    ok: bool
    file_hash: str = ""  # sha256 of the whole container (what DB rows store)
    payload_hash: str = ""  # sha256 of the compressed payload section
    content_hash: str = ""
    content_ok: bool | None = None
    message: str = ""


def verify_archive(
    archive_path: Path,
    expected_hash: str | None = None,
    deep: bool = False,
) -> VerifyResult:
    """Verify a BFR2 archive.

    Shallow verification hashes the whole file — the same digest upload
    pipelines store — and needs no codec.  Deep verification
    additionally decompresses the payload and compares the tar hash
    against the embedded ``content_hash``.
    """
    archive_path = Path(archive_path)
    meta = read_metadata(archive_path)
    with open(archive_path, "rb") as f:
        file_hash = _hash_fileobj(f)
        f.seek(0)
        header = f.read(HEADER_SIZE)
        meta_len = _HEADER.unpack(header)[4]
        f.seek(HEADER_SIZE + meta_len)
        payload_hash = _hash_fileobj(f)

    result = VerifyResult(
        ok=True,
        file_hash=file_hash,
        payload_hash=payload_hash,
        content_hash=meta.content_hash,
        message="ok",
    )
    if expected_hash and expected_hash.lower() != file_hash:
        result.ok = False
        result.message = (
            f"file hash mismatch: expected {expected_hash}, got {file_hash}"
        )
        return result

    if deep:
        if not meta.content_hash:
            result.content_ok = False
            result.ok = False
            result.message = "metadata has no content hash to verify against"
            return result
        try:
            tmp, tar_path = _open_tar(archive_path)
            try:
                actual = _hash_file(tar_path)
            finally:
                tmp.cleanup()
        except FormatError as exc:
            result.ok = False
            result.content_ok = False
            result.message = str(exc)
            return result
        result.content_ok = actual == meta.content_hash
        if not result.content_ok:
            result.ok = False
            result.message = (
                f"content hash mismatch: expected {meta.content_hash}, got {actual}"
            )
    return result


# ---------------------------------------------------------------------------
# Legacy archive support (pre-BFR2 .bfr / .tar.gz blobs)
# ---------------------------------------------------------------------------

def open_payload_tar(archive_path: Path) -> tuple[tempfile.TemporaryDirectory, Path]:
    """Decompress the payload of a BFR2 *or legacy* archive to a temp tar."""
    if is_bfr2(archive_path):
        return _open_tar(archive_path)
    tmp = tempfile.TemporaryDirectory(prefix="bonfire-legacy-")
    tar_path = Path(tmp.name) / "payload.tar"
    try:
        tar_path.write_bytes(decompress_legacy_bytes(archive_path))
    except Exception:
        tmp.cleanup()
        raise
    return tmp, tar_path


def recompress_archive(
    archive_path: Path,
    output_path: Path,
    algorithm: str,
    level: int | None = None,
    source: dict | None = None,
    owner: dict | None = None,
) -> BackupMetadata:
    """Rewrite an archive (BFR2 or legacy) with a different codec.

    The tar payload is preserved byte-for-byte, so the content hash and
    generation semantics stay stable across recompression.
    """
    old_meta = read_metadata_or_none(archive_path)
    tmp, tar_path = open_payload_tar(archive_path)
    try:
        algorithm = normalize_algorithm(algorithm)
        level = normalize_level(algorithm, level)
        output_path.parent.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(prefix="bonfire-recompress-") as td:
            payload_path = Path(td) / "payload.bin"
            with open(tar_path, "rb") as src, open(payload_path, "wb") as dst:
                compress_stream(src, dst, algorithm, level)

            if old_meta is not None:
                created_at = old_meta.created_at
                content_hash = old_meta.content_hash or _hash_file(tar_path)
                files = old_meta.files
                file_count = old_meta.file_count
                src_info = old_meta.source
                owner_info = old_meta.owner
            else:
                import tarfile as _tarfile

                with _tarfile.open(tar_path, "r:") as tar:
                    members = [m for m in tar.getmembers() if m.isfile()]
                files = [
                    FileEntry(path=m.name.replace("\\", "/"), size=m.size, mtime=m.mtime)
                    for m in members
                ]
                created_at = ""
                content_hash = _hash_file(tar_path)
                file_count = len(files)
                src_info = dict(source or {})
                owner_info = dict(owner or {})

            meta = BackupMetadata(
                created_at=created_at,
                algorithm=algorithm,
                level=level,
                original_size=tar_path.stat().st_size,
                content_hash=content_hash,
                file_count=file_count,
                files=files,
                source=src_info,
                owner=owner_info,
            )
            meta_bytes = json.dumps(meta.to_dict(), separators=(",", ":")).encode("utf-8")
            header = _HEADER.pack(
                MAGIC, FORMAT_VERSION, COMPRESSION_CODES[algorithm], 0, len(meta_bytes)
            )
            tmp_out = output_path.with_suffix(output_path.suffix + ".tmp")
            with open(tmp_out, "wb") as out, open(payload_path, "rb") as payload:
                out.write(header)
                out.write(meta_bytes)
                _copy_chunks(payload, out)
            tmp_out.replace(output_path)
        return meta
    finally:
        tmp.cleanup()


def decompress_legacy_bytes(archive_path: Path) -> bytes:
    """Decompress a legacy (headerless) blob into raw tar bytes."""
    data = archive_path.read_bytes()
    algorithm = sniff_algorithm(data)
    candidates = ([algorithm] if algorithm else []) + [
        ALGORITHM_ZSTD,
        ALGORITHM_BROTLI,
        ALGORITHM_GZIP,
    ]
    for name in dict.fromkeys(candidates):
        try:
            return decompress_bytes(data, name)
        except Exception:
            continue
    raise FormatError(f"Could not decompress legacy archive {archive_path}")


def extract_legacy(archive_path: Path, output_dir: Path) -> list[str]:
    """Extract a legacy (headerless) archive by sniffing the codec."""
    data = archive_path.read_bytes()
    algorithm = sniff_algorithm(data)
    candidates: list[str] = []
    if algorithm:
        candidates.append(algorithm)
    candidates += [ALGORITHM_ZSTD, ALGORITHM_BROTLI, ALGORITHM_GZIP]

    tar_data: bytes | None = None
    used: str | None = None
    for name in candidates:
        try:
            tar_data = decompress_bytes(data, name)
            used = name
            break
        except Exception:
            continue
    if tar_data is None:
        raise FormatError(
            f"Could not decompress legacy archive {archive_path} "
            f"(tried: {', '.join(dict.fromkeys(candidates))})"
        )
    del used

    output_dir = Path(output_dir)
    output_dir.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(suffix=".tar", delete=False) as tmp:
        tmp_path = Path(tmp.name)
        tmp.write(tar_data)
    try:
        with tarfile.open(tmp_path, "r:") as tar:
            members = tar.getmembers()
            for member in members:
                _validate_member(member)
            tar.extractall(path=str(output_dir), members=members, filter="data")
            return [m.name for m in members if m.isfile()]
    finally:
        tmp_path.unlink(missing_ok=True)


def list_backup_contents(archive_path: Path) -> BackupMetadata:
    """Metadata for BFR2 archives; synthesized metadata for legacy ones."""
    if is_bfr2(archive_path):
        return read_metadata(archive_path)
    # Legacy blob: sniff and list the tar without extracting.
    data = archive_path.read_bytes()
    algorithm = sniff_algorithm(data)
    candidates = ([algorithm] if algorithm else []) + [
        ALGORITHM_ZSTD,
        ALGORITHM_BROTLI,
        ALGORITHM_GZIP,
    ]
    for name in dict.fromkeys(candidates):
        try:
            tar_data = decompress_bytes(data, name)
        except Exception:
            continue
        with tempfile.NamedTemporaryFile(suffix=".tar", delete=False) as tmp:
            tmp_path = Path(tmp.name)
            tmp.write(tar_data)
        try:
            with tarfile.open(tmp_path, "r:") as tar:
                files = [
                    FileEntry(
                        path=m.name.replace("\\", "/"),
                        size=m.size,
                        mtime=m.mtime,
                    )
                    for m in tar.getmembers()
                    if m.isfile()
                ]
        finally:
            tmp_path.unlink(missing_ok=True)
        return BackupMetadata(
            version=1,
            created_at="",
            algorithm=name,
            level=0,
            original_size=len(tar_data),
            content_hash="",
            file_count=len(files),
            files=files,
            compressed_size=len(data),
            archive_name=archive_path.name,
        )
    raise FormatError(f"Unrecognized legacy archive format: {archive_path}")


def _hash_fileobj(f: IO[bytes]) -> str:
    h = hashlib.sha256()
    for chunk in iter(lambda: f.read(CHUNK_SIZE), b""):
        h.update(chunk)
    return h.hexdigest()


def _hash_file(path: Path) -> str:
    with open(path, "rb") as f:
        return _hash_fileobj(f)
