# Handoff

State (2026-12-01): every unit of the plan is ported and gated; the app built on them is in
`Bonfire_src/crates`, `ui/` and `app/`. No unit is claimed or in progress.

- Map and claims: [MAP.md](MAP.md). Measured state: [PORT_MAP.md](PORT_MAP.md).
- Decisions that matter when touching a port: ADR-001 (hybrid), ADR-009/011 (recording
  hygiene: always run through `rust/ra.sh`; bfr with `RA_PRIVATE_TMP=1`), ADR-010 (app copies:
  run `scripts/sync-ports.sh` after changing a `port.rs`, then `cargo test -p bonfire-core`),
  ADR-012 (known defects stay in the ports and are fixed in `bonfire-core`).
- Re-gate everything:
  ```sh
  cd reference/rust
  for u in sgdb-match pathres steam heroic; do (cd $u && ../ra.sh gate .); done
  (cd bfr && RA_PRIVATE_TMP=1 ../ra.sh gate .)
  ```
- Fixture trees are absolute-path recordings: rebuild with `fixtures/make_fixtures.py` only
  together with a new `record` (bfr: run it with the reference venv's python).
- Skill to load for further port work: `rust-anything` (whole-app.md).
- Not part of the port (redesigned): see `docs/ROADMAP.md` for what is left.
