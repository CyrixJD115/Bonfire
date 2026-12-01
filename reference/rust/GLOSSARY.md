# Glossary

| Term (old_py) | Meaning | Rust name |
| --- | --- | --- |
| BFR2 | Self-describing backup container: 16-byte header, metadata JSON, compressed tar payload | `bonfire_core::bfr` |
| registry key | Stable identity of a backup source: `steam:<appid>`, `heroic:<app_name>`, `custom:<slug>`, `name:<slug>` | `SourceKey` |
| generation | Monotonic per (source, machine) backup counter | `Backup::generation` |
| content hash | SHA-256 of the uncompressed tar payload (dedupe/deep verify) | `BackupMetadata::content_hash` |
| file hash | SHA-256 of the whole `.bfr` file (transport integrity) | `VerifyResult::file_hash` |
| Wine user | Profile dir under `drive_c/users/` (`steamuser` for Proton) | `pathres::detect_wine_user` |
| Wine prefix | A Windows-compat root (`pfx/` for Proton) | `wine_prefix` |
| Ludusavi manifest | Community YAML of save locations per game | `bonfire_core::ludusavi` |
| SGDB | SteamGridDB, game artwork provider | `bonfire_core::sgdb` |
| machine / device | One install that runs the agent | `Device` |
| hub | An install that stores backups for other devices (old "server") | role `hub` |
| peer | Another hub backups replicate with | `Peer` |
| custom source | User-defined folder to back up (emulator saves etc.) | `SourceKind::Custom` |
