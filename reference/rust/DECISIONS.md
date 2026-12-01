# Bonfire Rust port — decisions

Source of truth for the port and the redesign. Numbered in order, never renumbered.
A changed decision gets a new ADR that supersedes the old one.

## ADR-001: Hybrid port
Status: accepted (2026-12-01)
Context: old_py is two Python apps (client daemon + FastAPI server) with two Svelte UIs.
About 40% is self-contained logic (BFR2 archive format, Wine/Proton path resolution,
Heroic/Steam library parsing, SteamGridDB title matching); the rest is HTTP plumbing and UI
the user wants redesigned and merged.
Decision: every core logic module is staged verbatim under `reference/bonfire_ref/<unit>/`
and ported through rust-anything (bridge → record → port → diff → gate). A unit is done only
when `rust-anything gate` passes. The HTTP API, database and UI are a fresh design (no front
door, no replay of the old routes): porting two servers we are merging would be wasted work.
Consequences: the gated `port.rs` files are the single implementation of that logic; the app
includes them as modules (ADR-004). Known bugs in ported logic are fixed only as explicit,
user-approved `known-diffs.jsonl` entries, or in new code layered on top.

## ADR-002: Clean break for data
Status: accepted (2026-12-01)
Context: old installs have `bonfire.db` (server), `state.db` (client) and
`~/.config/bonfire-client/config.yaml`.
Decision: new database schema, new config file, new data directories; no importer.
The BFR2 container itself is kept (it is a sound, self-describing format), so the archive
layer is ported faithfully, but nothing promises the new app reads old databases.
Consequences: old backups can still be opened by `bonfire inspect`/`restore` because BFR2 and
the legacy blob reader are ported; their catalogue rows are not migrated.

## ADR-003: One binary, roles
Status: accepted (2026-12-01)
Context: client and server must be bundled into one platform.
Decision: a single `bonfire` Rust binary. Every install runs the **agent** (discover, watch,
back up, restore). Any install can also be a **hub** that stores backups for other machines.
`bonfire serve` runs headless (NAS/Docker); the Tauri desktop app embeds the same engine and
adds a system tray. Machines pair with a hub using a pairing code that mints a device token.
One Svelte UI serves every role.
Consequences: one HTTP API (`/api/v1`), one database per install, one UI build embedded in the
binary.

## ADR-004: Ported units are included, not linked through bindings
Status: accepted (2026-12-01)
Context: unit crates under `reference/rust/<unit>` are PyO3 `cdylib`s; linking PyO3 into the
app is wrong.
Decision: the app's `bonfire-core` crate includes each gated `src/port.rs` with
`#[path = ".../port.rs"] mod <unit>;`. `port.rs` stays pure Rust (no PyO3), so the exact gated
code ships.
Consequences: changing ported logic means editing `port.rs` and re-running `gate`.

## ADR-005: Save sources for v1
Status: accepted (2026-12-01)
Decision: Steam (all library folders, Proton prefixes, Steam Cloud `userdata`), Heroic
(Epic/GOG/Amazon/sideload), more PC launchers (Lutris, Bottles, standalone Legendary,
itch, Windows Epic/GOG installs), emulators (RetroArch, Dolphin, PCSX2, RPCS3, PPSSPP,
DuckStation, Ryujinx-family, Cemu, …), RecompLauncher (`library.json` + per-game save
templates) and user-defined custom sources.
Save locations come from a full Ludusavi manifest rule engine (path placeholders, globs,
OS/store constraints), replacing the old partial substitution in `scanner.py`.

## ADR-006: Stack
Status: accepted (2026-12-01)
Decision: Rust 2024 edition; tokio + axum for HTTP/WebSocket; rusqlite (bundled SQLite) with
embedded migrations; reqwest (rustls) for outbound HTTP; zstd/brotli/flate2 + tar for BFR2;
notify for file watching; sysinfo for process detection; clap for the CLI; rust-embed for the
UI; Tauri 2 (tray-icon feature) for the desktop shell. UI: SvelteKit (static adapter),
Svelte 5 runes, Tailwind CSS v4, TypeScript.

