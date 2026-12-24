//! Persistent GameUP settings.

use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct AppSettings {
    pub completion_prompt: bool,
    /// Torrent download limit in KiB/s (`0` = unlimited).
    #[serde(default)]
    pub download_limit_kib: u32,
    /// Torrent upload limit in KiB/s (`0` = unlimited).
    #[serde(default)]
    pub upload_limit_kib: u32,
    /// Maximum peer connections (`0` = libtorrent default).
    #[serde(default)]
    pub max_connections: u32,
    /// TCP listen port for torrent sessions (`0` = pick a free port).
    #[serde(default)]
    pub listen_port: u16,
}

/// Per-user GameUP configuration directory (`$XDG_CONFIG_HOME/gameup`, else
/// `~/.config/gameup`, else the system temp directory plus `gameup`).
pub fn config_dir() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(std::env::temp_dir);
    base.join("gameup")
}

impl AppSettings {
    /// Default settings path: `$XDG_CONFIG_HOME/gameup/settings.json`, else
    /// `~/.config/gameup/settings.json`, else the system temp directory.
    pub fn default_path() -> PathBuf {
        config_dir().join("settings.json")
    }

    pub fn load(path: &Path) -> Result<Self, SettingsError> {
        let data = fs::read(path)?;
        Ok(serde_json::from_slice(&data)?)
    }

    pub fn load_optional(path: &Path) -> Result<Self, SettingsError> {
        match fs::read(path) {
            Ok(data) => Ok(serde_json::from_slice(&data)?),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(err) => Err(SettingsError::Io(err)),
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), SettingsError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let data = serde_json::to_vec_pretty(self)?;
        fs::write(path, data)?;
        Ok(())
    }
}
