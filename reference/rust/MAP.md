# Bonfire Rust port — map

Goal: port old_py's core logic to Rust (gated with rust-anything) and build the redesigned,
unified Bonfire app (one binary: agent + hub, Svelte/Tailwind UI, Tauri desktop + tray).

Decisions: [DECISIONS.md](DECISIONS.md) — ADR-001 hybrid port, ADR-002 clean data break,
ADR-003 one binary/roles, ADR-004 port.rs included by bonfire-core, ADR-005 v1 save sources,
ADR-006 stack, ADR-007 security model, ADR-008 Python string semantics, ADR-009/011 recording
hygiene, ADR-010 ported copies, ADR-012 known defects fixed above the ports.
Run every rust-anything command through `rust/ra.sh` (bfr: `RA_PRIVATE_TMP=1 rust/ra.sh`).
Terms: [GLOSSARY.md](GLOSSARY.md). Measured state: `rust-anything map --write` → PORT_MAP.md.

## Units (repo root: `Bonfire_src/reference`)

| Unit | Source | Crate | State |
| --- | --- | --- | --- |
| `bonfire_ref/sgdb_match/` | server `steamgriddb/matching.py` | `rust/sgdb-match` | done — gate passed, 1665/1665, 2.4x |
| `bonfire_ref/pathres/` | client `path_resolver.py` | `rust/pathres` | done — gate passed, 2848/2848, 3.1x |
| `bonfire_ref/steam/` | client `scanner.py` (library parsing only) | `rust/steam` | done — gate passed, 48/48 (fixtures) |
| `bonfire_ref/heroic/` | client `heroic_scanner.py` | `rust/heroic` | done — gate passed, 51/51 (fixtures, via facade) |
| `bonfire_ref/bfr/` | client `backup_format.py` (= server `archive_format.py`) | `rust/bfr` | done — gate passed, 1685/1685, 1.3x (build 6.5x) |

Every unit: gate passed (re-verified 2026-12-01). Exports PORT_MAP lists as "kept in the
original" are data classes (Rust structs in the ports/engine) or functions the bridge would
not record because they read the environment (`detect_wine_user`, `resolve_windows_native`,
`heroic_config_candidates`, `find_steam_roots`): they exist in Rust as private functions of the
ports or in `bonfire-core` (`scan/steam.rs` finds more Steam roots than the original).
The stream helpers `compress_stream`/`decompress_stream`/`open_payload_tar` take Python file
objects; their Rust twins are the bfr port's private codec layer.

## Redesigned (not ported; ADR-001) — done

HTTP API (`crates/bonfire-server`), database (`bonfire-core/src/store.rs`), auth, watcher and
scheduler, hub sync, SteamGridDB client + art cache, Ludusavi rule engine, launcher/emulator/
RecompLauncher scanners, Svelte UI (`ui/`), Tauri shell + tray (`app/`). Remaining ideas:
`Bonfire_src/docs/ROADMAP.md`. Next session: read [HANDOFF.md](HANDOFF.md).

## Out of scope

Importing old databases/configs (ADR-002). Electron. PyInstaller/Nuitka builds.
