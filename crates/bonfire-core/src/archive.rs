//! Typed access to BFR2 archives, on top of the gated `bfr` port.
//!
//! The port keeps the original's Python-shaped API (JSON values, `Err("Class: msg")`); this
//! module turns that into Rust types and adds what the redesign needs around it: staging
//! several save roots (or single files) into one archive tree, and staging hardlinked files
//! as plain copies (ADR-012: the original drops LNKTYPE members on extract).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Error, Result};

/// One file inside an archive.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileInfo {
    pub path: String,
    pub size: i64,
    pub mtime: f64,
}

/// Archive metadata (BFR2 header + JSON).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchiveInfo {
    pub version: i64,
    pub created_at: String,
    pub algorithm: String,
    pub level: i64,
    pub original_size: i64,
    pub content_hash: String,
    pub file_count: i64,
    pub files: Vec<FileInfo>,
    pub source: Value,
    pub owner: Value,
    pub compressed_size: Option<i64>,
}

/// Result of verifying an archive.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerifyInfo {
    pub ok: bool,
    pub file_hash: String,
    pub payload_hash: String,
    pub content_hash: String,
    pub content_ok: Option<bool>,
    pub message: String,
}

/// One save root inside an archive: `name` is the top-level folder in the payload
/// (`"."` when the archive holds a single directory root at its top level).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Root {
    pub name: String,
    pub path: String,
    /// `dir` or `file`.
    pub kind: String,
}

fn port_err(e: String) -> Error {
    // `"bonfire_ref.bfr.backup_format.FormatError: msg"` -> `msg`.
    let msg = match e.split_once(": ") {
        Some((class, msg)) if !class.contains(' ') => msg.to_string(),
        _ => e,
    };
    Error::Archive(msg)
}

fn attrs(v: &Value) -> &Value {
    v.get("attrs").unwrap_or(v)
}

