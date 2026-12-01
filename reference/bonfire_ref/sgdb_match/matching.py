"""Game matching heuristics for SteamGridDB search results.

The strategy is deliberately conservative: search the raw title first (the
provider's autocomplete is already fuzzy), then score candidates against the
game's title. Only a fallback *search term* gets aggressive normalization;
titles are never rewritten for identity purposes, and a candidate must clear
a similarity threshold before any of its artwork is downloaded — better no
art than artwork for the wrong game.
"""

from __future__ import annotations

import re
import unicodedata

from bonfire_ref.sgdb_match.types import SgdbGame

# Trailing edition/re-release markers that routinely defeat exact title
# matching. Removed only from the *end* of a normalized title.
_EDITION_SUFFIXES: tuple[str, ...] = (
    "definitive edition",
    "enhanced edition",
    "ultimate edition",
    "deluxe edition",
    "standard edition",
    "complete edition",
    "collector s edition",
    "digital edition",
    "game of the year edition",
    "game of the year",
    "goty",
    "remastered",
    "remake",
    "director s cut",
    "special edition",
)

# Trademark/copyright glyphs and punctuation → single space before collapse.
_PUNCT_RE = re.compile(r"[^\w\s]", re.UNICODE)
_WS_RE = re.compile(r"\s+")

MIN_MATCH_SCORE = 0.5


def normalize_title(title: str) -> str:
    """Unicode-fold, downcase, de-punctuate and collapse whitespace.

    Accented characters fold to their base form (café → cafe) so titles like
    "Pokemon" still match "Pokémon".
    """
    # Trademark glyphs become separators before decomposition (NFKD would
    # otherwise glue "Limit™" into "limittm").
    cleaned = title.replace("™", " ").replace("©", " ").replace("®", " ")
    decomposed = unicodedata.normalize("NFKD", cleaned)
    without_marks = "".join(ch for ch in decomposed if not unicodedata.combining(ch))
    normalized = unicodedata.normalize("NFKC", without_marks).casefold()
    normalized = _PUNCT_RE.sub(" ", normalized)
    return _WS_RE.sub(" ", normalized).strip()


def strip_edition_suffix(normalized: str) -> str:
    """Remove one trailing edition marker from an already-normalized title."""
    stripped = normalized
    for suffix in _EDITION_SUFFIXES:
        if stripped == suffix:
            break
        if stripped.endswith(f" {suffix}"):
            stripped = stripped[: -len(suffix)].strip()
            break
    return stripped


def fallback_search_term(title: str) -> str:
    """A cleaned-up search term used only when the raw title found nothing."""
    normalized = normalize_title(title)
    stripped = strip_edition_suffix(normalized)
    return stripped or title


def _token_overlap(candidate: str, target: str) -> float:
    cand_tokens = set(candidate.split())
    target_tokens = set(target.split())
    if not cand_tokens or not target_tokens:
        return 0.0
    return len(cand_tokens & target_tokens) / len(cand_tokens | target_tokens)


def title_score(candidate_name: str, target_title: str) -> float:
    """Similarity in [0, 1]: exact > normalized > edition-stripped > tokens."""
    if candidate_name.strip() == target_title.strip():
        return 1.0
    cand_norm = normalize_title(candidate_name)
    target_norm = normalize_title(target_title)
    if cand_norm and cand_norm == target_norm:
        return 0.95
    cand_stripped = strip_edition_suffix(cand_norm)
    target_stripped = strip_edition_suffix(target_norm)
    if cand_stripped and cand_stripped == target_stripped:
        return 0.9
    return max(
        _token_overlap(cand_norm, target_norm),
        _token_overlap(cand_stripped, target_stripped),
    )


def select_best_candidate(
    candidates: list[SgdbGame], target_title: str, min_score: float = MIN_MATCH_SCORE
) -> SgdbGame | None:
    """Pick the best-matching game deterministically, or ``None`` if nothing
    clears ``min_score``. Ties break on the lower provider id."""
    best: tuple[float, SgdbGame] | None = None
    for candidate in candidates:
        score = title_score(candidate.name, target_title)
        if score < min_score:
            continue
        if best is None or score > best[0] or (score == best[0] and candidate.id < best[1].id):
            best = (score, candidate)
    return best[1] if best is not None else None
# >>> rust-anything: title-score-rs is on. `rust-anything disable ../../rust/title-score-rs` removes this block.
def _rust_anything_title_score_rs():
    import importlib, os, sys
    mode = os.environ.get("RUST_ANYTHING_MODE")
    if mode == "old" or os.environ.get("RUST_ANYTHING_UNIT_TITLE_SCORE") == "original":
        return
    at = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../rust/title-score-rs/python"))
    sys.path.insert(0, at)
    try:
        native = importlib.import_module("title_score_rs")
    except ImportError:
        if mode == "new":
            raise
        return
    finally:
        sys.path.remove(at)
    globals().update({name: getattr(native, name) for name in ["title_score"]})


_rust_anything_title_score_rs()
del _rust_anything_title_score_rs
# <<< rust-anything: title-score-rs
