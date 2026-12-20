//! Where Bonfire keeps its config, database, backups and caches.
//!
//! Defaults follow each OS's conventions (`~/.config/bonfire` + `~/.local/share/bonfire` on
//! Linux, `%APPDATA%\bonfire` on Windows, `~/Library/Application Support/bonfire` on macOS).
//! `BONFIRE_CONFIG_DIR` / `BONFIRE_DATA_DIR` override them (Docker, tests, portable installs).

use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct Paths {
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
}

impl Paths {
    /// Resolve from the environment and OS defaults.
    pub fn resolve() -> Self {
        if let Some(root) = std::env::var_os("BONFIRE_HOME").filter(|v| !v.is_empty()) {
            return Self::rooted(Path::new(&root));
        }
        let dirs = directories::ProjectDirs::from("", "", "bonfire");
        let env = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
        let config_dir = env("BONFIRE_CONFIG_DIR")
            .or_else(|| dirs.as_ref().map(|d| d.config_dir().to_path_buf()))
            .unwrap_or_else(|| PathBuf::from(".bonfire/config"));
        let data_dir = env("BONFIRE_DATA_DIR")
            .or_else(|| dirs.as_ref().map(|d| d.data_dir().to_path_buf()))
            .unwrap_or_else(|| PathBuf::from(".bonfire/data"));
        let cache_dir = env("BONFIRE_CACHE_DIR").unwrap_or_else(|| data_dir.join("cache"));
        Paths { config_dir, data_dir, cache_dir }
    }

    /// Everything under one root (tests, portable mode).
    pub fn rooted(root: &Path) -> Self {
        Paths {
            config_dir: root.join("config"),
            data_dir: root.join("data"),
            cache_dir: root.join("data").join("cache"),
        }
    }

    pub fn config_file(&self) -> PathBuf {
        self.config_dir.join("config.toml")
    }
    pub fn db_file(&self) -> PathBuf {
        self.data_dir.join("bonfire.db")
    }
    /// Default backup store (the config can point elsewhere).
    pub fn default_backups_dir(&self) -> PathBuf {
        self.data_dir.join("backups")
    }
    pub fn art_dir(&self) -> PathBuf {
        self.cache_dir.join("art")
    }
    pub fn manifest_file(&self) -> PathBuf {
        self.cache_dir.join("ludusavi-manifest.yaml")
    }
    pub fn manifest_index_file(&self) -> PathBuf {
        self.cache_dir.join("ludusavi-index-v2.json")
    }
    /// Daily consistent copies of the database (`VACUUM INTO`).
    pub fn db_snapshots_dir(&self) -> PathBuf {
        self.data_dir.join("db-snapshots")
    }

    pub fn staging_dir(&self) -> PathBuf {
        self.cache_dir.join("staging")
    }

    pub fn ensure(&self) -> std::io::Result<()> {
        for d in [&self.config_dir, &self.data_dir, &self.cache_dir] {
            std::fs::create_dir_all(d)?;
        }
        std::fs::create_dir_all(self.art_dir())?;
        std::fs::create_dir_all(self.staging_dir())
    }
}

/// The user's home directory.
pub fn home() -> PathBuf {
    directories::BaseDirs::new()
        .map(|b| b.home_dir().to_path_buf())
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// `$XDG_CONFIG_HOME` (or `~/.config`), also used as Windows `%APPDATA%` equivalent.
pub fn config_home() -> PathBuf {
    directories::BaseDirs::new().map(|b| b.config_dir().to_path_buf()).unwrap_or_else(|| home().join(".config"))
}

/// `$XDG_DATA_HOME` (or `~/.local/share`).
pub fn data_home() -> PathBuf {
    directories::BaseDirs::new().map(|b| b.data_dir().to_path_buf()).unwrap_or_else(|| home().join(".local/share"))
}

/// Windows `%LOCALAPPDATA%` / Linux `~/.local/share`.
pub fn data_local_home() -> PathBuf {
    directories::BaseDirs::new().map(|b| b.data_local_dir().to_path_buf()).unwrap_or_else(data_home)
}

/// The user's Documents folder.
pub fn documents() -> PathBuf {
    directories::UserDirs::new()
        .and_then(|u| u.document_dir().map(Path::to_path_buf))
        .unwrap_or_else(|| home().join("Documents"))
}

/// A Flatpak app's per-app home (`~/.var/app/<id>`).
pub fn flatpak_home(app_id: &str) -> PathBuf {
    home().join(".var").join("app").join(app_id)
}
