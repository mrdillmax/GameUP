//! Saved profiles (library) for repeated updates, installs, and verification
//! (SPEC C15).
//!
//! A profile records a named target directory, a source descriptor (local
//! archive, torrent/magnet, or share code), an optional prefix, and the
//! non-interactive update options. Profiles are stored as JSON under the user
//! configuration directory and are only written when the user explicitly
//! saves one.

use crate::flow::SourceMode;
use crate::share::ShareCode;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum ProfileError {
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid profile: {0}")]
    Invalid(String),
    #[error("profile '{name}' not found")]
    NotFound { name: String },
    #[error("profile '{profile}': {role} '{path}' does not exist")]
    MissingPath {
        profile: String,
        role: &'static str,
        path: PathBuf,
    },
    #[error("profile '{profile}': {role} '{path}' is not a file")]
    NotAFile {
        profile: String,
        role: &'static str,
        path: PathBuf,
    },
    #[error("profile '{profile}': target '{path}' is not a directory")]
    NotADirectory { profile: String, path: PathBuf },
}

/// Where a profile gets its content from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SourceDescriptor {
    /// Local archive file (`.zip`, `.7z`, `.rar`).
    Archive(PathBuf),
    /// `.torrent` file path or `magnet:` URI.
    Torrent(String),
    /// Copyable `gameup://share/1/...` share code.
    ShareCode(String),
}

impl SourceDescriptor {
    pub fn mode(&self) -> SourceMode {
        match self {
            SourceDescriptor::Archive(_) => SourceMode::Archive,
            SourceDescriptor::Torrent(_) => SourceMode::Torrent,
            SourceDescriptor::ShareCode(_) => SourceMode::ShareCode,
        }
    }

    pub fn text(&self) -> String {
        match self {
            SourceDescriptor::Archive(path) => path.to_string_lossy().into_owned(),
            SourceDescriptor::Torrent(source) | SourceDescriptor::ShareCode(source) => {
                source.clone()
            }
        }
    }

    pub fn from_mode(mode: SourceMode, text: impl Into<String>) -> Self {
        let text = text.into();
        match mode {
            SourceMode::Archive => SourceDescriptor::Archive(PathBuf::from(text)),
            SourceMode::Torrent => SourceDescriptor::Torrent(text),
            SourceMode::ShareCode => SourceDescriptor::ShareCode(text),
        }
    }
}

/// Update options remembered by a profile (the static form/options choices,
/// not the per-run deletion keep-selection or confirmation answers).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfileOptions {
    pub force_reinstall: bool,
    pub manifest: bool,
    /// C16 opt-in rollback history.
    #[serde(default)]
    pub history: bool,
    /// C4 default: files missing from the new content are scheduled for
    /// deletion unless the user keeps them.
    pub delete_orphans: bool,
    /// C5 opt-in non-atomic low-space mode (stored only after confirmation
    /// in the front-ends).
    pub low_space: bool,
    pub dht: bool,
    pub lsd: bool,
    pub peers: Vec<String>,
    pub download_limit_kib: u32,
    pub upload_limit_kib: u32,
    pub max_connections: u32,
    pub listen_port: u16,
    /// C17 opt-in include/exclude filter globs (empty = off).
    #[serde(default)]
    pub include_filters: Vec<String>,
    #[serde(default)]
    pub exclude_filters: Vec<String>,
}

impl Default for ProfileOptions {
    fn default() -> Self {
        Self {
            force_reinstall: false,
            manifest: false,
            history: false,
            delete_orphans: true,
            low_space: false,
            dht: false,
            lsd: false,
            peers: Vec::new(),
            download_limit_kib: 0,
            upload_limit_kib: 0,
            max_connections: 0,
            listen_port: 0,
            include_filters: Vec::new(),
            exclude_filters: Vec::new(),
        }
    }
}

/// One saved named target/source/options entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub name: String,
    pub target_dir: PathBuf,
    pub source: SourceDescriptor,
    #[serde(default)]
    pub prefix: Option<String>,
    #[serde(default)]
    pub options: ProfileOptions,
}

