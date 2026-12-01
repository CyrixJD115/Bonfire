//! Pure-Rust home of the gated `sgdb_match` port (DECISIONS.md ADR-004/ADR-010).
//! `port.rs` is a byte-identical copy of `reference/rust/sgdb-match/src/port.rs`, the file
//! `rust-anything gate` verifies; refresh it with `scripts/sync-ports.sh`.

#[rustfmt::skip]
pub mod port;
