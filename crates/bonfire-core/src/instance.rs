//! One engine per install (ADR-018).
//!
//! The Tauri desktop and `bonfire serve` can both host
//! the engine. Whichever starts first holds `bonfire.lock` (an OS file lock, released when
//! the process ends, even on a crash) and writes `runtime.json` with its URL; the others then
//! act as clients of that one instead of opening the same database a second time.

use std::fs::File;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::Result;
use crate::paths::Paths;

/// What the running host published about itself.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Runtime {
    /// `http://127.0.0.1:21465`
    pub url: String,
    pub pid: u32,
    /// `desktop` (Tauri) or `serve`.
    pub host: String,
    pub version: String,
    pub started_at: String,
}

/// Held for as long as this process hosts the engine.
pub struct Guard {
    _file: File,
    runtime: PathBuf,
}

impl Drop for Guard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.runtime);
    }
}

fn lock_file(paths: &Paths) -> PathBuf {
    paths.data_dir.join("bonfire.lock")
}

fn runtime_file(paths: &Paths) -> PathBuf {
    paths.data_dir.join("runtime.json")
}

/// Become the host of this install's engine. `None`: another process already is.
pub fn acquire(paths: &Paths) -> Result<Option<Guard>> {
    std::fs::create_dir_all(&paths.data_dir)?;
    let file = File::options().create(true).truncate(false).write(true).open(lock_file(paths))?;
    match file.try_lock() {
        Ok(()) => {
            let runtime = runtime_file(paths);
            // Discard an address left by a crash before clients see our startup lock.
            if let Err(e) = std::fs::remove_file(&runtime)
                && e.kind() != std::io::ErrorKind::NotFound
            {
                return Err(e.into());
            }
            Ok(Some(Guard { _file: file, runtime }))
        }
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(e)) => Err(e.into()),
    }
}

impl Guard {
    /// Publish where this host serves the API.
    pub fn publish(&self, url: &str, host: &str) -> Result<()> {
        let rt = Runtime {
            url: url.to_string(),
            pid: std::process::id(),
            host: host.to_string(),
            version: crate::VERSION.to_string(),
            started_at: crate::util::now_iso(),
        };
        let tmp = self.runtime.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(&rt)?)?;
        std::fs::rename(tmp, &self.runtime)?;
        Ok(())
    }
}

/// The running host, if any process holds the lock and has published its URL.
pub fn running(paths: &Paths) -> Option<Runtime> {
    let file = File::options().read(true).write(true).open(lock_file(paths)).ok()?;
    match file.try_lock() {
        // Nobody holds it: nothing is running (a stale runtime.json is ignored).
        Ok(()) => {
            let _ = file.unlock();
            None
        }
        Err(std::fs::TryLockError::WouldBlock) => {
            serde_json::from_slice(&std::fs::read(runtime_file(paths)).ok()?).ok()
        }
        Err(std::fs::TryLockError::Error(_)) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_host_at_a_time() {
        let t = tempfile::tempdir().unwrap();
        let paths = Paths::rooted(t.path());
        assert!(running(&paths).is_none());
        let g = acquire(&paths).unwrap().expect("first host");
        g.publish("http://127.0.0.1:1", "serve").unwrap();
        assert!(acquire(&paths).unwrap().is_none());
        assert_eq!(running(&paths).map(|r| r.url), Some("http://127.0.0.1:1".into()));
        let old = std::fs::read(runtime_file(&paths)).unwrap();
        drop(g);
        std::fs::write(runtime_file(&paths), old).unwrap();
        assert!(running(&paths).is_none());
        let _next = acquire(&paths).unwrap().unwrap();
        assert!(running(&paths).is_none());
    }
}
