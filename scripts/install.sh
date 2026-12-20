#!/usr/bin/env bash
# Install a published Linux build for the current user. Also works via curl | bash.
set -euo pipefail
install_bonfire() {
    local mode= launch=1 version=v0.5.0
    while (( $# )); do
        case "$1" in
            --manual|--service) mode="${1#--}" ;;
            --no-launch) launch=0 ;;
            --help) echo 'Usage: install.sh [--manual | --service] [--no-launch]'; return ;;
            *) echo "Unknown option $1" >&2; return 2 ;;
        esac
        shift
    done
    if [[ $(uname -s) != Linux || $(uname -m) != x86_64 ]]; then
        echo 'This package is for x86-64 Linux.' >&2
        return 1
    fi
    local bin="$HOME/.local/bin" cfg="${XDG_CONFIG_HOME:-$HOME/.config}" data="${XDG_DATA_HOME:-$HOME/.local/share}"
    local unit="$cfg/systemd/user/bonfire.service" auto="$cfg/autostart/Bonfire.desktop"
    if [[ -z $mode ]]; then
        printf '\nBonfire %s\n  1  Start manually. Open setup now and run Bonfire when needed.\n  2  Run the backup service and tray at sign-in.\n' "$version"
        local answer=
        printf 'Startup [1/2, default 1] '
        if ! { read -r answer </dev/tty; } 2>/dev/null; then
            echo 'No interactive terminal. Using manual startup.'
        fi
        case "$answer" in
            1|'') mode=manual ;;
            2) mode=service ;;
            *) echo 'Choose 1 or 2.' >&2; return 2 ;;
        esac
    fi
    if [[ $mode = service ]]; then
        if ! systemctl --user show-environment >/dev/null 2>&1; then
            echo 'Background mode needs a running systemd user session. Use --manual for a desktop-only install.' >&2
            return 1
        fi
        if [[ -e $unit ]] && ! grep -Fq '# Installed by Bonfire' "$unit"; then
            echo "Existing custom service at $unit. Back it up and remove it before installing the managed service." >&2
            return 1
        fi
    fi
    local archive=bonfire-linux-x86_64.tar.gz file
    local base="https://github.com/CyrixJD115/Bonfire/releases/download/$version"
    tmp=$(mktemp -d)
    trap 'rm -rf -- "$tmp"' EXIT
    for file in "$archive" "$archive.sha256"; do
        if [[ -n ${BONFIRE_PACKAGE_DIR:-} ]]; then
            cp -- "$BONFIRE_PACKAGE_DIR/$file" "$tmp/$file"
        else
            curl --proto '=https' --proto-redir '=https' -fLsS --retry 3 "$base/$file" -o "$tmp/$file"
        fi
    done
    (cd "$tmp" && sha256sum -c "$archive.sha256" && tar -xzf "$archive" --no-same-owner)
    local binary
    for binary in bonfire bonfire-desktop; do
        if ldd "$tmp/$binary" 2>&1 | grep 'not found'; then
            echo 'Install missing runtime libraries first. See the Linux prerequisites in the README.' >&2
            return 1
        fi
    done
    mkdir -p "$bin" "$data/applications" "$data/icons/hicolor/128x128/apps"
    for binary in bonfire bonfire-desktop; do
        install -m755 "$tmp/$binary" "$bin/.$binary.new"
        mv -f -- "$bin/.$binary.new" "$bin/$binary"
    done
    install -m644 "$tmp/bonfire-desktop.png" "$data/icons/hicolor/128x128/apps/bonfire-desktop.png"
    local entry="$data/applications/bonfire-desktop.desktop" args=
    if [[ $mode = service ]]; then
        mkdir -p "$cfg/systemd/user" "$cfg/autostart"
        { echo '# Installed by Bonfire'; sed 's|%h/.cargo/bin/|%h/.local/bin/|' "$tmp/bonfire.service"; } > "$unit"
        systemctl --user daemon-reload
        systemctl --user enable bonfire.service
        systemctl --user restart bonfire.service
        args=' --client'
    else
        if [[ -f $unit ]] && grep -Fq '# Installed by Bonfire' "$unit"; then
            systemctl --user disable --now bonfire.service
        fi
        if [[ -f $auto ]] && grep -Fq "$bin/bonfire-desktop" "$auto"; then
            rm -f -- "$auto"
        fi
    fi
    grep -v '^Exec=' "$tmp/bonfire-desktop.desktop" > "$entry"
    printf 'Exec="%s/bonfire-desktop"%s\n' "$bin" "$args" >> "$entry"
    if [[ $mode = service ]]; then
        sed '/^Exec=/s/$/ --minimized/' "$entry" > "$auto"
    fi
    echo "Installed Bonfire $version in $bin ($mode startup)."
    if (( launch )); then
        local log="${XDG_STATE_HOME:-$HOME/.local/state}/bonfire"
        mkdir -p "$log"
        nohup "$bin/bonfire-desktop" ${args:+"--client"} </dev/null >>"$log/desktop.log" 2>&1 &
        echo "Opening Bonfire. Startup log is in $log/desktop.log"
    fi
}
install_bonfire "$@"
