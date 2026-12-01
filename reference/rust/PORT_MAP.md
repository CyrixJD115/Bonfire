# Port map: reference

6 of 8 units have a Rust port; no original changed since it was recorded.

## Ports

| Unit | Crate | In Rust | Kept in the original | Cases | Last diff | Original | Last change |
| --- | --- | --- | --- | ---: | ---: | --- | --- |
| `bonfire_ref/bfr/` | `rust/bfr` | `supported_algorithms`, `normalize_level`, `normalize_algorithm`, `is_bfr2`, `decompress_bytes`, `sniff_algorithm`, `iter_backup_files`, `build_backup`, `read_metadata`, `read_metadata_or_none`, `extract_backup`, `verify_archive`, `recompress_archive`, `decompress_legacy_bytes`, `extract_legacy`, `list_backup_contents` | `utc_now_iso`, `compress_stream`, `decompress_stream`, `open_payload_tar`, `FormatError`, `CodecUnavailable`, `FileEntry`, `BackupMetadata`, `VerifyResult` | 1685 | 1685/1685 | unchanged | none |
| `bonfire_ref/heroic/` | `rust/heroic` | `heroic_scan_configs`, `heroic_resolve_save_targets`, `heroic_scan`, `detect_heroic_config_dir` | `heroic_config_candidates`, `HeroicGameConfig`, `ResolvedSaveTarget`, `HeroicScanner`, `SyncStatus`, `HeroicGame` | 51 | 51/51 | unchanged | none |
| `bonfire_ref/pathres/` | `rust/pathres` | `normalize_separators`, `resolve_wine_path`, `resolve_wine_save_path`, `resolve_save_path`, `resolve_epic_save_path` | `detect_wine_user`, `resolve_windows_native`, `ResolvedSavePath` | 2848 | 2848/2848 | unchanged | none |
| `bonfire_ref/sgdb_match/` | `rust/sgdb-match` | `normalize_title`, `strip_edition_suffix`, `fallback_search_term`, `title_score`, `select_best_candidate` | `SgdbGame` | 1665 | 1665/1665 | unchanged | none |
| `bonfire_ref/sgdb_match/matching.py` | `rust/title-score-rs` | `title_score` | `normalize_title`, `strip_edition_suffix`, `fallback_search_term`, `select_best_candidate` | 293 | 293/293 | unchanged | 2026-12-01: switched on, 293/293 cases match |
| `bonfire_ref/steam/` | `rust/steam` | `get_library_folders`, `get_installed_games` | `find_steam_roots` | 48 | 48/48 | unchanged | none |

## Not ported yet

In the order `analyze` suggests.

| Unit | Status | Lines | Exports | Readiness |
| --- | --- | ---: | ---: | ---: |
| `workload.py` | ready | 33 | 0 | 100 |
| `bonfire_ref/` | ready | 0 | 0 | 100 |

Regenerate with `rust-anything map --write`. Commit this file: when the original changes upstream, the next map marks every port whose recording it outdated.
