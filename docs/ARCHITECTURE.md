# Architecture

## One engine, three front ends

```
             ┌──────────────── bonfire-core (Bonfire engine) ────────────────┐
 scanners ──►│ Detected games ─► Ludusavi resolver ─► save locations (SQLite)│
             │ backup: fingerprint → BFR2 archive (gated bfr port) → catalogue│
             │ restore: extract → map roots → atomic copy (+ safety backup)   │
             │ watch: file events · process exits · schedule · hub retries    │
             │ events ──► broadcast bus (Live: status / event / game / library)│
             └───────────────▲────────────────────────▲───────────────────────┘
                             │                        │
      bonfire-server (axum: /api/v1, /api/v1/ws, hub + peer endpoints, embedded UI)
           ▲                    ▲                     ▲                     ▲
     bonfire CLI         Tauri desktop         Web browser            Docker / NAS
   (`bonfire serve`)   (Svelte UI + tray)      (Svelte UI)           (`serve --hub`)
```

The first engine host holds `bonfire.lock` and publishes its address in `runtime.json`.
Tauri connects to a running service or starts the engine itself. In `--client` mode the
service retains responsibility for restarts. Each window and the native tray subscribe
to the same event stream. The dashboard and compact notification panel use the same
SvelteKit build. Neither window needs Tauri IPC permissions. The server persists a
read position per account and broadcasts updates only to that account.

Every install runs the same engine. The **hub** role is a flag: it accepts uploads from paired
devices and stores them as backups owned by those devices, in the same tables as local ones.

## Data

- `config.toml` (config dir): every setting; secrets are write-only over the API.
- `bonfire.db` (data dir, SQLite WAL): `devices`, `games` (key = `steam:<appid>`,
  `heroic:<store>:<app>`, `lutris:<slug>`, `recomp:<id>`, `emu:<id>`, `custom:<slug>`…),
  `save_locations` (origin: manifest / launcher / steam_cloud / user; per-location enable),
  `backups` (generation per game+device, content hash, file hash, change fingerprint, trigger,
  pinned, note, hub id), `events`, `tokens`, `users`, `sessions`, `pairing_codes`, `art`.
- Backups: `<backups dir>/<game key slug>/<timestamp>-<uuid>.bfr`; hub uploads under
  `<data dir>/hub/<device>/…`.

## BFR2 archives

16-byte header (`BFR2`, version, codec code, metadata length) + metadata JSON + compressed tar.
A backup with several save roots (e.g. a Proton prefix folder and the Steam Cloud mirror) is
staged as `0/`, `1/`, … and the metadata's `source.roots` maps each back to its original path,
and `source.pairs` records optional portable names. The sync hash includes named slots
and relative file paths. A restore resolves these names against enabled local locations.
The preview uses the same planner. Older foreign archives require an unambiguous match
or an explicit export folder. A safety copy must cover every existing file about to
be replaced. Restoration verifies the archive and stages selected files before writing.
Each file replacement is atomic. A multi-file restore can still be interrupted between files.

## Users

Every game, device, token and event belongs to a user (ADR-014). The owner (first admin) is
what this machine's scanner and watcher act as; hub uploads land in the uploading device's
user. Members only ever see their own data and never act on the host's files.

## Between devices (ADR-021)
Each backup records `sync_hash` (its saves with paths relative to their save folders, so the
same saves match on any device) and `parent_hash` (the sync base it was made from). Per game a
device keeps a base in `sync_state`; the hub's `/hub/latest` gives the other devices' newest
backup with its ancestor chain. Newer-and-descending-from-the-base = `remote_newer`; anything
else that differs = `conflict`. Uploads can be end-to-end encrypted (`BFRE`, ADR-019); hubs
replicate to peers by archive hash (ADR-022); the hub queues `device_commands` that devices
poll (ADR-024).

## Change detection

A backup stores a fingerprint of `(relative path, size, mtime)` over all enabled locations.
Automatic backups are skipped when the fingerprint is unchanged; the library status
(`protected` / `changed` / `unprotected` / `no_saves`) comes from the same comparison.
When the fingerprint differs, a per-file SHA-256 manifest decides: byte-identical saves are
not backed up again (the stored fingerprint is refreshed). The manifest of each backup is kept
in `backup_files` and powers the live diff and backup comparison (`manifest.rs`).

Automatic backups follow a play-aware policy (`Bonfire::hold_reason`, ADR-016): while a game
runs they wait for its exit (or an in-game checkpoint); otherwise a per-game cooldown applies.

## The ported core

`crates/ported/*` are byte-identical copies of the gated `reference/rust/<unit>/src/port.rs`
(ADR-010); a test fails if they drift. The engine uses them through thin typed adapters
(`archive.rs`, scanners) and fixes the original's known defects above them (ADR-012), so the
ports stay faithful and re-gatable.
