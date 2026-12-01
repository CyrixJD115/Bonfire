#!/usr/bin/env bash
# Runs rust-anything with a deterministic PID (own PID namespace), so the per-run temp
# work dir (/tmp/rust-anything-app-unit-<pid>-0) — which relative-path cases resolve
# against — is identical for record, diff and gate. See DECISIONS.md ADR-009.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
export PATH="$here/../.venv/bin:$PATH"
extra=()
if [ "${RA_PRIVATE_TMP:-0}" = 1 ]; then
  # Units whose functions write files at absolute paths (bfr) get an empty /tmp per run,
  # so global filesystem state cannot leak between record, diff and gate (ADR-011).
  extra=(--tmpfs /tmp --setenv TMPDIR /tmp)
fi
exec bwrap --unshare-pid --die-with-parent --dev-bind / / "${extra[@]}" rust-anything "$@"
