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

## Next

- **Per-user hub restore**: members restore by fetching to their own device (works); a
  "restore to my device" push from the web UI would need the device to poll.
- **Artwork picker**: choose among SteamGridDB candidates (the old server had one).
- **Hub ↔ hub replication** (the old server's peers), and end-to-end encryption of uploads.
- **Per-source schedules** (startup / every N minutes) in addition to the global interval.
- **Move existing backups** when the backup folder changes.
- **Windows registry saves** (Ludusavi `registry` rules) — only file-based saves today.
- **Per-game emulator saves** (split RetroArch/Dolphin saves by title).
- **RecompLauncher**: read the catalog's save templates when the launcher publishes them.
- Verify on Windows and macOS (built and tested on Linux; Windows code paths for the
  registry, Epic and GOG Galaxy are untested), and run the Docker image in CI.
