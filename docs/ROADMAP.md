# Roadmap

## Migrated from old_py

| Old (Python) | New |
| --- | --- |
| client `scan` (Steam + Heroic) | all launchers + emulators + RecompLauncher; full Ludusavi rules |
| client `compress` / BFR2 format | gated `bfr` port; multi-root archives; `bonfire inspect/extract` |
| client `upload` to server, multiple servers | hub pairing + device tokens + retrying uploads |
| client `watch` (processes + dirs) | file watcher (debounced) + process-exit detection incl. Proton |
| client tray (pystray) | Tauri desktop app with system tray |
| client custom sources + include/exclude | custom folders with globs, any location toggle |
| client local retention | retention per game: keep last N, max age, pinning |
| client state.db + server bonfire.db | one SQLite schema (clean break, ADR-002) |
| server SvelteKit dashboard + client dashboard | one SvelteKit + Tailwind UI |
| server SteamGridDB art + matching | Steam CDN + SteamGridDB, gated `sgdb_match` port |
| server versions, sync events, downloads | backup timeline, activity log, downloads, notes |
| server verify / recompress / optimize | deep verify, per-backup recompress, `optimize` |
| server API tokens | API tokens + admin login + device tokens |
| server retention settings | in Settings → Backups |
| server storage report | Overview + `/storage` |
| server peer replication | device → hub sync (hub ↔ hub: below) |

## Fixed on the way

- The old server API was unauthenticated except uploads (anyone on the LAN could mint tokens,
  delete backups, change config). Now: auth everywhere, CSRF header, DNS-rebinding and proxy
  checks, setup code for remote first run.
- Ludusavi `<base>`/`<root>`/`<game>`/`<storeUserId>`, globs and OS/store filters were ignored;
  `<winAppData>` mapped to `~/.config` on Linux.
- Steam install folders came from the display name, not `installdir`.
- Hardlinked save files were archived as links and lost on restore.
- Steam games imported into Lutris showed up twice.
- Sync status matched games by title; now by stable key + content fingerprint.
- Restore overwrote saves with no way back; now a safety backup is taken first and files are
  written atomically.

## Added in the second round

- **Multi-user hub** (ADR-014): accounts with roles and quotas, invites, per-user pairing,
  per-user libraries; setup wizard asks *just this PC / hub for everyone / sync to a hub*.
- **Play-aware backups** (ADR-016): the Elden-Ring-every-minute problem — held while playing,
  backup on exit, checkpoints, cooldown, byte-identical dedupe, play sessions.
- **Live diff** of saves vs. the last backup, and compare any two backups, file by file.
- **More sources** (ADR-017): Steam Auto-Cloud rules, Steam store facts, play time, ProtonDB,
  "No Steam Cloud" warnings, save size history.
- **Robust database** (ADR-015): migrations, integrity check, daily snapshots, scheduled
  re-verification of archives, low-disk guard.
- **Notifications**: ntfy, Discord, Gotify or any webhook.
- **UI**: 7 themes, any accent colour, animated backgrounds (embers, aurora, ashfall, stars,
  grid), glass panels, density, reduced-motion support, page transitions, command palette
  (Ctrl+K), activity heatmap, space-by-game, appearance synced per user.
- **CLI**: `users`, `user-add`, `changes`, `info`, `snapshot`.

## Added in the third round

Everything the previous "Next" list held, plus:

- **Native desktop companion** (`bonfire-desk`, iced; ADR-018): lives in the system tray
  (StatusNotifierItem on Linux — works on Wayland bars —, native tray on Windows/macOS) with the
  summary and the everyday actions (back up all, checkpoint the running game, pause, scan,
  open the dashboard in the Bonfire window or the browser). Small native windows for the quick
  panel, conflicts / newer saves on other devices, and new games. Desktop notifications with
  buttons (Linux) for conflicts, reminders, new games, failures and game starts. Hosts the
  engine when nothing else does and takes over when its host exits; one engine per install.
- **Conflicts between devices** (ADR-021): newer saves elsewhere and real conflicts are told
  apart by save history (`sync_hash`, parents, ancestors), never by timestamps alone; use
  theirs / keep mine / keep both; optional automatic pull of newer saves.
- **Named checkpoints**: one click (game page, tray, `bonfire checkpoint` bound to a key) makes
  a pinned backup with a note, even when nothing changed.
- **Reminders**: saves changed and not backed up for hours, games never backed up, played
  without a backup for weeks — snoozable per game; on the overview and as notifications.
- **New-game prompts**: games a scan found are offered for tracking (overview, companion).
- **Restore to my device** (ADR-024): from the hub's web UI to any of your devices.
- **Artwork picker**: Steam and SteamGridDB candidates, search for the right game, or upload.
- **Hub ↔ hub replication** (ADR-022) and **end-to-end encrypted uploads** (ADR-019).
- **Per-game schedules** (own interval or none, back up on startup).
- **Move existing backups** to a new folder (rename or copy-and-verify, progress live).
- **Windows registry saves** (ADR-020): Wine/Proton prefixes and Windows.
- **Per-title emulator saves** (ADR-023): RetroArch, Dolphin, PPSSPP, RPCS3.
- **Registry restores wait for Wine**: an import waits until no `wineserver` serves the prefix
  (which would write its in-memory registry back over it), or skips the keys with a clear warning.
- **RecompLauncher catalog save templates** (`cache/pc-catalog.json` `apps[].saves`, published
  by recomplauncher.com).
- **One engine per install** (ADR-018): the Tauri window, `bonfire serve` and the companion
  never run two engines on one database.
- **CI**: web UI, tests and lints on Linux, Windows and macOS, the Tauri window, the
  companion, and the Docker image with a smoke test.
- **CLI**: `checkpoint`, `move-backups`, `conflicts`, `resolve`, `reminders`, `e2e`, `peers`,
  `peer-add`, `replicate`.

## Next

- **Hands-on Windows and macOS use**: CI runs every test on real Windows and macOS runners
  (including a real Windows-registry round trip) and opens the companion's windows there; a
  person has not yet used the tray, or real Epic and GOG Galaxy installs, on those systems.
- **Companion polish**: a tray popover placed at the icon (Wayland gives windows no
  position), keyboard shortcuts inside the panel, and an installer that sets up autostart
  (today: `packaging/linux/` has a `.desktop` file and a systemd user service).
- **Per-title saves for more emulators** (PCSX2 folder memory cards, DuckStation per-game cards).