## ADR-007: Security model
Status: superseded by ADR-013 (2026-12-01)
Context: the old server exposed every route except uploads without authentication on 0.0.0.0,
so anyone on the LAN could mint API tokens, delete backups or change config.
Decision: every `/api/v1` route needs auth except `GET /api/v1/health`. Loopback requests
from the local UI use a session cookie issued at first-run setup (admin password, argon2id).
Agents/peers use bearer device tokens (stored as SHA-256 hashes, shown once). The server binds
127.0.0.1 by default; hub mode binds where configured.

## ADR-008: Python string semantics in ported units
Status: accepted (2026-12-01)
Decision: where Python `str` behaviour reaches output, ports reproduce it exactly:
`str.isspace` (incl. U+001C–U+001F) for strip/split/`\s`, `re` Unicode `\w` as general
category L*/N* or `_`, `str.casefold` via `caseless`, `unicodedata.combining` via canonical
combining class. Checked by recorded regex traps.

## ADR-009: Staging and recording hygiene
Status: accepted (2026-12-01)
Context: `path_resolver.py` and `heroic_scanner.py` end in an `if __name__ == "__main__"`
demo that only prints sample resolutions; `bridge` then treats their functions as a CLI and
keeps them in Python. Separately, rust-anything runs the original and the port in a temp
work dir named after its own PID (`/tmp/rust-anything-app-unit-<pid>-0`), so cases with
relative paths record a different absolute path on every run (685 pathres cases).
Decision: the demo harness is removed from the staged copies (not app behavior). All
rust-anything commands for the units run through `rust/ra.sh`, which starts rust-anything in
its own PID namespace (`bwrap --unshare-pid`), making that work dir identical for record,
diff and gate. Fixture trees the recordings resolve against live in `<crate>/fixtures/`
and are rebuilt by `fixtures/make_fixtures.py`.
Consequences: no recorded case is edited or excused; the port is compared under the same
working directory the original ran in.

## ADR-010: Gated ports reach the app as byte-identical copies
Status: accepted (2026-12-01) — refines ADR-004
Context: `gate` rejects a port that depends on another unit crate (PyO3 build script) or that
includes a module from outside its crate with `#[path]`. Heroic needs pathres; the app needs
all five ports without PyO3.
Decision: `crates/ported/<unit>` are pure-Rust crates whose `src/port.rs` (+ `src/port/`) are
byte-identical copies of `reference/rust/<unit>/src/`, refreshed by `scripts/sync-ports.sh`;
the copy check in `crates/bonfire-core` tests fails when they drift. The heroic unit crate
depends on the pure `bonfire-pathres` crate (no build script), which the gate accepts.
The heroic class logic is recorded through `bonfire_ref/heroic/facade.py`, a function facade
that only constructs `HeroicScanner` and returns its results as dicts (classes with
`@property` cannot be bridged).
Consequences: the app ships exactly the gated code; a port change means re-gating and
re-syncing.

## ADR-011: bfr recording hygiene
Status: accepted (2026-12-01)
Context: bfr's functions write files. Generated cases with relative paths (`notes.txt`,
`.hidden`) wrote archives into the harness work dir that later cases read, and the harness
does not reset that state the same way between record and diff; cases using pytest's tmp dirs
pointed at files pytest rotates away; absolute generated paths (`/tmp/report.tar.gz`) leaked
between runs. The bridge also cannot construct `brotli.error` (module not loaded) or
`UnicodeDecodeError` (five-argument constructor).
Decision: bfr is recorded with `--count 0` from `inputs.jsonl`: every case the generator made
for the pure functions (normalize_*, sniff, decompress_bytes) plus curated cases over the
absolute-path fixture tree (`fixtures/make_fixtures.py`, built by the original) for the
filesystem functions; `RA_PRIVATE_TMP=1 rust/ra.sh` gives each run an empty `/tmp`.
`bonfire_ref/bfr/_bridge_errors.py` re-exports the original's exception classes (and a
one-argument `UnicodeDecodeError` subclass) so the port raises the same Python classes.
Consequences: 1685 cases, all filesystem behavior checked against fixtures the original
built; no case edited or excused.

