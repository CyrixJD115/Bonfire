"""Verbatim SgdbGame from old_py/server/backend/bonfire/steamgriddb/client.py."""
from __future__ import annotations

from dataclasses import dataclass


@dataclass
class SgdbGame:
    id: int
    name: str
    types: list[str]
