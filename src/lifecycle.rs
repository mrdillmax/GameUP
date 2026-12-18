//! Lightweight cleanup for work and optional deferred data.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// GameUP data directory inside the user cache (`XDG_CACHE_HOME`, else
/// `~/.cache`, else the system temp directory, plus `gameup`).
pub fn cache_dir() -> PathBuf {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .unwrap_or_else(std::env::temp_dir);
    base.join("gameup")
}

/// Path of the persistent deferred-cleanup registry inside the cache dir.
pub fn deferred_cleanup_registry_path() -> PathBuf {
    cache_dir().join("deferred-cleanup.json")
}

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

/// Errors from the front-end cleanup/defer operations on the default
/// registry and work directory, with the display context front-ends show.
#[derive(Debug, thiserror::Error)]
pub enum CleanupActionError {
    #[error("cannot load the cleanup registry: {0}")]
    Load(#[source] LifecycleError),
    #[error("cleanup failed: {0}")]
    Cleanup(#[source] LifecycleError),
    #[error("cannot remove cleanup registry: {0}")]
    RemoveRegistry(#[source] io::Error),
    #[error("cannot save the cleanup registry: {0}")]
    Save(#[source] LifecycleError),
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

/// Load the deferred-cleanup items from the default registry.
pub fn load_cleanup_items() -> Result<Vec<PathBuf>, CleanupActionError> {
    DeferredCleanup::load_optional(&deferred_cleanup_registry_path())
        .map(|registry| registry.items().to_vec())
        .map_err(CleanupActionError::Load)
}

/// Remove every deferred-cleanup item in the default registry and delete the
/// registry file.
pub fn cleanup_deferred() -> Result<CleanupReport, CleanupActionError> {
    let path = deferred_cleanup_registry_path();
    let mut registry = DeferredCleanup::load_optional(&path).map_err(CleanupActionError::Load)?;
    let report = registry.cleanup().map_err(CleanupActionError::Cleanup)?;
    match fs::remove_file(&path) {
        Ok(()) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(CleanupActionError::RemoveRegistry(err)),
    }
    Ok(report)
}

/// Register `work`'s directory in the default deferred-cleanup registry and
/// hand ownership of the directory to it.
pub fn defer_work(work: &mut WorkDir) -> Result<(), CleanupActionError> {
    let path = work.path().to_path_buf();
    let registry_path = deferred_cleanup_registry_path();
    let mut registry =
        DeferredCleanup::load_optional(&registry_path).map_err(CleanupActionError::Load)?;
    registry.register(path);
    registry
        .save(&registry_path)
        .map_err(CleanupActionError::Save)?;
    work.defer_cleanup();
    Ok(())
}

/// Per-process temporary work directory for torrent downloads, removed when
/// dropped unless [`WorkDir::defer_cleanup`] hands the path to the registry.
pub struct WorkDir {
    guard: TemporaryGuard,
}

impl WorkDir {
    /// Create `<cache>/work-<pid>`, replacing any stale directory.
    pub fn create_default() -> Result<Self, LifecycleError> {
        Self::create_in(cache_dir())
    }

    /// Create `<base>/work-<pid>`, replacing any stale directory.
    pub fn create_in(base: impl Into<PathBuf>) -> Result<Self, LifecycleError> {
        let path = base.into().join(format!("work-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        Ok(Self {
            guard: TemporaryGuard::new(path)?,
        })
    }

    pub fn path(&self) -> &Path {
        self.guard.path()
    }

    /// Remove the work directory now; returns the freed bytes.
    pub fn cleanup_now(&mut self) -> Result<u64, LifecycleError> {
        self.guard.cleanup_now()
    }

    /// Keep the work directory for a later `DeferredCleanup` run; returns
    /// the registered path once the guard no longer owns it.
    pub fn defer_cleanup(&mut self) -> Option<PathBuf> {
        self.guard.defer_cleanup()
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
