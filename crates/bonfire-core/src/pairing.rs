//! Portable save locations. Archive paths are descriptions, never authority to write:
//! a restore can only use this game's enabled locations or a user-selected export folder.
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use crate::archive::{ArchiveInfo, Root, roots};
use crate::{Error, Result, SaveLocation, util};

pub type Pairs = BTreeMap<String, String>;

pub fn key(s: &str) -> Result<String> {
    let s = s.trim().to_lowercase();
    if s.len() > 64 || !s.chars().all(|c| c.is_alphanumeric() || "-_.".contains(c)) {
        return Err(Error::invalid(
            "Use up to 64 bytes of letters, numbers, dashes, dots or underscores for the pairing name",
        ));
    }
    Ok(s)
}

pub fn pairs(locations: &[SaveLocation]) -> Pairs {
    locations
        .iter()
        .filter(|l| l.enabled && l.exists && !l.pair_key.is_empty())
        .map(|l| (l.path.clone(), l.pair_key.clone()))
        .collect()
}

fn suffix(a: &str, b: &str) -> usize {
    let components =
        |p: &str| p.rsplit(['/', '\\']).filter(|s| !s.is_empty()).map(str::to_lowercase).collect::<Vec<_>>();
    components(a).iter().zip(components(b)).take_while(|(a, b)| **a == *b).count()
}

fn compatible(l: &SaveLocation, r: &Root) -> bool {
    let path = Path::new(&l.path);
    !path.exists() || path.is_dir() == (r.kind == "dir")
}

fn validate_root(r: &Root, count: usize) -> Result<()> {
    let valid_name = if r.name == "." {
        count == 1 && r.kind == "dir"
    } else {
        !r.name.is_empty() && r.name.bytes().all(|b| b.is_ascii_digit())
    };
    if !valid_name || !matches!(r.kind.as_str(), "file" | "dir") {
        return Err(Error::Archive("Invalid archive root".into()));
    }
    Ok(())
}

fn export_path(target: &Path, r: &Root) -> Result<PathBuf> {
    if r.name == "." {
        return Ok(target.to_path_buf());
    }
    let base = r.path.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or_default();
    if matches!(base, "" | "." | "..") || base.contains(':') {
        return Err(Error::Archive("Invalid archive folder name".into()));
    }
    Ok(target.join(base))
}

/// Match portable names before considering legacy snapshots. Refuse ties rather than
/// silently swapping two profiles just because the paths sort differently on another OS.
pub fn plan(
    info: &ArchiveInfo,
    locations: &[SaveLocation],
    target: Option<&str>,
    foreign: bool,
    selection: Option<&[String]>,
) -> Result<Vec<(Root, PathBuf)>> {
    let roots = roots(info);
    let aliases: Pairs =
        info.source.get("pairs").map(|v| serde_json::from_value(v.clone())).transpose()?.unwrap_or_default();
    let target = target.map(|t| util::expand_tilde(Path::new(t.trim())));
    if target.as_ref().is_some_and(|t| !t.is_absolute() || t.is_file()) {
        return Err(Error::invalid("Choose an absolute path to a folder"));
    }
    if let Some(paths) = selection {
        let members: HashSet<_> = info.files.iter().map(|f| f.path.as_str()).collect();
        if paths.is_empty() || paths.iter().any(|p| !members.contains(p.as_str())) {
            return Err(Error::invalid("Select one or more files present in the snapshot"));
        }
    }
    let here: Vec<_> = locations.iter().filter(|l| l.enabled && Path::new(&l.path).is_absolute()).collect();
    let mut plan = Vec::new();
    let mut names = HashSet::new();
    let mut used = HashSet::new();
    for r in &roots {
        validate_root(r, roots.len())?;
        if !names.insert(&r.name) {
            return Err(Error::Archive("Duplicate archive root".into()));
        }
        if r.name != "." && selection.is_some_and(|s| !s.iter().any(|p| p.starts_with(&format!("{}/", r.name)))) {
            continue;
        }
        let dest = if let Some(t) = &target {
            let mut path = export_path(t, r)?;
            // Two "saves" folders on different drives should never overwrite each other.
            if roots.iter().filter(|other| export_path(t, other).is_ok_and(|p| p == path)).count() > 1 {
                path = export_path(&t.join(&r.name), r)?;
            }
            path
        } else {
            let pair = aliases.get(&r.path);
            let matched = if let Some(label) = pair {
                here.iter().find(|l| &l.pair_key == label && !label.is_empty()).copied()
            } else if !foreign {
                here.iter().find(|l| l.path == r.path).copied()
            } else {
                let mut candidates: Vec<_> = here
                    .iter()
                    .copied()
                    .filter(|l| (l.exists || l.origin == "user") && compatible(l, r))
                    .map(|l| (suffix(&r.path, &l.path), l))
                    .collect();
                candidates.sort_by_key(|(n, _)| std::cmp::Reverse(*n));
                match candidates.as_slice() {
                    [(_, l)] if roots.len() == 1 => Some(*l),
                    [(n, l), rest @ ..] if *n > 0 && rest.first().is_none_or(|(m, _)| m < n) => Some(*l),
                    _ => None,
                }
            };
            let Some(l) = matched.filter(|l| compatible(l, r)) else {
                return Err(Error::invalid(format!(
                    "No unique enabled location for {}. Check the save paths and pairing names, or restore to another folder.",
                    pair.unwrap_or(&r.path)
                )));
            };
            PathBuf::from(&l.path)
        };
        let real = dest.canonicalize().unwrap_or_else(|_| dest.clone());
        if !used.insert(real) {
            return Err(Error::invalid(
                "Two save locations map to the same destination. Give them distinct pairing names.",
            ));
        }
        plan.push((r.clone(), dest));
    }
    if plan.is_empty() {
        return Err(Error::invalid("No matching save locations"));
    }
    Ok(plan)
}

#[cfg(test)]
mod tests {
    #[test]
    fn windows_and_unix_paths() {
        assert_eq!(super::suffix(r"C:\Steam\99\Remote", "/home/me/steam/99/remote"), 3);
        assert_eq!(super::suffix("one", "two"), 0);
    }
}
