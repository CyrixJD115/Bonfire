//! Pure-Rust home of the gated `bfr` port (DECISIONS.md ADR-004/ADR-010).
//! `port.rs` (and `port/pinned.rs`) are byte-identical copies of
//! `reference/rust/bfr/src/`, the files `rust-anything gate` verifies;
//! refresh them with `scripts/sync-ports.sh`.

// The gated port mirrors the original's keyword-heavy signatures (its unit crate allows
// this lint at the crate root too).
#![expect(clippy::too_many_arguments, reason = "mirrors backup_format.py's signatures")]

#[rustfmt::skip]
pub mod port;
