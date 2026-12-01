"""Exception classes the Rust port of ``backup_format`` raises through the PyO3 bridge.

The generated bridge builds an exception from ``"<module>.<Class>: <text>"`` by calling
``Class(text)``. These names make the port raise the very classes the original raises
(rust/DECISIONS.md ADR-011). No behavior lives here.
"""

from __future__ import annotations

import builtins
from gzip import BadGzipFile  # noqa: F401
from tarfile import ReadError  # noqa: F401
from zlib import error as zlib_error  # noqa: F401

from brotli import error  # noqa: F401
from zstandard import ZstdError  # noqa: F401


class UnicodeDecodeError(builtins.UnicodeDecodeError):
    """A ``UnicodeDecodeError`` built from its message alone."""

    def __init__(self, text: str) -> None:
        super().__init__("utf-8", b"", 0, 1, text)
        self._text = text

    def __str__(self) -> str:
        return self._text
