# Bonfire

**Never lose a save again.** Bonfire finds your game saves wherever they live, keeps
versioned, compressed backups, restores them in one click, and syncs them to your other
devices — including the games no launcher backs up for you.

> Why "Bonfire"? Dark Souls III on Steam has no Steam Cloud saves. A lost save file there is
> just gone. Bonfire is the checkpoint you can always return to: a replacement for Steam
> Cloud that works for every launcher, emulator and recomp — and for games with no cloud at all.

## What it covers

| Source | How saves are found |
| --- | --- |
| **Steam** (native, Flatpak, Snap, Windows) | every library folder; Proton prefixes (`compatdata/<appid>/pfx`); the Steam Cloud mirror (`userdata/<user>/<appid>/remote`); Ludusavi rules |
| **Heroic** (Epic, GOG, Amazon, sideloaded; native + Flatpak) | Heroic's game configs and store caches, cloud-save folders resolved inside each Wine prefix; Ludusavi rules |
| **Lutris, Bottles, Legendary, itch.io** | their databases/configs and Wine prefixes; Ludusavi rules |
| **Epic Games / GOG Galaxy on Windows** | launcher manifests / registry; Ludusavi rules |
| **Any Wine prefix** you add | the folders inside it, matched against the Ludusavi database |
| **Emulators** | RetroArch, Dolphin, PCSX2, RPCS3, PPSSPP, DuckStation, Ryujinx, Eden/Citron/Sudachi/Suyu/yuzu, Cemu, Azahar/Citra, Vita3K, ScummVM, shadPS4, Xenia (native, Flatpak, Windows) |
| **[RecompLauncher](https://github.com/elripalda/RecompLauncher)** | its `library.json`, the save templates it uses itself (`rlsave.json` spots), your own save folders, known recomp defaults |
| **Custom folders** | any path, with include/exclude globs |

Save locations for ~53,000 games come from the community
[Ludusavi manifest](https://github.com/mtkennerly/ludusavi-manifest), resolved with the full
rule set: `<base>`, `<root>`, `<game>`, `<storeUserId>`, OS/store conditions, globs, and
case-insensitive Windows paths inside Wine/Proton prefixes.

## Features

- **Automatic backups** when a game exits (Proton/Wine processes included), when save files
  change (debounced), or on a schedule — and never a duplicate when nothing changed.
- **One-click restore** to the original locations, to another folder, or only some files —
  with a safety backup of the current saves first. Backups from another device are mapped
  onto this device's save locations.
- **BFR2 archives**: self-describing (`file list, sizes and hashes readable without
  decompressing`), zstd / brotli / gzip, SHA-256 verified, atomic writes. Archives from the
  old Python Bonfire still open.
- **Retention** per game (keep last N, drop older than N days, pin forever), notes,
  deep verification, recompression of existing backups.
- **One platform, two roles**: every install backs up its own machine; any install can also be
  the **hub** your other devices sync to (pairing codes, device tokens, retrying uploads,
  fetch another device's backup to restore it here).
- **Desktop app** (Tauri) with a **system tray**: back up all, pause, start with the system,
  notifications; closing the window keeps it running. Or headless: `bonfire serve`, Docker.
- **Native companion** (`bonfire-desk`, iced): the tray with the summary and everyday actions,
  native windows for conflicts, new games and reminders, notifications with buttons; opens the
  dashboard in the Bonfire window or your browser. Runs the engine itself when nothing else does.
- **Web UI** (SvelteKit + Tailwind): overview, library with artwork (Steam CDN / SteamGridDB),
  per-game timeline, sources, devices, activity log, first-run wizard. Live over WebSocket.

### New in 0.4

- **Your devices in step**: "the Steam Deck has a newer save" vs. "you played on both" are told
  apart by save history, not clocks. Use theirs, keep yours, or keep both — never a silent
  overwrite. Optional: take newer saves automatically.
- **Checkpoints you name** ("before the Nameless King") — pinned forever; from the game page,
  the tray, or `bonfire checkpoint` bound to a key.
- **Reminders** and **new-game prompts**; **restore to my device** from the hub's web UI.
- **End-to-end encrypted uploads** and **hub-to-hub replication** (an off-site copy).
- **Windows registry saves** (inside Proton/Wine prefixes too), **one game per title** for
  RetroArch, Dolphin, PPSSPP, RPCS3, PCSX2 and DuckStation, RecompLauncher's catalog save templates.
- **Artwork picker**, **per-game schedules**, **moving the backup folder** with its backups.

### New in 0.3

- **Family hub**: one Bonfire for the whole household — separate accounts, libraries, devices
  and storage quotas, invite codes, and a setup wizard that explains client vs. server.
- **Smart while playing**: no more backup-every-minute while a game runs. One backup when you
  quit (plus optional checkpoints), byte-identical rewrites skipped, play time tracked.
- **Live diff**: see exactly which save files changed since the last backup, and compare any
  two backups.
- **SteamDB-style game pages**: Steam's own Auto-Cloud save rules as a save source, store
  facts, Deck status, ProtonDB rating, play time, "No Steam Cloud" warnings, size history.
- **Looks**: 7 themes, any accent colour, animated backgrounds, glass, Ctrl+K palette.
- **Self-care**: DB migrations, integrity checks, daily DB snapshots, archive re-verification,
  low-disk guard, push notifications (ntfy / Discord / Gotify / webhook).

## Quick start

```sh
# Desktop app (window + tray)
cd app/src-tauri && cargo tauri build            # or: cargo tauri dev

# Headless / server
cd ui && npm ci && npm run build && cd ..
cargo build --release -p bonfire
./target/release/bonfire                          # http://127.0.0.1:21465

# Hub on a NAS
docker compose up -d                              # setup code is printed in the log

# Native companion (tray, notifications, conflicts) — hosts the engine if nothing else runs
cargo build --release -p bonfire-desk && ./target/release/bonfire-desk --panel
# "Start Bonfire with the system" is a checkbox in its panel and tray menu
# keys in its windows: B back up all · P pause · S scan · C checkpoint · R devices · N new games · D dashboard · Esc
```

### CLI

```
bonfire serve [--bind 0.0.0.0] [--port N] [--hub]   web UI/API + automatic backups
bonfire scan [--refresh-manifest]                     find games and save locations
bonfire list [--all] [--json]                         games and their protection status
bonfire backup <game> | --all [--force]               back up (id, key or part of the title)
bonfire backups [game]                                list backups
bonfire restore <id> [--to DIR] [--no-safety]         restore
bonfire verify <id> | --all                           deep-verify
bonfire optimize                                      recompress existing backups
bonfire inspect <file.bfr> / extract <file.bfr> <dir> any archive, old ones included
bonfire pair <hub-url> <code> / unpair / sync         hub sync
bonfire token <name> / reset-password [user]          access
bonfire doctor                                        paths, launchers found, problems
bonfire checkpoint [game] [--note "..."]              named, pinned backup (default: the running game)
bonfire conflicts / resolve <game> mine|theirs|both   your other devices
bonfire reminders                                     saves that need attention
bonfire move-backups <dir>                            move every backup and use that folder
bonfire e2e [--off]                                   end-to-end encrypt uploads (passphrase)
bonfire peers / peer-add / replicate [peer]           hub-to-hub replication
```

On Hyprland, a checkpoint key: `bind = SUPER, F5, exec, bonfire checkpoint`.

`--home DIR` (or `BONFIRE_HOME`) keeps everything in one folder (portable mode).

## Security

On its own machine Bonfire works without a password. From anywhere else it needs a login
(admin account, argon2) or an API token; paired devices get device tokens that only reach the
hub endpoints. Mutating requests require an `x-bonfire` header (CSRF), loopback trust requires
a loopback `Host` (DNS rebinding) and no proxy headers, and a fresh server reachable from the
network can only be claimed with the setup code printed in its log.

## Layout

```
crates/bonfire-core     engine: scanners, Ludusavi resolver, archives, backup/restore, watcher, hub client
crates/bonfire-server   axum API, WebSocket, auth, hub endpoints, embedded UI
crates/bonfire          the `bonfire` binary (CLI + server)
crates/ported/*         gated Rust ports of the old Python core (see below)
app/src-tauri           desktop app with system tray
crates/bonfire-desk     native companion (iced): tray, notifications, conflicts, reminders
packaging/linux         autostart (.desktop) and systemd user service for the companion
ui/                     SvelteKit + Tailwind UI
reference/              the old Python modules + rust-anything port crates (proof of the port)
docs/                   architecture and roadmap
```

## How the Python code was ported

The core logic of the old Python client/server — the BFR2 archive format, Wine/Proton path
resolution, Steam library parsing, the Heroic scanner and SteamGridDB title matching — was
ported with [rust-anything](https://github.com/erkamyaman/rust-anything): each module's
behavior was recorded from the original Python (8,297 cases including Unicode, path and
archive edge cases) and the Rust port had to match every case and pass `rust-anything gate`.
See [`reference/rust/MAP.md`](reference/rust/MAP.md) and
[`reference/rust/DECISIONS.md`](reference/rust/DECISIONS.md). Everything else (API, database,
UI, desktop app) is a new design; see [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md).

## License

GPL-3.0-only.
