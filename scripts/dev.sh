#!/usr/bin/env bash
# Development: the API (cargo run) plus the Vite dev server with hot reload.
#   ./scripts/dev.sh            -> http://localhost:17755 (UI, proxies /api to :21465)
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
export BONFIRE_HOME="${BONFIRE_HOME:-$root/.dev-home}"
(cd "$root/ui" && [ -d node_modules ] || npm ci)
cargo run --manifest-path "$root/Cargo.toml" -p bonfire -- serve --port 21465 &
api=$!
trap 'kill $api 2>/dev/null' EXIT
cd "$root/ui" && npm run dev
