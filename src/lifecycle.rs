//! Lightweight cleanup for work and optional deferred data.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum LifecycleError {
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleanupReport {
    pub removed_items: Vec<PathBuf>,
    pub bytes_freed: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompletionChoice {
    CleanNow,
    Defer,
    CleanLater,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompletionPrompt {
    enabled: bool,
}

impl CompletionPrompt {
    pub fn new(enabled: bool) -> Self {
        Self { enabled }
    }

    pub fn choice_for_completion(&self, choice: CompletionChoice) -> Option<CompletionChoice> {
        self.enabled.then_some(choice)
    }
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct DeferredCleanup {
    items: Vec<PathBuf>,
}

impl DeferredCleanup {
    pub fn load_optional(path: &Path) -> Result<Self, LifecycleError> {
        match fs::read(path) {
            Ok(data) => Ok(serde_json::from_slice(&data)?),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(err) => Err(LifecycleError::Io(err)),
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), LifecycleError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, serde_json::to_vec_pretty(self)?)?;
        Ok(())
    }

    pub fn items(&self) -> &[PathBuf] {
        &self.items
    }

    pub fn register(&mut self, path: impl Into<PathBuf>) {
        let path = path.into();
        if !self.items.contains(&path) {
            self.items.push(path);
        }
    }

    pub fn cleanup(&mut self) -> Result<CleanupReport, LifecycleError> {
        let items = std::mem::take(&mut self.items);
        let mut removed_items = Vec::new();
        let mut bytes_freed = 0u64;

        for (index, path) in items.iter().enumerate() {
            match remove_declared_item(path) {
                Ok(bytes) => {
                    bytes_freed = bytes_freed.saturating_add(bytes);
                    removed_items.push(path.clone());
                }
                Err(err) => {
                    self.items = items[index..].to_vec();
                    return Err(LifecycleError::Io(err));
                }
            }
        }

        Ok(CleanupReport {
            removed_items,
            bytes_freed,
        })
    }
}

pub struct TemporaryGuard {
    path: PathBuf,
}

impl TemporaryGuard {
    pub fn new(path: impl Into<PathBuf>) -> Result<Self, LifecycleError> {
        let path = path.into();
        fs::create_dir_all(&path)?;
        Ok(Self { path })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn cleanup(mut self) -> Result<u64, LifecycleError> {
        let bytes = remove_declared_item(&self.path)?;
        self.path = PathBuf::new();
        Ok(bytes)
    }

    pub fn cleanup_now(&mut self) -> Result<u64, LifecycleError> {
        let bytes = remove_declared_item(&self.path)?;
        self.path = PathBuf::new();
        Ok(bytes)
    }

    pub fn defer_cleanup(&mut self) -> Option<PathBuf> {
        if self.path.as_os_str().is_empty() {
            None
        } else {
            Some(std::mem::take(&mut self.path))
        }
    }
}

impl Drop for TemporaryGuard {
    fn drop(&mut self) {
        if !self.path.as_os_str().is_empty() {
            let _ = remove_declared_item(&self.path);
        }
    }
}

fn remove_declared_item(path: &Path) -> io::Result<u64> {
    match fs::symlink_metadata(path) {
        Ok(_) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(err) => return Err(err),
    }

    let bytes = path_bytes(path)?;
    if path.is_dir() {
        fs::remove_dir_all(path)?;
    } else {
        fs::remove_file(path)?;
    }
    Ok(bytes)
}

fn path_bytes(path: &Path) -> io::Result<u64> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.is_file() {
        return Ok(metadata.len());
    }
    if !metadata.is_dir() {
        return Ok(0);
    }

    let mut total = 0u64;
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        total = total.saturating_add(path_bytes(&entry.path())?);
    }
    Ok(total)
}
