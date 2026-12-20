# Desktop, portable saves and services

## Install a release

The [one-command installers](../README.md#install-bonfire) install both the desktop and the CLI.
Linux uses `~/.local/bin` and adds an application launcher. Windows uses
`%LOCALAPPDATA%\Programs\Bonfire` and adds a Start menu shortcut. Neither requires administrator rights.
For an offline install, save the script, archive and its `.sha256` sidecar together, set
`BONFIRE_PACKAGE_DIR` to that directory and run the script. On Linux choose
`--manual` or `--service` and optionally `--no-launch` to skip opening the desktop.
On Windows use `-Mode Manual` or `-Mode Background` and optionally `-NoLaunch`.
Changing to manual mode disables the startup entry managed by the installer.
The Linux service runs independently of the tray. Use `systemctl --user status bonfire`
to inspect it and `journalctl --user -u bonfire` for logs.

The Linux and Windows desktop uses a [custom Tauri title bar](https://v2.tauri.app/develop/window-customization/).
Pass `--native-frame` when starting the app for the operating system title bar.
Game-start popups report detected protection, outstanding sync issues and the backup-on-exit policy.
You can disable them in Settings. Steam artwork is read from the local library cache when available.
Picking an image or uploading your own locks that slot against automatic refreshes.

### PCSX2 troubleshooting

Bonfire reads the [PCSX2 folder settings](https://github.com/PCSX2/pcsx2/blob/master/pcsx2/Pcsx2Config.cpp)
for memory cards, save states and individual card filenames. Add the portable emulator's **data folder**
under scanner settings if needed. Save inside the emulator, rescan and check the file count under
**Library**. Folder cards and named save states can appear under individual titles, while a raw
`.ps2` card can hold multiple games and is backed up together. Restoring the whole card affects
every game on it. An empty location creates no archive.

### Release builds

CI packages the tested Linux and Windows binaries along with the install scripts and checksums.
Set the workspace, desktop, UI and both install script versions together. To publish from `main`,
run the CI workflow with the **publish** input selected. The release job waits for the test,
desktop, packaging and Docker checks.

## Run Bonfire

Install a stable Rust toolchain, Node.js 24 and the Tauri 2 prerequisites for your OS.
The Linux build uses WebKitGTK 4.1, GTK 3 and Ayatana AppIndicator. Starting at the
repository root, build and open the notification panel with these commands.

```sh
npm ci --prefix ui
npm run build --prefix ui
cargo build --locked --manifest-path app/src-tauri/Cargo.toml
./app/src-tauri/target/debug/bonfire-desktop --panel
```

For packaged builds install the Tauri 2 CLI and run `cargo tauri build` in
`app/src-tauri`. The build hook compiles the same Svelte UI as the headless server.

On first launch complete setup in the dashboard. Use the flame icon's **Notifications**
menu item for recent events, unresolved sync issues, tracking choices and reminders.
On desktops that report left clicks, clicking the flame toggles the panel. On Linux
the shell or bar needs an indicator host. The panel also opens with `--panel`, and the bell
in the dashboard opens the same history. Marking events read leaves unresolved issues in
place. The server keeps a separate read position for each account.

- Use **Settings → Desktop notifications** to choose popups. The operating system may
  also require permission to display them.
- Closing the dashboard leaves the tray active. **Quit Bonfire desktop** stops an
  engine hosted by that desktop. A separately started service keeps running.
- **Start at sign-in** starts the tray with `--minimized`. Only use it from a stable
  installation path. For portable installs set `BONFIRE_HOME` in the login environment.
- If you used the previous tray app, quit it and disable any old desktop autostart
  entry or user unit before enabling the replacement. Keep the existing configuration
  and data directories. Bonfire upgrades the database when it opens it.

## Pair a Windows path with a Linux path

Connect both machines to the same hub under the same account. On **Sources** add the
local file or folder, expand **Pair paths across devices**, then enter the same source key
and pairing name on both machines. The display names can differ.

| Device | Source key | Pairing name | Local path |
| --- | --- | --- | --- |
| Windows PC | `my-rpg` | `profile` | `D:\Games\My RPG\Saves` |
| Linux handheld | `my-rpg` | `profile` | `/home/deck/Portable/MyRPG/data` |
| Windows PC | `my-rpg` | `states` | `D:\Games\My RPG\States` |
| Linux handheld | `my-rpg` | `states` | `/home/deck/Portable/MyRPG/states` |

Create the source once per device. Add the second path from its library page and click
**Pair path**. Pair a folder with a folder, or a single file with a single file. Folder
filters apply to the files inside a directory. Pairing names are unique within a game.
For detected games with matching game keys, use **Pair path** directly. If launchers use
different game keys, create one matching custom source on each machine instead.

Make a **new backup** after assigning names. Only new snapshots carry those names.
Inspect **Restore destinations** before confirming a restore. If a name is missing or
an older snapshot has ambiguous paths, add the matching location or export the snapshot
to a new folder. An export stops if a destination file already exists. Keep the safety
backup enabled when restoring in place. Bonfire replaces the selected files and leaves
unrelated files alone. Pairing maps locations and cannot convert incompatible save formats.

Under **Sources → Extra locations to scan**, add Steam libraries, Heroic configuration
folders, Epic manifest folders, itch.io app data or emulator installations. Use one
emulator per line, for example `retroarch=/mnt/handheld/RetroArch`. Scan again after
moving a library. Keep save locations separate from the Bonfire data and backup folders.

## Run the engine as a service

Service mode is optional. The desktop starts its own engine when no service is active.
With `--client` the tray waits for a service on startup and reconnects when it restarts.
Start the service first. Use the same account and data directory for both. On both
platforms build the CLI with `cargo build --locked --release -p bonfire` after building
the UI.

### Linux

The supplied systemd user unit uses the default per-user paths. Quit the desktop first,
then run these commands from the repository root.

```sh
install -Dm755 target/release/bonfire "$HOME/.cargo/bin/bonfire"
install -Dm644 packaging/linux/bonfire.service "$HOME/.config/systemd/user/bonfire.service"
systemctl --user daemon-reload
systemctl --user enable --now bonfire.service
systemctl --user status bonfire.service
bonfire-desktop --client --panel
```

If using a portable home, set the same absolute `BONFIRE_HOME` for the service with
`systemctl --user edit bonfire.service` and for the desktop. To return to desktop-only
mode, quit the tray, run `systemctl --user disable --now bonfire.service` and restart
the desktop without `--client`.

### Windows

The installer registers `bonfire.exe` with the Service Control Manager. Choose an existing
Bonfire home directory containing `config` and `data`, or create a new folder for a new
installation. A different home creates a separate library. Use the account that owns the
saves, grant it the **Log on as a service** right and ensure it has access to the local
paths. Quit the desktop before starting the service. From an elevated PowerShell, adapt
the paths below to the installation.

```powershell
.\packaging\windows\Install-BonfireService.ps1 -Executable 'C:\Bonfire\bonfire.exe' -DataRoot 'D:\BonfireHome' -Credential (Get-Credential)
Get-Service Bonfire
```

Start the tray in a normal interactive PowerShell.

```powershell
$env:BONFIRE_HOME = 'D:\BonfireHome'
& 'C:\Bonfire\bonfire-desktop.exe' --client --panel
```

Use `Stop-Service Bonfire` and `sc.exe delete Bonfire` from an elevated shell to
unregister the service. These commands leave the library in place.

### Connectivity

The native tray uses the local API and WebSocket. It expects the default trusted
loopback configuration. With `server.require_auth_local` enabled, sign in to the
dashboard for authenticated actions. Native status, actions and popups cannot use that
browser session. The dashboard remains available if your Linux desktop has no tray host.
