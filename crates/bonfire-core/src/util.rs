//! Small helpers: time stamps, slugs, sizes, directory statistics.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

/// Now, as RFC 3339 UTC (`2026-12-01T07:13:18Z`).
pub fn now_iso() -> String {
    iso(OffsetDateTime::now_utc())
}

pub fn iso(t: OffsetDateTime) -> String {
    t.replace_nanosecond(0).unwrap_or(t).format(&Rfc3339).unwrap_or_default()
}

pub fn iso_from_system(t: SystemTime) -> String {
    iso(OffsetDateTime::from(t))
}

pub fn parse_iso(s: &str) -> Option<OffsetDateTime> {
    OffsetDateTime::parse(s, &Rfc3339).ok()
}

/// A compact, filesystem-safe timestamp for archive names (`20261201-071318`).
pub fn stamp() -> String {
    let t = OffsetDateTime::now_utc();
    format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}-{:03}",
        t.year(),
        u8::from(t.month()),
        t.day(),
        t.hour(),
        t.minute(),
        t.second(),
        t.millisecond()
    )
}

/// `Dark Souls III` -> `dark-souls-iii`.
pub fn slug(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut dash = false;
    for c in s.chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            out.push(c);
            dash = false;
        } else if !dash && !out.is_empty() {
            out.push('-');
            dash = true;
        }
    }
    let out = out.trim_end_matches('-').to_string();
    if out.is_empty() { "game".into() } else { out.chars().take(60).collect() }
}

/// Lowercase alphanumerics only: the key titles are matched on across launchers.
pub fn title_key(s: &str) -> String {
    s.chars().flat_map(char::to_lowercase).filter(|c| c.is_alphanumeric()).collect()
}

pub fn hostname() -> String {
    sysinfo::System::host_name().ok().filter(|h| !h.is_empty()).unwrap_or_else(|| "this-device".into())
}

pub fn os_name() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "mac"
    } else {
        "linux"
    }
}

/// `~/x` -> `/home/me/x`.
pub fn expand_tilde(p: &Path) -> PathBuf {
    match p.to_str() {
        Some("~") => crate::paths::home(),
        Some(s) if s.starts_with("~/") || s.starts_with("~\\") => crate::paths::home().join(&s[2..]),
        _ => p.to_path_buf(),
    }
}

/// Files, bytes and newest mtime under a path (a file counts as itself). Symlinks are not
/// followed, like the archiver.
#[derive(Debug, Clone, Copy, Default)]
pub struct DirStats {
    pub files: u64,
    pub bytes: u64,
    pub newest: Option<SystemTime>,
}

pub fn dir_stats(path: &Path) -> DirStats {
    filtered_stats(path, &[], &[])
}

/// Use the same file selection as the archive writer for shared emulator directories.
pub fn filtered_stats(path: &Path, include: &[String], exclude: &[String]) -> DirStats {
    let mut s = DirStats::default();
    let mut add = |m: &std::fs::Metadata| {
        s.files += 1;
        s.bytes += m.len();
        if let Ok(t) = m.modified() {
            s.newest = Some(s.newest.map_or(t, |n| n.max(t)));
        }
    };
    if path.is_file() {
        if let Ok(m) = path.metadata() {
            add(&m);
        }
        return s;
    }
    if !include.is_empty() || !exclude.is_empty() {
        let files = bfr::port::iter_backup_files(path.to_owned(), Some(include.to_vec()), Some(exclude.to_vec()))
            .unwrap_or_default();
        for file in files {
            if let Ok(meta) = file.metadata() {
                add(&meta);
            }
        }
        return s;
    }
    for entry in walkdir::WalkDir::new(path).follow_links(false).into_iter().filter_map(Result::ok) {
        if entry.file_type().is_file()
            && let Ok(m) = entry.metadata()
        {
            add(&m);
        }
    }
    s
}

