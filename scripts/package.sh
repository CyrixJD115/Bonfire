#!/usr/bin/env bash
# Use a CLI and desktop built against the same ui/build and revision.
set -euo pipefail
out="${1:-dist}"
mkdir -p "$out"
stage=$(mktemp -d)
trap 'rm -rf -- "$stage"' EXIT
case "${RUNNER_OS:-Linux}" in
    Linux)
        name=bonfire-linux-x86_64.tar.gz
        install -m755 target/release/bonfire app/src-tauri/target/release/bonfire-desktop "$stage/"
        cp packaging/linux/{bonfire.service,bonfire-desktop.desktop} "$stage/"
        cp app/src-tauri/icons/128x128.png "$stage/bonfire-desktop.png"
        tar -czf "$out/$name" -C "$stage" .
        cp scripts/install.sh "$out/"
        ;;
    Windows)
        name=bonfire-windows-x86_64.zip
        cp target/release/bonfire.exe app/src-tauri/target/release/bonfire-desktop.exe packaging/windows/Install-BonfireService.ps1 "$stage/"
        # Native Windows 7-Zip cannot resolve Git Bash's /tmp/.../* path.
        # Give it literal names from the staging directory and test the finished ZIP.
        (cd "$stage" && 7z a -tzip "$name" bonfire.exe bonfire-desktop.exe Install-BonfireService.ps1 && 7z t "$name")
        mv -f "$stage/$name" "$out/$name"
        cp scripts/install.ps1 "$out/"
        ;;
    *) echo 'Unsupported release platform' >&2; exit 1 ;;
esac
(cd "$out" && sha256sum "$name" > "$name.sha256")
