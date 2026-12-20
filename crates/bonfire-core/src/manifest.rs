//! Per-file manifests of save folders: what a backup holds, file by file, with SHA-256
//! content hashes. They make three things possible:
//!
//! - **Dedupe**: a game that rewrote its saves with identical bytes (new mtimes only) is not
//!   backed up again — the fingerprint (size + mtime) changes, the data hash does not.
//! - **Live diff**: what changed on disk since the last backup, file by file.
//! - **Compare**: what changed between two backups.

use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::UNIX_EPOCH;

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::Result;
pub use crate::store::FileRecord;

/// `path -> (size, mtime, sha256)`: files are re-hashed only when size or mtime changed.
pub type HashCache = Mutex<HashMap<PathBuf, (i64, f64, String)>>;

fn sha256_file(path: &Path) -> Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex::encode(h.finalize()))
}

/// Every file a backup of these roots would hold (same include/exclude rules as the archive),
/// keyed by its full path with forward slashes.
pub fn collect(
    roots: &[PathBuf],
    include: &[String],
    exclude: &[String],
    cache: &HashCache,
) -> Result<Vec<FileRecord>> {
    let mut out = Vec::new();
    for root in roots {
        let files: Vec<PathBuf> = if root.is_file() {
            vec![root.clone()]
        } else if root.is_dir() {
            bfr::port::iter_backup_files(root.clone(), Some(include.to_vec()), Some(exclude.to_vec()))
                .map_err(crate::Error::Archive)?
        } else {
            continue;
        };
        for f in files {
            let meta = std::fs::metadata(&f)?;
            if !meta.is_file() {
                continue;
            }
            let size = meta.len() as i64;
            let mtime =
                meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0.0, |d| d.as_secs_f64());
            let cached = cache
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get(&f)
                .filter(|(s, m, _)| *s == size && *m == mtime)
                .map(|(_, _, h)| h.clone());
            let sha256 = match cached {
                Some(h) => h,
                None => {
                    let h = sha256_file(&f)?;
                    cache
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .insert(f.clone(), (size, mtime, h.clone()));
                    h
                }
            };
            out.push(FileRecord { path: f.to_string_lossy().replace('\\', "/"), size, mtime, sha256 });
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out.dedup_by(|a, b| a.path == b.path);
    Ok(out)
}

/// One hash for the whole save set: equal hashes = byte-identical saves.
pub fn data_hash(files: &[FileRecord]) -> String {
    let mut h = Sha256::new();
    for f in files {
        h.update(f.path.as_bytes());
        h.update([0]);
        h.update(f.sha256.as_bytes());
        h.update(*b"\n");
    }
    hex::encode(h.finalize())
}

/// The saves' identity independent of where they live on a device: each file's path
/// relative to its save folder, and its content. Two devices with the same saves (in
/// `/home/you/...` and `/home/deck/...`) get the same hash.
pub fn sync_hash(files: &[FileRecord], roots: &[PathBuf]) -> String {
    sync_hash_paired(files, roots, &crate::pairing::Pairs::new())
}

pub fn sync_hash_paired(files: &[FileRecord], roots: &[PathBuf], pairs: &crate::pairing::Pairs) -> String {
    let mut roots: Vec<_> = roots
        .iter()
        .map(|r| {
            let p = r.to_string_lossy();
            (p.replace('\\', "/"), pairs.get(p.as_ref()))
        })
        .collect();
    roots.sort_by_key(|(r, _)| std::cmp::Reverse(r.len()));
    let mut rel: Vec<(String, &str)> = files
        .iter()
        .map(|f| {
            let r = roots
                .iter()
                .find_map(|(root, pair)| {
                    if f.path == *root {
                        return Some(pair.map_or_else(
                            || f.path.rsplit('/').next().unwrap_or_default().to_string(),
                            |name| format!("\0{name}\0"),
                        ));
                    }
                    let rest = f.path.strip_prefix(root.trim_end_matches('/'))?.strip_prefix('/')?;
                    Some(pair.map_or_else(|| rest.to_string(), |name| format!("\0{name}\0{rest}")))
                })
                .unwrap_or_else(|| f.path.clone());
            (r, f.sha256.as_str())
        })
        .collect();
    rel.sort();
    let mut h = Sha256::new();
    for (p, sha) in rel {
        h.update(p.as_bytes());
        h.update([0]);
        h.update(sha.as_bytes());
        h.update(*b"\n");
    }
    hex::encode(h.finalize())
}

/// How one file differs.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct FileChange {
    pub path: String,
    /// `added`, `removed` or `modified`.
    pub change: String,
    pub old_size: Option<i64>,
    pub new_size: Option<i64>,
    pub old_mtime: Option<f64>,
    pub new_mtime: Option<f64>,
}

/// The difference between two manifests.
#[derive(Debug, Clone, Serialize, Default)]
pub struct Diff {
    pub changes: Vec<FileChange>,
    pub added: usize,
    pub removed: usize,
    pub modified: usize,
    pub unchanged: usize,
    /// Files whose modification time changed but whose bytes did not.
    pub touched: usize,
    pub old_bytes: i64,
    pub new_bytes: i64,
}

impl Diff {
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }
}

