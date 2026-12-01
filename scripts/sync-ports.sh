#!/usr/bin/env bash
# Copies each gated unit port (reference/rust/<unit>/src/port.rs, the source of truth
# checked by `rust-anything gate`) into its pure app crate crates/ported/<unit>/src/port.rs.
# `cargo test -p bonfire-ported-check` fails when a copy drifts. See DECISIONS.md ADR-010.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
for unit in sgdb-match pathres steam heroic bfr; do
  src="$root/reference/rust/$unit/src/port.rs"
  dst="$root/crates/ported/$unit/src/port.rs"
  [ -f "$src" ] || continue
  mkdir -p "$(dirname "$dst")"
  cp "$src" "$dst"
  if [ -d "$root/reference/rust/$unit/src/port" ]; then
    rm -rf "$root/crates/ported/$unit/src/port"
    cp -r "$root/reference/rust/$unit/src/port" "$root/crates/ported/$unit/src/port"
  fi
  echo "synced $unit"
done
