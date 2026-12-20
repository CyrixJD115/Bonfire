//! Bonfire core: discovers game saves across launchers and emulators, archives them into
//! BFR2 backups, restores them, watches for changes and syncs with a Bonfire hub.
//!
//! The format, path-resolution, Steam/Heroic parsing and title-matching logic come from the
//! gated rust-anything ports in `crates/ported/*` (see `reference/rust/DECISIONS.md`);
//! everything here is the redesigned engine built on top of them.

pub mod archive;
pub mod art;
pub mod config;
pub mod crypto;
pub mod engine;
pub mod error;
pub mod events;
pub mod hub;
pub mod instance;
pub mod ludusavi;
pub mod manifest;
pub mod metadata;
pub mod model;
pub mod notify;
pub mod pairing;
pub mod paths;
pub mod registry;
pub mod replicate;
pub mod scan;
pub mod steamdb;
pub mod store;
pub mod store_v3;
pub mod sync;
pub mod tasks;
pub mod util;
pub mod watch;

pub use config::Config;
pub use engine::Bonfire;
pub use error::{Error, Result};
pub use model::*;
pub use paths::Paths;

/// The Bonfire version (workspace version).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