/// A cheap change fingerprint: relative path, size and mtime (ns) of every file, hashed.
/// [`fingerprint`] over only the files a backup with these include/exclude globs would hold
/// (per-title emulator saves share one folder). Without globs it is `fingerprint` itself.
/// Tests: do two paths name the same existing file or folder? Temp folders differ in
/// spelling across systems (`/var` is `/private/var` on macOS) and macOS and Windows file
/// systems ignore case, so the text of a found path need not match the one created.
#[cfg(test)]
pub fn same_path(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y || x.to_string_lossy().to_lowercase() == y.to_string_lossy().to_lowercase(),
        _ => false,
    }
}

pub fn fingerprint_filtered(roots: &[PathBuf], include: &[String], exclude: &[String]) -> String {
    if include.is_empty() && exclude.is_empty() {
        return fingerprint(roots);
    }
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    for (i, root) in roots.iter().enumerate() {
        h.update(format!("#{i}\n").as_bytes());
        let mut entries: Vec<(String, u64, u128)> = Vec::new();
        if root.is_file() {
            if let Ok(m) = root.metadata() {
                entries.push((String::new(), m.len(), mtime_ns(&m)));
            }
        } else if root.is_dir() {
            let files = bfr::port::iter_backup_files(root.clone(), Some(include.to_vec()), Some(exclude.to_vec()))
                .unwrap_or_default();
            for f in files {
                if let Ok(m) = f.metadata() {
                    let rel = f.strip_prefix(root).unwrap_or(&f).to_string_lossy().replace('\\', "/");
                    entries.push((rel, m.len(), mtime_ns(&m)));
                }
            }
        }
        entries.sort();
        for (rel, size, mtime) in entries {
            h.update(format!("{rel}\0{size}\0{mtime}\n").as_bytes());
        }
    }
    hex::encode(h.finalize())
}

pub fn fingerprint(roots: &[PathBuf]) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    for (i, root) in roots.iter().enumerate() {
        h.update(format!("#{i}\n").as_bytes());
        let mut entries: Vec<(String, u64, u128)> = Vec::new();
        if root.is_file() {
            if let Ok(m) = root.metadata() {
                entries.push((String::new(), m.len(), mtime_ns(&m)));
            }
        } else {
            for e in walkdir::WalkDir::new(root).follow_links(false).into_iter().filter_map(Result::ok) {
                if e.file_type().is_file()
                    && let Ok(m) = e.metadata()
                {
                    let rel = e.path().strip_prefix(root).unwrap_or(e.path()).to_string_lossy().replace('\\', "/");
                    entries.push((rel, m.len(), mtime_ns(&m)));
                }
            }
        }
        entries.sort();
        for (rel, size, mtime) in entries {
            h.update(format!("{rel}\0{size}\0{mtime}\n").as_bytes());
        }
    }
    hex::encode(h.finalize())
}

fn mtime_ns(m: &std::fs::Metadata) -> u128 {
    m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos())
}

pub fn human_bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 { format!("{n} B") } else { format!("{v:.1} {}", UNITS[u]) }
}

/// Set a file's modification time (best effort).
pub fn set_mtime(path: &Path, t: SystemTime) {
    if let Ok(f) = std::fs::File::options().write(true).open(path).or_else(|_| std::fs::File::open(path)) {
        let _ = f.set_modified(t);
    }
}

/// Free space on the filesystem holding `path` (best effort).
/// `3h 12m`, `5m 03s`, `42s`.
pub fn human_duration(secs: i64) -> String {
    let s = secs.max(0);
    match s {
        0..60 => format!("{s}s"),
        60..3600 => format!("{}m {:02}s", s / 60, s % 60),
        _ => format!("{}h {:02}m", s / 3600, (s % 3600) / 60),
    }
}

pub fn free_space(path: &Path) -> Option<u64> {
    let disks = sysinfo::Disks::new_with_refreshed_list().ok()?;
    let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    disks
        .iter()
        .filter(|d| path.starts_with(d.mount_point()))
        .max_by_key(|d| d.mount_point().as_os_str().len())
        .map(sysinfo::Disk::available_space)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs() {
        assert_eq!(slug("DARK SOULS™ III"), "dark-souls-iii");
        assert_eq!(slug("  "), "game");
        assert_eq!(title_key("Baldur's Gate 3"), "baldursgate3");
    }
}
