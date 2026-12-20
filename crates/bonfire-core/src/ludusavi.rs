//! The Ludusavi manifest (community database of save locations) and a full rule resolver.
//!
//! The old scanner substituted a handful of tokens and ignored `<root>`, `<game>`, `<base>`,
//! `<storeUserId>`, globs and the `when` OS/store filters (and mapped `<winAppData>` to
//! `~/.config` on Linux). This resolver implements the manifest's placeholder set, evaluates
//! `when` per pass (the host OS, and Windows inside a Wine/Proton prefix), expands globs
//! case-insensitively for Windows paths, and keeps only paths that exist.
//!
//! The 30 MB YAML is parsed once per refresh into a compact JSON index.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use crate::model::{Origin, SaveCandidate};
use crate::{Error, Result};

pub const MANIFEST_URL: &str =
    "https://raw.githubusercontent.com/mtkennerly/ludusavi-manifest/master/data/manifest.yaml";

// ---- raw YAML shape -------------------------------------------------------

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawEntry {
    files: Option<IndexMap<String, Option<RawRule>>>,
    registry: Option<IndexMap<String, Option<RawRule>>>,
    #[serde(rename = "installDir")]
    install_dir: Option<IndexMap<String, serde_yaml_ng::Value>>,
    steam: Option<RawId>,
    gog: Option<RawId>,
    id: Option<RawIds>,
    alias: Option<String>,
    cloud: Option<IndexMap<String, bool>>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawRule {
    tags: Option<Vec<String>>,
    when: Option<Vec<When>>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawId {
    id: Option<u64>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawIds {
    #[serde(rename = "steamExtra")]
    steam_extra: Option<Vec<u64>>,
    #[serde(rename = "gogExtra")]
    gog_extra: Option<Vec<u64>>,
    flatpak: Option<String>,
    lutris: Option<String>,
}

// ---- compact index ----------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct When {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub store: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Rule {
    pub path: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub when: Vec<When>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    pub name: String,
    #[serde(default)]
    pub files: Vec<Rule>,
    /// Windows registry keys (`HKEY_CURRENT_USER/Software/...`).
    #[serde(default)]
    pub registry: Vec<Rule>,
    #[serde(default)]
    pub install_dirs: Vec<String>,
    #[serde(default)]
    pub steam: Vec<u64>,
    #[serde(default)]
    pub gog: Vec<u64>,
    #[serde(default)]
    pub alias: Option<String>,
    #[serde(default)]
    pub lutris: Option<String>,
    #[serde(default)]
    pub flatpak: Option<String>,
    /// Stores that sync this game's saves (`steam`, `epic`, `gog`, ...).
    #[serde(default)]
    pub cloud: Vec<String>,
}

/// The loaded manifest with lookup indexes.
#[derive(Default)]
pub struct Manifest {
    pub entries: Vec<Entry>,
    by_name: HashMap<String, usize>,
    by_steam: HashMap<u64, usize>,
    by_gog: HashMap<u64, usize>,
    by_title: HashMap<String, usize>,
    by_install_dir: HashMap<String, usize>,
    by_lutris: HashMap<String, usize>,
}

fn norm_title(t: &str) -> String {
    sgdb_match::port::normalize_title(t.to_string()).unwrap_or_default()
}

fn stripped_title(t: &str) -> String {
    sgdb_match::port::fallback_search_term(t.to_string()).unwrap_or_default()
}

impl Manifest {
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn from_entries(entries: Vec<Entry>) -> Manifest {
        let mut m = Manifest { entries, ..Manifest::default() };
        for (i, e) in m.entries.iter().enumerate() {
            m.by_name.insert(e.name.clone(), i);
        }
        for (i, e) in m.entries.iter().enumerate() {
            // Aliases point at the real entry.
            let target = e.alias.as_ref().and_then(|a| m.by_name.get(a).copied()).unwrap_or(i);
            for id in &e.steam {
                m.by_steam.entry(*id).or_insert(target);
            }
            for id in &e.gog {
                m.by_gog.entry(*id).or_insert(target);
            }
            if let Some(l) = &e.lutris {
                m.by_lutris.entry(l.clone()).or_insert(target);
            }
            m.by_title.entry(norm_title(&e.name)).or_insert(target);
            for d in &e.install_dirs {
                m.by_install_dir.entry(d.to_lowercase()).or_insert(target);
            }
        }
        // Edition-stripped titles only fill gaps.
        for (i, e) in m.entries.iter().enumerate() {
            let target = e.alias.as_ref().and_then(|a| m.by_name.get(a).copied()).unwrap_or(i);
            let s = stripped_title(&e.name);
            if !s.is_empty() {
                m.by_title.entry(s).or_insert(target);
            }
        }
        m
    }

    /// Parse the upstream YAML into the compact entry list.
    pub fn parse_yaml(text: &str) -> Result<Vec<Entry>> {
        let raw: IndexMap<String, RawEntry> =
            serde_yaml_ng::from_str(text).map_err(|e| Error::other(format!("Ludusavi manifest: {e}")))?;
        Ok(raw
            .into_iter()
            .map(|(name, r)| {
                let ids = r.id.unwrap_or_default();
                let mut steam: Vec<u64> = r.steam.and_then(|s| s.id).into_iter().collect();
                steam.extend(ids.steam_extra.unwrap_or_default());
                let mut gog: Vec<u64> = r.gog.and_then(|s| s.id).into_iter().collect();
                gog.extend(ids.gog_extra.unwrap_or_default());
                Entry {
                    name,
                    files: r
                        .files
                        .unwrap_or_default()
                        .into_iter()
                        .map(|(path, rule)| {
                            let rule = rule.unwrap_or_default();
                            Rule { path, tags: rule.tags.unwrap_or_default(), when: rule.when.unwrap_or_default() }
                        })
                        .collect(),
                    registry: r
                        .registry
                        .unwrap_or_default()
                        .into_iter()
                        .map(|(path, rule)| {
                            let rule = rule.unwrap_or_default();
                            Rule { path, tags: rule.tags.unwrap_or_default(), when: rule.when.unwrap_or_default() }
                        })
                        .collect(),
                    install_dirs: r.install_dir.map(|m| m.into_keys().collect()).unwrap_or_default(),
                    steam,
                    gog,
                    alias: r.alias,
                    lutris: ids.lutris,
                    flatpak: ids.flatpak,
                    cloud: r
                        .cloud
                        .map(|c| c.into_iter().filter(|(_, v)| *v).map(|(k, _)| k).collect())
                        .unwrap_or_default(),
                }
            })
            .collect())
    }

    /// Load from the cached index, or parse the cached YAML (and write the index).
    pub fn load_cached(yaml: &Path, index: &Path) -> Result<Manifest> {
        let fresh_index =
            match (index.metadata().and_then(|m| m.modified()), yaml.metadata().and_then(|m| m.modified())) {
                (Ok(i), Ok(y)) => i >= y,
                (Ok(_), Err(_)) => true,
                _ => false,
            };
        if fresh_index
            && let Ok(bytes) = std::fs::read(index)
            && let Ok(entries) = serde_json::from_slice::<Vec<Entry>>(&bytes)
        {
            return Ok(Manifest::from_entries(entries));
        }
        let text = std::fs::read_to_string(yaml)?;
        let entries = Manifest::parse_yaml(&text)?;
        if let Ok(bytes) = serde_json::to_vec(&entries) {
            let _ = std::fs::write(index, bytes);
        }
        Ok(Manifest::from_entries(entries))
    }

    /// Download the manifest when the cache is older than `ttl_days` (or missing).
    /// Returns `true` when a new copy was downloaded. A failed download keeps the cache.
    pub async fn refresh(yaml: &Path, ttl_days: u32, force: bool) -> Result<bool> {
        let age_ok = yaml
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age.as_secs() < u64::from(ttl_days.max(1)) * 86_400);
        if age_ok && !force {
            return Ok(false);
        }
        let etag_file = yaml.with_extension("etag");
        let client = reqwest::Client::builder()
            .user_agent(concat!("bonfire/", env!("CARGO_PKG_VERSION")))
            .timeout(std::time::Duration::from_secs(120))
            .build()?;
        let mut req = client.get(MANIFEST_URL);
        if yaml.exists()
            && let Ok(tag) = std::fs::read_to_string(&etag_file)
        {
            req = req.header("If-None-Match", tag.trim());
        }
        let resp = req.send().await?;
        if resp.status() == reqwest::StatusCode::NOT_MODIFIED {
            touch(yaml);
            return Ok(false);
        }
        let resp = resp.error_for_status()?;
        let etag = resp.headers().get("etag").and_then(|v| v.to_str().ok()).map(str::to_string);
        let body = resp.bytes().await?;
        // Validate before replacing the cache.
        let text = String::from_utf8_lossy(&body);
        if !text.contains("files:") {
            return Err(Error::other("downloaded Ludusavi manifest looks invalid"));
        }
        if let Some(dir) = yaml.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = yaml.with_extension("yaml.tmp");
        std::fs::write(&tmp, &body)?;
        std::fs::rename(&tmp, yaml)?;
        if let Some(tag) = etag {
            let _ = std::fs::write(etag_file, tag);
        }
        Ok(true)
    }

    fn resolve_alias(&self, i: usize) -> &Entry {
        let e = &self.entries[i];
        e.alias.as_ref().and_then(|a| self.by_name.get(a)).map_or(e, |j| &self.entries[*j])
    }

    pub fn by_steam_id(&self, id: u64) -> Option<&Entry> {
        self.by_steam.get(&id).map(|i| self.resolve_alias(*i))
    }

    pub fn by_gog_id(&self, id: u64) -> Option<&Entry> {
        self.by_gog.get(&id).map(|i| self.resolve_alias(*i))
    }

    pub fn by_lutris_slug(&self, slug: &str) -> Option<&Entry> {
        self.by_lutris.get(slug).map(|i| self.resolve_alias(*i))
    }

    pub fn by_name(&self, name: &str) -> Option<&Entry> {
        self.by_name.get(name).map(|i| self.resolve_alias(*i))
    }

    /// Match a launcher's title: exact name, normalized title, then edition-stripped.
    pub fn by_title(&self, title: &str) -> Option<&Entry> {
        if let Some(e) = self.by_name(title) {
            return Some(e);
        }
        let n = norm_title(title);
        if let Some(i) = self.by_title.get(&n) {
            return Some(self.resolve_alias(*i));
        }
        let s = stripped_title(title);
        self.by_title.get(&s).map(|i| self.resolve_alias(*i))
    }

    pub fn by_install_dir(&self, dir_name: &str) -> Option<&Entry> {
        self.by_install_dir.get(&dir_name.to_lowercase()).map(|i| self.resolve_alias(*i))
    }
}

fn touch(p: &Path) {
    crate::util::set_mtime(p, std::time::SystemTime::now());
}

// ---- resolution -------------------------------------------------------------

/// Everything the resolver needs to know about one installed game.
#[derive(Debug, Clone, Default)]
pub struct Ctx {
    /// `steam`, `epic`, `gog`, `uplay`, `origin`, `microsoft`, `lutris`, `other`...
    pub store: Option<String>,
    /// `<root>`: the launcher library holding the game.
    pub root: Option<PathBuf>,
    /// `<game>`: the install folder name.
    pub game_dir: Option<String>,
    /// `<base>`: full install path (defaults to `<root>/<game>`).
    pub base: Option<PathBuf>,
    /// A Wine/Proton prefix: Windows rules are evaluated inside it.
    pub prefix: Option<PathBuf>,
    /// The game is a native build for the host (Linux/macOS) — host rules apply.
    pub native: bool,
    pub include_config: bool,
}

/// One evaluation pass: which OS the rules are read for and how placeholders map.
struct Pass {
    os: &'static str,
    vars: Vec<(&'static str, String)>,
    case_insensitive: bool,
}

fn esc(p: &Path) -> String {
    glob::Pattern::escape(&p.to_string_lossy().replace('\\', "/"))
}

fn windows_prefix_pass(prefix: &Path) -> Pass {
    let user_dir = pathres::port::resolve_wine_path(prefix.to_path_buf(), "%USERPROFILE%".into())
        .unwrap_or_else(|_| prefix.join("drive_c/users/steamuser"));
    let user = user_dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "steamuser".into());
    let c = prefix.join("drive_c");
    Pass {
        os: "windows",
        vars: vec![
            ("<home>", esc(&user_dir)),
            ("<winAppData>", esc(&user_dir.join("AppData/Roaming"))),
            ("<winLocalAppData>", esc(&user_dir.join("AppData/Local"))),
            ("<winLocalAppDataLow>", esc(&user_dir.join("AppData/LocalLow"))),
            ("<winDocuments>", esc(&user_dir.join("Documents"))),
            ("<winPublic>", esc(&c.join("users/Public"))),
            ("<winProgramData>", esc(&c.join("ProgramData"))),
            ("<winDir>", esc(&c.join("windows"))),
            ("<osUserName>", glob::Pattern::escape(&user)),
        ],
        case_insensitive: true,
    }
}

fn host_pass() -> Pass {
    let home = crate::paths::home();
    let user = std::env::var("USER").or_else(|_| std::env::var("USERNAME")).unwrap_or_default();
    if cfg!(windows) {
        let env = |k: &str, d: PathBuf| std::env::var_os(k).map(PathBuf::from).unwrap_or(d);
        Pass {
            os: "windows",
            vars: vec![
                ("<home>", esc(&home)),
                ("<winAppData>", esc(&env("APPDATA", home.join("AppData/Roaming")))),
                ("<winLocalAppData>", esc(&env("LOCALAPPDATA", home.join("AppData/Local")))),
                ("<winLocalAppDataLow>", esc(&home.join("AppData/LocalLow"))),
                ("<winDocuments>", esc(&crate::paths::documents())),
                ("<winPublic>", esc(&env("PUBLIC", PathBuf::from("C:/Users/Public")))),
                ("<winProgramData>", esc(&env("PROGRAMDATA", PathBuf::from("C:/ProgramData")))),
                ("<winDir>", esc(&env("WINDIR", PathBuf::from("C:/Windows")))),
                ("<osUserName>", glob::Pattern::escape(&user)),
            ],
            case_insensitive: true,
        }
    } else {
        let xdg = |var: &str, d: &str| std::env::var_os(var).map(PathBuf::from).unwrap_or_else(|| home.join(d));
        Pass {
            os: if cfg!(target_os = "macos") { "mac" } else { "linux" },
            vars: vec![
                ("<home>", esc(&home)),
                ("<xdgData>", esc(&xdg("XDG_DATA_HOME", ".local/share"))),
                ("<xdgConfig>", esc(&xdg("XDG_CONFIG_HOME", ".config"))),
                ("<osUserName>", glob::Pattern::escape(&user)),
            ],
            case_insensitive: false,
        }
    }
}

impl Entry {
    /// Registry keys of this entry for a Windows game (in a prefix, or on Windows itself).
    pub fn registry_keys(&self, store: Option<&str>, include_config: bool) -> Vec<String> {
        self.registry
            .iter()
            .filter(|r| r.tags.is_empty() || r.tags.iter().any(|t| t == "save" || (include_config && t == "config")))
            .filter(|r| {
                r.when.is_empty()
                    || r.when.iter().any(|w| {
                        w.os.as_deref().is_none_or(|os| os == "windows")
                            && w.store.as_deref().is_none_or(|s| store == Some(s))
                    })
            })
            .map(|r| r.path.replace('\\', "/"))
            .collect()
    }

    /// Save locations of this entry that exist on this machine.
    pub fn resolve(&self, ctx: &Ctx) -> Vec<SaveCandidate> {
        let mut passes = Vec::new();
        if ctx.native || ctx.prefix.is_none() {
            passes.push(host_pass());
        }
        if let Some(prefix) = &ctx.prefix
            && prefix.join("drive_c").is_dir()
        {
            passes.push(windows_prefix_pass(prefix));
        }
        let base = ctx.base.clone().or_else(|| match (&ctx.root, &ctx.game_dir) {
            (Some(r), Some(g)) => Some(r.join(g)),
            _ => None,
        });
        let game_dir = ctx
            .game_dir
            .clone()
            .or_else(|| base.as_ref().and_then(|b| b.file_name()).map(|n| n.to_string_lossy().into_owned()));
        let mut found: Vec<SaveCandidate> = Vec::new();
        for pass in &passes {
            for rule in &self.files {
                if !rule.tags.is_empty()
                    && !rule.tags.iter().any(|t| t == "save" || (ctx.include_config && t == "config"))
                {
                    continue;
                }
                let applies = rule.when.is_empty()
                    || rule.when.iter().any(|w| {
                        w.os.as_deref().is_none_or(|os| os == pass.os)
                            && w.store.as_deref().is_none_or(|s| ctx.store.as_deref() == Some(s))
                    });
                if !applies {
                    continue;
                }
                let Some(pattern) = substitute(&rule.path, pass, ctx, base.as_deref(), game_dir.as_deref()) else {
                    continue;
                };
                for path in expand(&pattern, pass.case_insensitive) {
                    if !found.iter().any(|f| f.path == path) {
                        found.push(SaveCandidate { path, origin: Origin::Manifest, tags: rule.tags.clone() });
                    }
                }
            }
        }
        prune_nested(found)
    }
}

/// Replace placeholders; `None` when a placeholder has no value here (rule not applicable).
fn substitute(rule: &str, pass: &Pass, ctx: &Ctx, base: Option<&Path>, game_dir: Option<&str>) -> Option<String> {
    let mut s = rule.replace('\\', "/");
    if s.contains("<base>") {
        s = s.replace("<base>", &esc(base?));
    }
    if s.contains("<root>") {
        s = s.replace("<root>", &esc(ctx.root.as_deref()?));
    }
    if s.contains("<game>") {
        s = s.replace("<game>", &glob::Pattern::escape(game_dir?));
    }
    s = s.replace("<storeUserId>", "*").replace("<storeGameId>", "*");
    for (k, v) in &pass.vars {
        if s.contains(k) {
            s = s.replace(k, v);
        }
    }
    if s.contains('<') && s.contains('>') {
        // Placeholders this pass cannot satisfy (`<regHkcu>`, `<xdgData>` on Windows...).
        let unresolved = ["<win", "<xdg", "<reg", "<home>", "<os", "<store"];
        if unresolved.iter().any(|u| s.contains(u)) {
            return None;
        }
    }
    let absolute = s.starts_with('/') || s.as_bytes().get(1) == Some(&b':');
    absolute.then_some(s)
}

fn expand(pattern: &str, case_insensitive: bool) -> Vec<PathBuf> {
    let opts = glob::MatchOptions {
        case_sensitive: !case_insensitive,
        require_literal_separator: true,
        require_literal_leading_dot: false,
    };
    let has_glob = pattern.contains(['*', '?', '[']);
    let literal = PathBuf::from(pattern);
    if !has_glob && (!case_insensitive || literal.exists()) {
        return if literal.exists() { vec![literal] } else { Vec::new() };
    }
    let pattern = if case_insensitive { fold_case(pattern) } else { pattern.to_string() };
    match glob::glob_with(&pattern, opts) {
        Ok(paths) => paths.filter_map(std::result::Result::ok).take(500).collect(),
        Err(_) => Vec::new(),
    }
}

/// `glob` checks literal components case-sensitively whatever the options say, so letters
/// after the longest existing literal prefix become `[aA]` classes (Windows paths inside a
/// prefix are case-insensitive).
fn fold_case(pattern: &str) -> String {
    let parts: Vec<&str> = pattern.split('/').collect();
    let mut keep = 0;
    let mut acc = String::new();
    for (i, part) in parts.iter().enumerate() {
        if part.contains(['*', '?', '[', ']']) {
            break;
        }
        let next = if i == 0 { (*part).to_string() } else { format!("{acc}/{part}") };
        if i > 0 && !Path::new(&next).exists() {
            break;
        }
        acc = next;
        keep = i + 1;
    }
    let mut out = parts[..keep].join("/");
    for part in &parts[keep..] {
        out.push('/');
        let mut in_class = false;
        for c in part.chars() {
            match c {
                '[' if !in_class => {
                    in_class = true;
                    out.push(c);
                }
                ']' if in_class => {
                    in_class = false;
                    out.push(c);
                }
                c if !in_class && c.is_alphabetic() => {
                    let (lo, up): (String, String) = (c.to_lowercase().collect(), c.to_uppercase().collect());
                    if lo != up && lo.chars().count() == 1 && up.chars().count() == 1 {
                        out.push_str(&format!("[{lo}{up}]"));
                    } else {
                        out.push(c);
                    }
                }
                c => out.push(c),
            }
        }
    }
    out
}

/// Drop candidates nested inside another candidate.
fn prune_nested(mut found: Vec<SaveCandidate>) -> Vec<SaveCandidate> {
    found.sort_by(|a, b| a.path.cmp(&b.path));
    let mut out: Vec<SaveCandidate> = Vec::new();
    for c in found {
        if !out.iter().any(|o| c.path.starts_with(&o.path) && o.path.is_dir()) {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const YAML: &str = r#"
DARK SOULS III:
  files:
    <winAppData>/DarkSoulsIII:
      tags: [save]
      when:
        - os: windows
  installDir:
    DARK SOULS III: {}
  steam:
    id: 374320
Native Game:
  files:
    <xdgData>/NativeGame/saves:
      tags: [save]
      when:
        - os: linux
    <base>/settings.ini:
      tags: [config]
Some Alias:
  alias: DARK SOULS III
"#;

    #[test]
    fn parses_and_indexes() {
        let m = Manifest::from_entries(Manifest::parse_yaml(YAML).unwrap());
        assert_eq!(m.by_steam_id(374320).unwrap().name, "DARK SOULS III");
        assert_eq!(m.by_title("Dark Souls™ III").unwrap().name, "DARK SOULS III");
        assert_eq!(m.by_name("Some Alias").unwrap().name, "DARK SOULS III");
        assert_eq!(m.by_install_dir("dark souls iii").unwrap().name, "DARK SOULS III");
    }

    // Wine/Proton prefixes exist only on Linux and macOS; the gated `pathres` port resolves
    // their paths with POSIX rules (as the original did), so this case cannot occur on Windows.
    #[cfg(unix)]
    #[test]
    fn resolves_inside_a_prefix_case_insensitively() {
        let t = tempfile::tempdir().unwrap();
        let prefix = t.path().join("pfx");
        let save = prefix.join("drive_c/users/steamuser/AppData/Roaming/darksoulsiii");
        std::fs::create_dir_all(&save).unwrap();
        let m = Manifest::from_entries(Manifest::parse_yaml(YAML).unwrap());
        let e = m.by_steam_id(374320).unwrap();
        let found = e.resolve(&Ctx { store: Some("steam".into()), prefix: Some(prefix), ..Ctx::default() });
        assert_eq!(found.len(), 1);
        assert!(crate::util::same_path(&found[0].path, &save), "{:?} is not {save:?}", found[0].path);
    }

    #[test]
    fn base_placeholder_is_the_install_dir() {
        let t = tempfile::tempdir().unwrap();
        let base = t.path().join("Native Game");
        std::fs::create_dir_all(&base).unwrap();
        std::fs::write(base.join("settings.ini"), b"x").unwrap();
        let m = Manifest::from_entries(Manifest::parse_yaml(YAML).unwrap());
        let e = m.by_name("Native Game").unwrap();
        let with_config =
            e.resolve(&Ctx { base: Some(base.clone()), native: true, include_config: true, ..Ctx::default() });
        assert_eq!(with_config.len(), 1);
        let saves_only = e.resolve(&Ctx { base: Some(base), native: true, include_config: false, ..Ctx::default() });
        assert!(saves_only.is_empty());
    }
}