## ADR-012: Known defects kept in the ports, fixed in the engine
Status: accepted (2026-12-01)
Context: faithful ports keep the original's bugs (ADR-001). Found while porting:
- steam `get_installed_games` derives `install_dir` from the display `name`, not `installdir`;
- bfr hardlinked files are archived as LNKTYPE members that `extract_backup` skips
  (only REGTYPE/dirs are selected), so their content is lost on restore;
- bfr `level` omitted vs `None` both reach the port as `None` (gzip default 6 vs 3);
- the old scanner's `<base>` placeholder meant `drive_c`, while Ludusavi's `<base>` is the
  game's install folder.
Decision: the ports stay faithful; `bonfire-core` reads `installdir` itself, stages hardlinked
files as regular copies before archiving, always passes an explicit level, and implements
Ludusavi placeholders in its own resolver.

## ADR-013: Security model as built
Status: accepted (2026-12-01) — supersedes ADR-007
Context: the desktop app and the tray talk to the local server; a single-user desktop should
not need a password, but a local web server is reachable by malicious web pages and proxies.
Decision: requests from loopback are trusted unless `server.require_auth_local`, and only when
the `Host` header is a single loopback name (DNS rebinding) and no proxy header is present.
Everything else needs a session (argon2 admin password) or an API token; device tokens reach
only `/api/v1/hub/*`. Every mutating request needs the `x-bonfire` header (CSRF). A server
bound to the network with no admin can be claimed only with the setup code printed at start.
Login and pairing are rate-limited. Covered by `crates/bonfire-server/tests/api.rs`.

## ADR-014: Users, roles and a household hub
Status: accepted (2026-12-01)
Context: one Bonfire should keep saves for several people (you, family, friends), each with
their own devices, without seeing each other's games.
Decision: schema v2 adds `user_id` to games (unique per user + key), devices, tokens, events
and pairing codes; users get `role` (admin/member), `display_name`, `quota_bytes`, `disabled`
and `prefs` (UI theme, synced). The owner is the first admin and the identity of the local
agent and of trusted loopback requests. A pairing code belongs to the user who made it, so a
device uploads into that user's library; quotas are enforced before an upload is received.
Members never act on the machine's files (restore, folder browse, sources, settings, scans).
Other users' ids answer 404. Invite codes let people create their own account. Covered by
`users_are_isolated` in `crates/bonfire-server/tests/api.rs`.

## ADR-015: Versioned migrations and database self-care
Status: accepted (2026-12-01) — amends ADR-002
Decision: `meta.schema_version` drives ordered migrations, each in a transaction with foreign
keys off for table rebuilds and a `foreign_key_check` before commit. On open: `PRAGMA
quick_check`; daily `VACUUM INTO` snapshots in `db-snapshots/` (kept N days); archives are
re-verified when their last check is older than N days.

## ADR-016: Play-aware backups, content dedupe and live diffs
Status: accepted (2026-12-01)
Context: Elden Ring rewrites its save about once a minute while playing; every write became a
backup. Process detection never saw Proton games because sysinfo's default process refresh
does not load command lines.
Decision: processes are refreshed with `cmd` + `exe`, and Steam games also match the
`AppId=<id>` argument of Steam's launch wrapper. While a game runs, change-triggered backups
are held (one backup on exit, optional checkpoint every N minutes); outside play a per-game
cooldown spaces automatic backups. Every backup stores a per-file manifest with SHA-256
(`backup_files`) and a `data_hash`; identical bytes with new mtimes never make a new backup.
Manifests give the live "changes since last backup" view and backup-to-backup comparison.
Play sessions are recorded.

## ADR-017: Save sources beyond Ludusavi
Status: accepted (2026-12-01)
Decision: Steam's local `appinfo.vdf` (v28/v29 binary KeyValues) is parsed for `ufs/savefiles`
(Steam Auto-Cloud rules, with `rootoverrides`) as a new save origin `steam_autocloud`, and for
SteamDB-style facts (developer, publisher, release, genres, Deck status, cloud quota).
`localconfig.vdf` gives play time; ProtonDB's summary endpoint gives Linux ratings (cached a
week in `meta_cache`). Games where Steam declares no cloud storage are flagged "No Steam Cloud".
