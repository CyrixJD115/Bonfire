#!/usr/bin/env bash
# Release builds: the `bonfire` CLI/server and the desktop app bundles.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
(cd "$root/ui" && npm ci && npm run build)
cargo build --release --manifest-path "$root/Cargo.toml" -p bonfire
(cd "$root/app/src-tauri" && NO_STRIP=true cargo tauri build)  # NO_STRIP: linuxdeploy's strip fails on Arch
echo "CLI/server: $root/target/release/bonfire"
echo "Desktop bundles: $root/app/src-tauri/target/release/bundle/"