fn info_from(v: &Value) -> ArchiveInfo {
    let a = attrs(v);
    let s = |k: &str| a.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    let i = |k: &str| a.get(k).and_then(Value::as_i64).unwrap_or(0);
    let files: Vec<FileInfo> = a
        .get("files")
        .and_then(Value::as_array)
        .map(|fs| {
            fs.iter()
                .map(|f| {
                    let f = attrs(f);
                    FileInfo {
                        path: f.get("path").and_then(Value::as_str).unwrap_or_default().to_string(),
                        size: f.get("size").and_then(Value::as_i64).unwrap_or(0),
                        mtime: f.get("mtime").and_then(Value::as_f64).unwrap_or(0.0),
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    ArchiveInfo {
        version: i("version"),
        created_at: s("created_at"),
        algorithm: s("algorithm"),
        level: i("level"),
        // The BFR header counts tar padding. Show users the size of their actual saves.
        original_size: if files.is_empty() {
            i("original_size")
        } else {
            files.iter().fold(0i64, |n, f| n.saturating_add(f.size))
        },
        content_hash: s("content_hash"),
        file_count: i("file_count"),
        files,
        source: a.get("source").cloned().unwrap_or(Value::Null),
        owner: a.get("owner").cloned().unwrap_or(Value::Null),
        compressed_size: a.get("compressed_size").and_then(Value::as_i64),
    }
}

/// What to put in an archive.
pub struct BuildSpec<'a> {
    pub roots: &'a [PathBuf],
    pub output: &'a Path,
    pub algorithm: &'a str,
    pub level: i64,
    pub source: Value,
    pub owner: Value,
    pub include: &'a [String],
    pub exclude: &'a [String],
    /// Where to stage multi-root archives.
    pub staging: &'a Path,
}

/// Build an archive from one or more save roots. Returns the metadata and the root map
/// (also embedded in `source.roots`).
pub fn build(spec: BuildSpec<'_>) -> Result<(ArchiveInfo, Vec<Root>)> {
    if spec.roots.is_empty() {
        return Err(Error::invalid("no save locations to back up"));
    }
    let single_dir = spec.roots.len() == 1 && spec.roots[0].is_dir() && !has_hardlinks(&spec.roots[0]);
    let (roots, staged): (Vec<Root>, Option<tempfile::TempDir>) = if single_dir {
        (vec![Root { name: ".".into(), path: spec.roots[0].to_string_lossy().into_owned(), kind: "dir".into() }], None)
    } else {
        std::fs::create_dir_all(spec.staging)?;
        let dir = tempfile::Builder::new().prefix("stage-").tempdir_in(spec.staging)?;
        let mut roots = Vec::new();
        for (i, root) in spec.roots.iter().enumerate() {
            let name = format!("{i}");
            let kind = if root.is_file() { "file" } else { "dir" };
            stage(root, &dir.path().join(&name), spec.include, spec.exclude)?;
            roots.push(Root { name, path: root.to_string_lossy().into_owned(), kind: kind.into() });
        }
        (roots, Some(dir))
    };
    let mut source = spec.source;
    if let Value::Object(m) = &mut source {
        m.insert("roots".into(), serde_json::to_value(&roots)?);
    }
    let src_dir = staged.as_ref().map_or_else(|| spec.roots[0].clone(), |d| d.path().to_path_buf());
    // Multi-root archives have already been filtered, before copying into staging.
    let globs = |patterns: &[String]| if staged.is_some() { Vec::new() } else { patterns.to_vec() };
    let v = bfr::port::build_backup(
        src_dir,
        spec.output.to_path_buf(),
        Some(spec.algorithm.to_string()),
        Some(spec.level),
        Some(source),
        Some(spec.owner),
        Some(globs(spec.include)),
        Some(globs(spec.exclude)),
    )
    .map_err(port_err)?;
    drop(staged);
    Ok((info_from(&v), roots))
}

fn has_hardlinks(dir: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        walkdir::WalkDir::new(dir)
            .into_iter()
            .filter_map(Result::ok)
            .any(|e| e.file_type().is_file() && e.metadata().is_ok_and(|m| m.nlink() > 1))
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
        false
    }
}

/// Copy a root into the staging tree as regular files, keeping modification times.
fn stage(src: &Path, dst: &Path, include: &[String], exclude: &[String]) -> Result<()> {
    let copy = |from: &Path, to: &Path| -> Result<()> {
        if let Some(p) = to.parent() {
            std::fs::create_dir_all(p)?;
        }
        std::fs::copy(from, to)?;
        if let Ok(t) = from.metadata().and_then(|m| m.modified()) {
            crate::util::set_mtime(to, t);
        }
        Ok(())
    };
    if src.is_file() {
        let name = src.file_name().map_or_else(|| "file".into(), |n| n.to_os_string());
        return copy(src, &dst.join(name));
    }
    std::fs::create_dir_all(dst)?;
    let files = bfr::port::iter_backup_files(src.to_owned(), Some(include.to_vec()), Some(exclude.to_vec()))
        .map_err(port_err)?;
    for file in files {
        let rel = file.strip_prefix(src).map_err(|_| Error::invalid("File outside the source folder"))?;
        copy(&file, &dst.join(rel))?;
    }
    Ok(())
}

/// Read archive metadata (BFR2, or synthesized for legacy blobs).
pub fn read(path: &Path) -> Result<ArchiveInfo> {
    let v = bfr::port::list_backup_contents(path.to_path_buf()).map_err(port_err)?;
    Ok(info_from(&v))
}

/// The root map stored in an archive (`["."]` for archives without one).
pub fn roots(info: &ArchiveInfo) -> Vec<Root> {
    info.source
        .get("roots")
        .and_then(|r| serde_json::from_value::<Vec<Root>>(r.clone()).ok())
        .filter(|r| !r.is_empty())
        .unwrap_or_else(|| {
            let path = info.source.get("root_path").and_then(Value::as_str).unwrap_or_default();
            vec![Root { name: ".".into(), path: path.into(), kind: "dir".into() }]
        })
}

/// Extract (optionally a selection of member paths) into `out`.
pub fn extract(path: &Path, out: &Path, selected: Option<Vec<String>>) -> Result<Vec<String>> {
    let is_bfr2 = bfr::port::is_bfr2(path.to_path_buf()).unwrap_or(false);
    if is_bfr2 {
        bfr::port::extract_backup(path.to_path_buf(), out.to_path_buf(), selected).map_err(port_err)
    } else {
        bfr::port::extract_legacy(path.to_path_buf(), out.to_path_buf()).map_err(port_err)
    }
}

pub fn verify(path: &Path, expected_hash: Option<&str>, deep: bool) -> Result<VerifyInfo> {
    let v = bfr::port::verify_archive(path.to_path_buf(), expected_hash.map(str::to_string), deep).map_err(port_err)?;
    let a = attrs(&v);
    let s = |k: &str| a.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    Ok(VerifyInfo {
        ok: a.get("ok").and_then(Value::as_bool).unwrap_or(false),
        file_hash: s("file_hash"),
        payload_hash: s("payload_hash"),
        content_hash: s("content_hash"),
        content_ok: a.get("content_ok").and_then(Value::as_bool),
        message: s("message"),
    })
}

/// SHA-256 of a whole file (what backup rows store as `file_hash`).
pub fn file_hash(path: &Path) -> Result<String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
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

/// Recompress an archive into `output` (payload kept byte-for-byte).
pub fn recompress(path: &Path, output: &Path, algorithm: &str, level: i64) -> Result<ArchiveInfo> {
    let v = bfr::port::recompress_archive(
        path.to_path_buf(),
        output.to_path_buf(),
        algorithm.to_string(),
        Some(level),
        Some(json!({})),
        Some(json!({})),
    )
    .map_err(port_err)?;
    Ok(info_from(&v))
}

pub fn supported_algorithms() -> Vec<String> {
    bfr::port::supported_algorithms().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multi_root_roundtrip() {
        let t = tempfile::tempdir().unwrap();
        let a = t.path().join("a");
        let b = t.path().join("b.sav");
        std::fs::create_dir_all(a.join("sub")).unwrap();
        std::fs::write(a.join("sub/x.sav"), b"x").unwrap();
        std::fs::write(&b, b"bee").unwrap();
        let out = t.path().join("o.bfr");
        let (info, roots) = build(BuildSpec {
            roots: &[a.clone(), b.clone()],
            output: &out,
            algorithm: "zstd",
            level: 3,
            source: json!({"kind": "game"}),
            owner: json!({}),
            include: &[],
            exclude: &[],
            staging: &t.path().join("stage"),
        })
        .unwrap();
        assert_eq!(info.file_count, 2);
        assert_eq!(roots.len(), 2);
        let read_back = read(&out).unwrap();
        assert_eq!(self::roots(&read_back), roots);
        let x = t.path().join("x");
        let files = extract(&out, &x, None).unwrap();
        assert_eq!(files, vec!["0/sub/x.sav".to_string(), "1/b.sav".to_string()]);
        assert!(verify(&out, None, true).unwrap().ok);
    }

    #[test]
    fn ported_copies_match_gated_sources() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for unit in ["sgdb-match", "pathres", "steam", "heroic", "bfr"] {
            let gated = root.join(format!("reference/rust/{unit}/src/port.rs"));
            let copy = root.join(format!("crates/ported/{unit}/src/port.rs"));
            if gated.exists() {
                assert_eq!(
                    std::fs::read(&gated).unwrap(),
                    std::fs::read(&copy).unwrap(),
                    "{unit}: run scripts/sync-ports.sh"
                );
            }
        }
    }
}