/// Compare two manifests. Content hashes decide when both sides have them; otherwise size
/// and modification time do (backups made before manifests existed).
pub fn diff(old: &[FileRecord], new: &[FileRecord]) -> Diff {
    let o: BTreeMap<&str, &FileRecord> = old.iter().map(|f| (f.path.as_str(), f)).collect();
    let n: BTreeMap<&str, &FileRecord> = new.iter().map(|f| (f.path.as_str(), f)).collect();
    let mut d = Diff {
        old_bytes: old.iter().map(|f| f.size).sum(),
        new_bytes: new.iter().map(|f| f.size).sum(),
        ..Diff::default()
    };
    let mut keys: Vec<&str> = o.keys().chain(n.keys()).copied().collect();
    keys.sort_unstable();
    keys.dedup();
    for k in keys {
        let change = |c: &str, a: Option<&&FileRecord>, b: Option<&&FileRecord>| FileChange {
            path: k.to_string(),
            change: c.into(),
            old_size: a.map(|f| f.size),
            new_size: b.map(|f| f.size),
            old_mtime: a.map(|f| f.mtime),
            new_mtime: b.map(|f| f.mtime),
        };
        match (o.get(k), n.get(k)) {
            (None, Some(b)) => {
                d.added += 1;
                d.changes.push(change("added", None, Some(b)));
            }
            (Some(a), None) => {
                d.removed += 1;
                d.changes.push(change("removed", Some(a), None));
            }
            (Some(a), Some(b)) => {
                let same_bytes = if !a.sha256.is_empty() && !b.sha256.is_empty() {
                    a.sha256 == b.sha256
                } else {
                    a.size == b.size && (a.mtime - b.mtime).abs() < 1.0
                };
                if same_bytes {
                    d.unchanged += 1;
                    if (a.mtime - b.mtime).abs() >= 1.0 {
                        d.touched += 1;
                    }
                } else {
                    d.modified += 1;
                    d.changes.push(change("modified", Some(a), Some(b)));
                }
            }
            (None, None) => {}
        }
    }
    d
}

/// The manifest of an archive made before per-file hashes were recorded, from its member
/// list (no content hashes), with member paths mapped back to the original locations.
pub fn from_archive(info: &crate::archive::ArchiveInfo) -> Vec<FileRecord> {
    let roots = crate::archive::roots(info);
    let mut out: Vec<FileRecord> = info
        .files
        .iter()
        .map(|f| {
            let member = f.path.trim_start_matches("./");
            let full = roots
                .iter()
                .find_map(|r| {
                    if r.name == "." {
                        return Some(format!("{}/{member}", r.path.trim_end_matches('/')));
                    }
                    let rest = member.strip_prefix(&format!("{}/", r.name))?;
                    Some(if r.kind == "file" {
                        r.path.clone()
                    } else {
                        format!("{}/{rest}", r.path.trim_end_matches('/'))
                    })
                })
                .unwrap_or_else(|| member.to_string());
            FileRecord { path: full.replace('\\', "/"), size: f.size, mtime: f.mtime, sha256: String::new() }
        })
        .collect();
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(path: &str, size: i64, mtime: f64, sha: &str) -> FileRecord {
        FileRecord { path: path.into(), size, mtime, sha256: sha.into() }
    }

    #[test]
    fn diff_by_content() {
        let old = vec![rec("/s/a", 1, 1.0, "x"), rec("/s/b", 2, 1.0, "y"), rec("/s/c", 3, 1.0, "z")];
        let new = vec![rec("/s/a", 1, 9.0, "x"), rec("/s/b", 2, 9.0, "q"), rec("/s/d", 4, 9.0, "w")];
        let d = diff(&old, &new);
        assert_eq!((d.added, d.removed, d.modified, d.unchanged, d.touched), (1, 1, 1, 1, 1));
        assert_eq!(d.changes.iter().map(|c| c.change.as_str()).collect::<Vec<_>>(), ["modified", "removed", "added"]);
    }

    #[test]
    fn identical_bytes_same_hash() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join("save.sl2"), b"souls").unwrap();
        let cache = HashCache::default();
        let a = collect(&[t.path().to_path_buf()], &[], &[], &cache).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(t.path().join("save.sl2"), b"souls").unwrap();
        let b = collect(&[t.path().to_path_buf()], &[], &[], &cache).unwrap();
        assert_eq!(data_hash(&a), data_hash(&b));
        std::fs::write(t.path().join("save.sl2"), b"hollow").unwrap();
        let c = collect(&[t.path().to_path_buf()], &[], &[], &cache).unwrap();
        assert_ne!(data_hash(&a), data_hash(&c));
    }

    #[test]
    fn sync_hash_ignores_where_saves_live() {
        let a =
            vec![rec("/home/you/.saves/x/slot1.sav", 1, 1.0, "h1"), rec("/home/you/reg/registry.reg", 1, 1.0, "h2")];
        let b =
            vec![rec("/home/deck/.saves/x/slot1.sav", 1, 5.0, "h1"), rec("/home/deck/reg/registry.reg", 1, 5.0, "h2")];
        let ra = [PathBuf::from("/home/you/.saves/x"), PathBuf::from("/home/you/reg/registry.reg")];
        let rb = [PathBuf::from("/home/deck/.saves/x"), PathBuf::from("/home/deck/reg/registry.reg")];
        assert_eq!(sync_hash(&a, &ra), sync_hash(&b, &rb));
        assert_ne!(data_hash(&a), data_hash(&b));
        let c = vec![rec("/home/deck/.saves/x/slot1.sav", 1, 5.0, "h9"), b[1].clone()];
        assert_ne!(sync_hash(&a, &ra), sync_hash(&c, &rb));
    }
}