impl Profile {
    /// Structural validation that does not require paths to exist yet.
    pub fn validate(&self) -> Result<(), ProfileError> {
        if self.name.trim().is_empty() {
            return Err(ProfileError::Invalid(
                "profile name must not be empty".into(),
            ));
        }
        if self.target_dir.as_os_str().is_empty() {
            return Err(ProfileError::Invalid(
                "target directory must not be empty".into(),
            ));
        }
        if self.source.text().trim().is_empty() {
            return Err(ProfileError::Invalid("source must not be empty".into()));
        }
        if let SourceDescriptor::Torrent(text) = &self.source {
            let text = text.trim();
            if text.starts_with("http://") || text.starts_with("https://") {
                return Err(ProfileError::Invalid(
                    "torrent sources must be a .torrent file or a magnet URI, not an http(s) URL"
                        .into(),
                ));
            }
            if text.starts_with("magnet:") && text.len() <= "magnet:".len() {
                return Err(ProfileError::Invalid("magnet URI is incomplete".into()));
            }
        }
        if let SourceDescriptor::ShareCode(code) = &self.source {
            ShareCode::decode(code)
                .map_err(|err| ProfileError::Invalid(format!("invalid share code: {err}")))?;
        }
        let filters = crate::filter::FilterOptions {
            include: self.options.include_filters.clone(),
            exclude: self.options.exclude_filters.clone(),
        };
        filters
            .validate()
            .map_err(|err| ProfileError::Invalid(format!("invalid filter: {err}")))?;
        if matches!(self.source, SourceDescriptor::ShareCode(_)) && filters.is_active() {
            return Err(ProfileError::Invalid(
                "include/exclude filters are not supported for share codes".into(),
            ));
        }
        Ok(())
    }

    /// Validate structure and check that the source/target paths exist and
    /// have the expected kind. Used before launching a profile flow so a
    /// vanished file is reported cleanly instead of failing mid-update.
    pub fn check_paths(&self) -> Result<(), ProfileError> {
        self.validate()?;
        match &self.source {
            SourceDescriptor::Archive(path) => {
                check_file(&self.name, "source archive", path)?;
            }
            SourceDescriptor::Torrent(text) => {
                let text = text.trim();
                if !text.starts_with("magnet:") {
                    check_file(&self.name, "torrent file", Path::new(text))?;
                }
            }
            SourceDescriptor::ShareCode(_) => {}
        }
        match fs::metadata(&self.target_dir) {
            Ok(meta) if meta.is_dir() => Ok(()),
            Ok(_) => Err(ProfileError::NotADirectory {
                profile: self.name.clone(),
                path: self.target_dir.clone(),
            }),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Err(ProfileError::MissingPath {
                profile: self.name.clone(),
                role: "target directory",
                path: self.target_dir.clone(),
            }),
            Err(err) => Err(ProfileError::Io(err)),
        }
    }
}

fn check_file(profile: &str, role: &'static str, path: &Path) -> Result<(), ProfileError> {
    match fs::metadata(path) {
        Ok(meta) if meta.is_file() => Ok(()),
        Ok(_) => Err(ProfileError::NotAFile {
            profile: profile.to_string(),
            role,
            path: path.to_path_buf(),
        }),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Err(ProfileError::MissingPath {
            profile: profile.to_string(),
            role,
            path: path.to_path_buf(),
        }),
        Err(err) => Err(ProfileError::Io(err)),
    }
}

/// Persisted set of named profiles.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ProfileStore {
    #[serde(default)]
    profiles: Vec<Profile>,
}

impl ProfileStore {
    /// Default store path: `<config_dir>/profiles.json`.
    pub fn default_path() -> PathBuf {
        crate::settings::config_dir().join("profiles.json")
    }

    pub fn load(path: &Path) -> Result<Self, ProfileError> {
        let data = fs::read(path)?;
        Ok(serde_json::from_slice(&data)?)
    }

    pub fn load_optional(path: &Path) -> Result<Self, ProfileError> {
        match fs::read(path) {
            Ok(data) => Ok(serde_json::from_slice(&data)?),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(err) => Err(ProfileError::Io(err)),
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), ProfileError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let data = serde_json::to_vec_pretty(self)?;
        fs::write(path, data)?;
        Ok(())
    }

    pub fn profiles(&self) -> &[Profile] {
        &self.profiles
    }

    pub fn get(&self, name: &str) -> Option<&Profile> {
        self.profiles.iter().find(|profile| profile.name == name)
    }

    /// Insert a new profile or replace the existing one with the same name.
    pub fn upsert(&mut self, profile: Profile) -> Result<(), ProfileError> {
        profile.validate()?;
        match self
            .profiles
            .iter_mut()
            .find(|existing| existing.name == profile.name)
        {
            Some(existing) => *existing = profile,
            None => self.profiles.push(profile),
        }
        Ok(())
    }

    /// Remove a profile by name, returning the removed entry.
    pub fn remove(&mut self, name: &str) -> Result<Profile, ProfileError> {
        let Some(index) = self
            .profiles
            .iter()
            .position(|profile| profile.name == name)
        else {
            return Err(ProfileError::NotFound {
                name: name.to_string(),
            });
        };
        Ok(self.profiles.remove(index))
    }
}
