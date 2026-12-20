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

## ADR-018: One engine per install; the iced desktop companion
Status: accepted (2026-12-01)
Context: the Tauri window, `bonfire serve` and the new native companion can all host the
engine; two of them on one database meant two watchers and two schedulers backing up the same
games (the Tauri app fell back to a random port and started a second engine).
Decision: whoever starts first takes an OS file lock (`<data>/bonfire.lock`, released by the
OS on exit or crash) and publishes its URL in `runtime.json` (`bonfire_core::instance`). The
others become clients: the Tauri app opens only its window onto that URL (`dashboard_only`),
`serve` refuses to start, `bonfire checkpoint` posts to the running one. The companion
`bonfire-desk` (iced 0.14, tiny-skia renderer) is a pure API/WebSocket client: it hosts the
engine when nothing else does, connects otherwise, and takes over when its host exits. Its
tray is a StatusNotifierItem over D-Bus on Linux (`ksni`, works on Wayland bars without GTK)
and `tray-icon` on Windows/macOS. The GUI crate is a workspace member but not a default
member, so headless builds and Docker never compile it. "Start with the system" writes an XDG
autostart entry (Linux), the `Run` key (Windows) or a LaunchAgent (macOS). A click on the tray
icon toggles the panel next to it (tray coordinates are physical pixels, corrected with the
window's scale once open; Wayland gives none, so it is centred there).
`BONFIRE_DESK_SELFTEST=1` drives the app through the tray's own action channel and checks the
engine's answers; CI runs it on Linux, Windows and macOS (with a real tray icon required on the
latter two, and autostart switched on and off for real).

## ADR-019: End-to-end encrypted uploads
Status: accepted (2026-12-01)
Decision: a person's devices derive one key from a passphrase (argon2id, 64 MiB, t=3) with a
per-user random salt the hub hands out (`/hub/whoami`). Uploads are encrypted on the device
(`BFRE`: header as associated data; XChaCha20-Poly1305 per 1 MiB chunk, nonce = random prefix
+ counter + last flag, i.e. STREAM — no reordering, dropping or truncation). The hub stores the
blob, its file hash and the metadata the device sends (sizes, counts, content hash,
`data_hash`/`sync_hash` — equality of saves, not their contents). Downloads are decrypted on
the device and stored plain. A key id in the header names the passphrase; a device with
another one gets a clear error. Replication copies encrypted blobs as they are.
Consequences: the hub cannot list files, diff or restore encrypted backups (UI says so);
losing the passphrase loses access to the hub copies (the devices' own copies stay plain).

## ADR-020: Windows registry saves
Status: accepted (2026-12-01)
Decision: Ludusavi `registry` rules are parsed (manifest index bumped to `-v2`). For a Windows
game in a Wine/Proton prefix the matching key blocks of `user.reg` / `system.reg` (HKLM also
under `Wow6432Node`) are exported verbatim to `<data>/registry/<game>/registry.reg` before
every backup (rewritten only on change, so dedupe and diffs work), and that file is a save
location like any other. After a restore it is imported: the keys' blocks in the hive are
replaced (a `.bonfire-bak` copy of the hive is kept), refused while the game runs. Wine keeps
the registry in memory and writes the hives back when its `wineserver` exits, so an import also
waits (up to 30 s) until no wineserver serves the prefix — detected by connecting to its socket
`/tmp/.wine-<uid>/server-<dev>-<inode>/socket` (a stale socket refuses), and on Linux by a
`wineserver` process whose `WINEPREFIX` is the prefix (Proton's runs inside the Steam runtime) —
and otherwise skips the keys with a warning naming `wineserver -k`. On Windows
the real registry is read and written through `winreg` and exported as JSON. A sidecar
`keys.json` records the keys and the prefix.

## ADR-021: Sync between one person's devices
Status: accepted (2026-12-01)
Context: with several devices on one hub, "a newer save is on the Deck" and "the same game was
played on two devices" must be told apart, without ever silently overwriting progress.
Decision: every backup records `sync_hash` (the saves' identity with paths relative to their
save folders — absolute paths differ per device) and `parent_hash` (the device's sync base
when it was made). Per game the device keeps a base (`sync_state`): the saves both sides last
agreed on and when. The hub answers `/hub/latest` with the other devices' newest backup per
game plus its ancestor chain (following parents through the game's backups). A remote save is
`remote_newer` only when this device has not changed since the base *and* the remote descends
from the base; otherwise `conflict`. Remotes older than the base, equal to it, or declined are
ignored. The base moves only after a fresh look (after an upload, restoring the other save,
or resolving), so two offline sessions are caught by whichever device syncs second.
Resolutions: use theirs (safety backup first), keep mine (the other is declined), keep both
(the other is downloaded and pinned). On the hub itself the same logic runs on its catalogue.
`sync.auto_pull` takes newer saves automatically when nothing changed locally.

## ADR-022: Hub ↔ hub replication
Status: accepted (2026-12-01) — replaces the old server's peers for many users
Decision: a peer is another hub plus an admin API token made there. Both catalogues are
compared by archive file hash; `push`/`pull`/`both` send only what the other lacks. Backups
keep owner (by user name; created as a member without password when missing), device, note,
pin and `origin_hub`, and are never sent back to the hub they came from. Peers run on their own
interval. Endpoints: `/peer/index`, `/peer/backups` (upload), `/peer/backups/{id}/file`.

## ADR-023: Per-title emulator saves
Status: accepted (2026-12-01)
Decision: with `scan.split_emulator_saves` (default on), RetroArch (per ROM name, saves and
states, per-core subfolders), Dolphin (Wii titles via `banner.bin`, GameCube GCI saves grouped
by game id with the title from the save comment), PPSSPP and RPCS3 (save folders grouped by
the 9-character game id, title from `PARAM.SFO`) become one game per title (`emu:<emu>:<id>`)
sharing the emulator's folders, told apart by include globs. Added later: PCSX2 folder memory
cards (one folder per save, named `<region><serial>…`; grouped by serial, title from the save's
`icon.sys` in Shift-JIS with full-width letters narrowed; states `<serial> (<crc>).NN.p2s`) and
DuckStation per-game cards (`<title>_N.mcd`). What titles don't cover — raw PCSX2 cards,
DuckStation shared cards and states, Dolphin raw cards and states — stays with the emulator. The fingerprint now honours
include/exclude globs, so one title's change does not mark the others as changed. What titles
don't cover (Dolphin raw memory cards and states) stays with the emulator entry.

## ADR-024: Requests for devices ("restore to my device")
Status: accepted (2026-12-01)
Decision: the hub queues `device_commands` (`restore` + hub backup id) for a user's own
device; devices poll `/hub/commands` every minute, report `running`/`done`/`failed`, and
always take a safety backup first. Requests lapse after a day. A device can refuse them
(`hub.accept_remote_restore`). The hub itself as target restores immediately (owner only).
