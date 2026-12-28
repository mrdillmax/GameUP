//! Full-reinstall fallback for archives that cannot be updated selectively
//! (7z, RAR, or any forced reinstall).
//!
//! Flow:
//! 1. List the archive with 7-Zip and diff it against the installed game folder
//!    so the user can see every added / modified / removed file.
//! 2. Extract the whole archive into a sibling staging directory (so a failed
//!    extraction never damages the working install).
//! 3. Delete the previous game folder and atomically move the extracted tree
//!    into place.

use crate::diff::{self, DeletionNotConfirmed, DeletionOptions, DiffOptions};
use crate::disk::{self, DiskAccounting, DiskBudgetError, DiskBudgetOptions};
use crate::filter::{FilterError, FilterOptions};
use crate::history::{self, HistoryOptions};
use crate::manifest::ManifestError;
use crate::updater::{PlanSummary, Progress, UpdateEvent};
use crate::ziparch::ZipEntry;
use std::collections::{BTreeSet, HashMap};
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveFormat {
    Zip,
    SevenZip,
    Rar,
}

impl ArchiveFormat {
    pub fn label(self) -> &'static str {
        match self {
            ArchiveFormat::Zip => "ZIP",
            ArchiveFormat::SevenZip => "7z",
            ArchiveFormat::Rar => "RAR",
        }
    }

    pub fn reinstall_reason(self) -> &'static str {
        match self {
            ArchiveFormat::Zip => {
                "full reinstall was requested; the old game folder is removed and the archive is unpacked fresh"
            }
            ArchiveFormat::SevenZip => {
                "selective piece-level update is not supported for 7z archives; \
                 the old game folder is removed and the archive is fully unpacked fresh"
            }
            ArchiveFormat::Rar => {
                "RAR archives are extracted with the external 7-Zip executable (no UnRAR library is \
                 linked or bundled, avoiding licensing issues); the old game folder is removed and \
                 the archive is fully unpacked fresh"
            }
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ReinstallError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Unsupported(String),
    #[error(
        "required archive tool '{0}' was not found (install 7-Zip, or set GAMEUP_7Z to its path)"
    )]
    ToolMissing(String),
    #[error("failed to run archive tool '{tool}': {source}")]
    ToolSpawn {
        tool: String,
        #[source]
        source: std::io::Error,
    },
    #[error("'{tool}' failed (exit code {code:?}): {stderr}")]
    ToolFailed {
        tool: String,
        code: Option<i32>,
        stderr: String,
    },
    #[error("unexpected archive tool output: {0}")]
    UnexpectedOutput(String),
    #[error("diff error: {0}")]
    Diff(#[from] diff::DiffError),
    #[error(transparent)]
    DiskBudget(#[from] DiskBudgetError),
    #[error(transparent)]
    DeletionNotConfirmed(#[from] DeletionNotConfirmed),
    #[error(transparent)]
    Manifest(#[from] ManifestError),
    #[error(transparent)]
    History(#[from] history::HistoryError),
    #[error("unsafe path in keep/deletion list: '{0}'")]
    UnsafePath(PathBuf),
    #[error("filter error: {0}")]
    Filter(#[from] FilterError),
}

#[derive(Debug, Clone)]
pub struct ToolConfig {
    pub seven_zip: PathBuf,
}

impl Default for ToolConfig {
    fn default() -> Self {
        Self {
            seven_zip: std::env::var_os("GAMEUP_7Z")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("7z")),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ReinstallOptions {
    pub include_prefix: Option<String>,
    pub tools: ToolConfig,
    /// Deletion confirmation and keep-selection options.
    pub deletion: DeletionOptions,
    /// Optional opt-in manifest mode: record GameUP-installed files in
    /// `.gameup-manifest` (off by default).
    pub use_manifest: bool,
    /// Optional opt-in rollback history (off by default).
    pub history: HistoryOptions,
    /// Disk-space budget and low-space mode options.
    pub disk: DiskBudgetOptions,
    /// Optional opt-in include/exclude filters (off by default).
    pub filters: FilterOptions,
}

#[derive(Debug, Clone)]
pub struct ListedEntry {
    pub path: String,
    pub size: u64,
    pub crc32: Option<u32>,
    pub is_dir: bool,
}

#[derive(Debug, Clone)]
pub struct ReinstallPlan {
    pub format: ArchiveFormat,
    /// Changes relative to the current install (from the archive listing).
    pub plan: PlanSummary,
    pub total_entries: usize,
    pub total_uncompressed: u64,
    pub archive_size: u64,
    pub reason: String,
    /// Existing local files whose archive entries were excluded by the active
    /// filter; they are preserved across the staging swap.
    pub filtered_preserved: Vec<PathBuf>,
    /// Archive entries excluded by the active filter so extraction can remove
    /// them from the staging tree before the swap.
    pub filtered_out_paths: Vec<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct ReinstallReport {
    pub plan: ReinstallPlan,
    pub extracted_entries: usize,
    pub extracted_bytes: u64,
    pub files_kept: Vec<PathBuf>,
}

/// Identify the archive format from its leading magic bytes.
pub fn detect_format_magic(magic: &[u8]) -> Option<ArchiveFormat> {
    if magic.starts_with(b"Rar!\x1a\x07") {
        return Some(ArchiveFormat::Rar);
    }
    if magic.starts_with(b"7z\xbc\xaf\x27\x1c") {
        return Some(ArchiveFormat::SevenZip);
    }
    if magic.starts_with(b"PK\x03\x04")
        || magic.starts_with(b"PK\x05\x06")
        || magic.starts_with(b"PK\x07\x08")
    {
        return Some(ArchiveFormat::Zip);
    }
    None
}

/// Detect the archive format from magic bytes, with a filename extension
/// fallback when the magic is inconclusive.
fn numbered_volume(path: &Path) -> Option<(String, u32, u32)> {
    let name = path.file_name()?.to_str()?;
    let lower = name.to_ascii_lowercase();
    let dot = lower.rfind('.')?;
    let suffix = &lower[dot + 1..];
    if suffix.len() != 3 || !suffix.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let number = suffix.parse::<u32>().ok()?;
    let stem = &name[..dot];
    Some((stem.to_string(), number, suffix.len() as u32))
}

fn validate_volume_set(path: &Path) -> Result<(), ReinstallError> {
    let Some((stem, first, width)) = numbered_volume(path) else {
        return Ok(());
    };
    if first != 1 {
        return Ok(());
    }

    let parent = path.parent().unwrap_or_else(|| Path::new("."));

    let mut highest = first;
    for number in first..=9999 {
        let candidate = parent.join(format!("{stem}.{:0width$}", number, width = width as usize));
        if candidate.exists() {
            highest = number;
        }
    }

    for number in first..=highest {
        let candidate = parent.join(format!("{stem}.{:0width$}", number, width = width as usize));
        if !candidate.exists() {
            return Err(ReinstallError::Unsupported(format!(
                "missing archive volume '{}' (volume set is incomplete)",
                candidate.display()
            )));
        }
    }
    Ok(())
}

pub fn detect_format(path: &Path) -> Result<ArchiveFormat, ReinstallError> {
    let lower = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let split_zip = lower.rsplit('.').next().is_some_and(|suffix| {
        (suffix.len() == 3
            && suffix.starts_with('z')
            && suffix[1..].bytes().all(|b| b.is_ascii_digit()))
            || (lower.contains(".zip.")
                && suffix.len() == 3
                && suffix.bytes().all(|b| b.is_ascii_digit()))
    });
    if split_zip {
        return Err(ReinstallError::Unsupported(format!(
            "split ZIP is not supported by the 7-Zip reinstall path ('{}'); use a complete ZIP archive",
            path.display()
        )));
    }

    let mut file = File::open(path)?;
    let mut magic = [0u8; 6];
    let n = file.read(&mut magic)?;
    if let Some(format) = detect_format_magic(&magic[..n]) {
        return Ok(format);
    }
    if lower.ends_with(".zip") {
        return Ok(ArchiveFormat::Zip);
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    match ext.as_deref() {
        Some("001") if lower.contains(".7z.") => Ok(ArchiveFormat::SevenZip),
        Some("001") if lower.contains(".rar.") => Ok(ArchiveFormat::Rar),
        Some("zip") => Ok(ArchiveFormat::Zip),
        Some("7z") => Ok(ArchiveFormat::SevenZip),
        Some("rar") => Ok(ArchiveFormat::Rar),
        _ => Err(ReinstallError::Unsupported(format!(
            "'{}' is not a recognized archive (expected ZIP, 7z or RAR)",
            path.display()
        ))),
    }
}

/// Guess the archive format from a filename extension (used to avoid fetching
/// content pieces just to probe the leading magic bytes of a torrent archive).
pub fn format_from_name(name: &str) -> Option<ArchiveFormat> {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".zip") {
        Some(ArchiveFormat::Zip)
    } else if lower.ends_with(".7z") || lower.contains(".7z.") {
        Some(ArchiveFormat::SevenZip)
    } else if lower.ends_with(".rar") || lower.contains(".rar.") {
        Some(ArchiveFormat::Rar)
    } else {
        None
    }
}

fn tool_name(tool: &Path) -> String {
    tool.display().to_string()
}

fn run_tool(tool: &Path, args: &[OsString]) -> Result<std::process::Output, ReinstallError> {
    match Command::new(tool).args(args).output() {
        Ok(out) => Ok(out),
        Err(source) if source.kind() == std::io::ErrorKind::NotFound => {
            Err(ReinstallError::ToolMissing(tool_name(tool)))
        }
        Err(source) => Err(ReinstallError::ToolSpawn {
            tool: tool_name(tool),
            source,
        }),
    }
}

fn arg(s: impl AsRef<std::ffi::OsStr>) -> OsString {
    s.as_ref().to_os_string()
}

/// List archive entries using `7z l -slt -ba`.
pub fn list_archive(
    archive: &Path,
    tools: &ToolConfig,
) -> Result<Vec<ListedEntry>, ReinstallError> {
    validate_volume_set(archive)?;
    let out = run_tool(
        &tools.seven_zip,
        &[
            arg("l"),
            arg("-slt"),
            arg("-ba"),
            arg("-spd"),
            arg("--"),
            archive.as_os_str().to_os_string(),
        ],
    )?;
    if !out.status.success() {
        return Err(ReinstallError::ToolFailed {
            tool: tool_name(&tools.seven_zip),
            code: out.status.code(),
            stderr: String::from_utf8_lossy(&out.stderr).trim().to_string(),
        });
    }
    parse_7z_slt(&String::from_utf8_lossy(&out.stdout))
}

fn parse_7z_slt(text: &str) -> Result<Vec<ListedEntry>, ReinstallError> {
    let mut entries = Vec::new();
    let mut fields: HashMap<String, String> = HashMap::new();
    let flush = |fields: &mut HashMap<String, String>,
                 entries: &mut Vec<ListedEntry>|
     -> Result<(), ReinstallError> {
        if let Some(path) = fields.remove("Path") {
            let path = path.trim().replace('\\', "/");
            if !path.is_empty() {
                let size = fields
                    .get("Size")
                    .and_then(|s| s.trim().parse::<u64>().ok())
                    .unwrap_or(0);
                let crc32 = fields
                    .get("CRC")
                    .map(|s| s.trim())
                    .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("0"))
                    .and_then(|s| u32::from_str_radix(s, 16).ok());
                let attrs = fields.get("Attributes").map(|s| s.trim()).unwrap_or("");
                let attr_flags = attrs.split_whitespace().next().unwrap_or("");
                let is_dir = attr_flags.contains('D')
                    || fields
                        .get("Folder")
                        .map(|v| v.trim() == "+")
                        .unwrap_or(false)
                    || path.ends_with('/');
                entries.push(ListedEntry {
                    path,
                    size,
                    crc32,
                    is_dir,
                });
            }
        }
        fields.clear();
        Ok(())
    };

    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if line.trim().is_empty() {
            flush(&mut fields, &mut entries)?;
            continue;
        }
        if let Some((key, value)) = line.split_once(" = ") {
            fields.insert(key.trim().to_string(), value.to_string());
        }
    }
    flush(&mut fields, &mut entries)?;
    if entries.is_empty() && !text.trim().is_empty() {
        return Err(ReinstallError::UnexpectedOutput(format!(
            "could not parse archive listing: {}",
            text.lines().next().unwrap_or("")
        )));
    }
    Ok(entries)
}

fn listed_to_zip_entry(entry: &ListedEntry) -> ZipEntry {
    ZipEntry {
        filename: entry.path.clone(),
        flags: 0,
        compression_method: 0,
        crc32: entry.crc32.unwrap_or(0),
        compressed_size: 0,
        uncompressed_size: entry.size,
        local_header_offset: 0,
        compressed_data_offset: 0,
        header_verified: true,
    }
}

fn normalized_prefix(prefix: Option<&str>) -> Option<String> {
    let p = prefix?.replace('\\', "/");
    let p = p.trim_matches('/');
    if p.is_empty() {
        None
    } else {
        Some(p.to_string())
    }
}

/// Compute what a full reinstall would change, using the archive's listing.
pub fn plan_reinstall(
    archive: &Path,
    game_dir: &Path,
    options: &ReinstallOptions,
) -> Result<ReinstallPlan, ReinstallError> {
    validate_volume_set(archive)?;
    let format = detect_format(archive)?;
    plan_reinstall_with_format(archive, format, game_dir, options)
}

fn plan_reinstall_with_format(
    archive: &Path,
    format: ArchiveFormat,
    game_dir: &Path,
    options: &ReinstallOptions,
) -> Result<ReinstallPlan, ReinstallError> {
    let listed = list_archive(archive, &options.tools)?;
    let archive_size = fs::metadata(archive)?.len();
    let total_entries = listed.len();
    let total_uncompressed = listed.iter().filter(|e| !e.is_dir).map(|e| e.size).sum();
    let zip_entries: Vec<ZipEntry> = listed
        .iter()
        .filter(|e| !e.is_dir)
        .map(listed_to_zip_entry)
        .collect();
    let names: Vec<&str> = zip_entries
        .iter()
        .map(|entry| entry.filename.as_str())
        .collect();
    let resolved_prefix = diff::resolve_archive_prefix(options.include_prefix.as_deref(), &names);
    let detected_prefix = if options.include_prefix.is_none() {
        resolved_prefix.clone()
    } else {
        None
    };
    let matcher = options.filters.matcher()?;
    let mut filtered_preserved = Vec::new();
    let mut filtered_files = Vec::new();
    let mut filtered_dirs = Vec::new();
    let mut allowed_dirs: BTreeSet<PathBuf> = BTreeSet::new();
    let mut installed_bytes = 0u64;
    for entry in listed.iter().filter(|e| e.is_dir) {
        let trimmed = entry.path.trim_end_matches(['/', '\\']);
        if trimmed.is_empty() {
            continue;
        }
        let Some(rel) = diff::map_entry_path(trimmed, resolved_prefix.as_deref())? else {
            continue;
        };
        if matcher.allows(&rel) {
            add_dir_and_ancestors(&mut allowed_dirs, &rel);
        } else {
            filtered_dirs.push(rel);
        }
    }
    for entry in &zip_entries {
        let Some(rel) = diff::map_entry_path(&entry.filename, resolved_prefix.as_deref())? else {
            continue;
        };
        if matcher.allows(&rel) {
            installed_bytes = installed_bytes.saturating_add(entry.uncompressed_size);
            if let Some(parent) = rel.parent() {
                add_dir_and_ancestors(&mut allowed_dirs, parent);
            }
        } else {
            if let Ok(meta) = fs::symlink_metadata(game_dir.join(&rel))
                && (meta.is_file() || meta.file_type().is_symlink())
            {
                filtered_preserved.push(rel.clone());
            }
            filtered_files.push(rel);
        }
    }
    // Remove every filtered-out file and every directory that is neither an
    // explicit allowed directory nor a parent of an allowed file.
    let mut removal: BTreeSet<PathBuf> = BTreeSet::new();
    for rel in &filtered_files {
        removal.insert(rel.clone());
        add_missing_ancestors(&mut removal, rel.parent(), &allowed_dirs);
    }
    for dir in &filtered_dirs {
        add_missing_ancestors(&mut removal, Some(dir), &allowed_dirs);
    }
    let filtered_out_paths: Vec<PathBuf> = removal.into_iter().collect();
    let mut manifest = diff::diff_archive(
        &zip_entries,
        game_dir,
        &DiffOptions {
            include_prefix: resolved_prefix,
            compute_delete_list: true,
            filters: options.filters.clone(),
        },
    )?;
    let (to_delete, kept_files) =
        diff::partition_delete_list(&manifest.delete_list, &options.deletion.keep_files);
    manifest.delete_list = to_delete;
    let mut plan = crate::updater::plan_from_manifest(archive_size, zip_entries.len(), &manifest);
    plan.kept_files = kept_files;
    plan.detected_prefix = detected_prefix;
    plan.filters = options.filters.clone();
    let kept_bytes: u64 = plan
        .kept_files
        .iter()
        .chain(&filtered_preserved)
        .filter_map(|rel| fs::symlink_metadata(game_dir.join(rel)).ok())
        .filter(|m| m.is_file())
        .map(|m| m.len())
        .sum();
    let removed_existing_bytes = dir_total_bytes(game_dir).saturating_sub(kept_bytes);
    let net_change = i128::from(installed_bytes) - i128::from(removed_existing_bytes);
    plan.disk_accounting = DiskAccounting {
        net_change_bytes: net_change.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64,
        // Staging is extracted next to the game folder before old install removal.
        temporary_peak_bytes: total_uncompressed,
        // Low-space mode removes the old install before extracting.
        low_space_peak_bytes: net_change.max(0).min(i128::from(u64::MAX)) as u64,
    };
    if options.history.enabled {
        let preview = history::preview_reinstall(game_dir)?;
        plan.history_enabled = true;
        plan.history_bytes = preview.bytes;
        if disk::same_filesystem(&options.history.effective_root(), game_dir) {
            plan.disk_accounting =
                disk::add_persistent_bytes(plan.disk_accounting, preview.bytes);
        }
    }
    plan.required_disk_bytes =
        disk::required_free_bytes(plan.disk_accounting, options.disk.low_space_mode);
    if let Some(space) = disk::disk_space_for_path(game_dir) {
        plan.free_disk_bytes = Some(space.available);
        plan.disk_total_bytes = Some(space.total);
    }
    if let Some(avail) = options.disk.available_space_override {
        plan.free_disk_bytes = Some(avail);
    }
    Ok(ReinstallPlan {
        format,
        plan,
        total_entries,
        total_uncompressed,
        archive_size,
        reason: format.reinstall_reason().to_string(),
        filtered_preserved,
        filtered_out_paths,
    })
}

struct StagingGuard {
    path: PathBuf,
    active: bool,
}

impl Drop for StagingGuard {
    fn drop(&mut self) {
        if self.active {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

fn dir_total_bytes(dir: &Path) -> u64 {
    if !dir.is_dir() {
        return 0;
    }
    let mut total = 0u64;
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_dir() {
            total = total.saturating_add(dir_total_bytes(&path));
        } else if ft.is_file()
            && let Ok(meta) = entry.metadata()
        {
            total = total.saturating_add(meta.len());
        }
    }
    total
}

fn normalize_game_dir(game_dir: &Path) -> std::io::Result<PathBuf> {
    if game_dir.exists() {
        game_dir.canonicalize()
    } else {
        std::path::absolute(game_dir)
    }
}

fn remove_existing_target(game_dir: &Path) -> std::io::Result<()> {
    match fs::symlink_metadata(game_dir) {
        Ok(meta) => {
            if meta.is_dir() && !meta.file_type().is_symlink() {
                fs::remove_dir_all(game_dir)
            } else {
                fs::remove_file(game_dir)
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

fn add_dir_and_ancestors(dirs: &mut BTreeSet<PathBuf>, dir: &Path) {
    for ancestor in dir.ancestors() {
        if ancestor.as_os_str().is_empty() {
            break;
        }
        dirs.insert(ancestor.to_path_buf());
    }
}

fn add_missing_ancestors(
    removal: &mut BTreeSet<PathBuf>,
    dir: Option<&Path>,
    allowed: &BTreeSet<PathBuf>,
) {
    let Some(mut current) = dir else {
        return;
    };
    while !current.as_os_str().is_empty() {
        if allowed.contains(current) {
            break;
        }
        removal.insert(current.to_path_buf());
        current = match current.parent() {
            Some(parent) => parent,
            None => break,
        };
    }
}

fn move_kept_files(
    src_root: &Path,
    dst_root: &Path,
    kept: &[PathBuf],
) -> Result<(), ReinstallError> {
    let mut moved = Vec::new();
    for rel in kept {
        if !diff::is_safe_relative_path(rel) {
            for moved_rel in moved.iter().rev() {
                let _ = fs::rename(dst_root.join(moved_rel), src_root.join(moved_rel));
            }
            return Err(ReinstallError::UnsafePath(rel.clone()));
        }
        let src = src_root.join(rel);
        if fs::symlink_metadata(&src).is_ok() {
            let dst = dst_root.join(rel);
            if let Some(parent) = dst.parent()
                && let Err(source) = fs::create_dir_all(parent)
            {
                for moved_rel in moved.iter().rev() {
                    let _ = fs::rename(dst_root.join(moved_rel), src_root.join(moved_rel));
                }
                return Err(ReinstallError::Io(source));
            }
            if let Err(source) = fs::rename(&src, &dst) {
                for moved_rel in moved.iter().rev() {
                    let _ = fs::rename(dst_root.join(moved_rel), src_root.join(moved_rel));
                }
                return Err(ReinstallError::Io(source));
            }
            moved.push(rel.clone());
        }
    }
    Ok(())
}

fn copy_kept_files(
    src_root: &Path,
    dst_root: &Path,
    kept: &[PathBuf],
) -> Result<(), ReinstallError> {
    for rel in kept {
        if !diff::is_safe_relative_path(rel) {
            return Err(ReinstallError::UnsafePath(rel.clone()));
        }
        let src = src_root.join(rel);
        if fs::symlink_metadata(&src).is_ok() {
            let dst = dst_root.join(rel);
            if let Some(parent) = dst.parent() {
                fs::create_dir_all(parent)?;
            }
            let meta = fs::symlink_metadata(&src)?;
            if meta.file_type().is_symlink() {
                copy_symlink(&src, &dst)?;
            } else {
                fs::copy(&src, &dst)?;
            }
        }
    }
    Ok(())
}

fn copy_symlink(src: &Path, dst: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(fs::read_link(src)?, dst)
    }
    #[cfg(not(unix))]
    {
        fs::copy(src, dst).map(|_| ())
    }
}

/// Full reinstall: in default atomic mode, extract the entire archive into a
/// staging folder next to the game folder, verify extraction succeeded, delete
/// the old game folder and move the new tree into place (leaving the old install
/// untouched on any failure before deletion). In confirmed `low_space_mode`,
/// the old game folder is removed before extraction so only roughly the net
/// change in disk space is needed (non-atomic).
pub fn reinstall_archive(
    archive: &Path,
    game_dir: &Path,
    options: &ReinstallOptions,
    progress: &Progress,
) -> Result<ReinstallReport, ReinstallError> {
    validate_volume_set(archive)?;
    let format = detect_format(archive)?;
    let plan = plan_reinstall_with_format(archive, format, game_dir, options)?;
    let mut effective_options = options.clone();
    if effective_options.include_prefix.is_none() {
        effective_options.include_prefix = plan.plan.detected_prefix.clone();
    }
    let options = &effective_options;
    progress.emit(&UpdateEvent::ReinstallPlanned {
        plan: plan.plan.clone(),
        format: format.label().to_string(),
        reason: plan.reason.clone(),
    });
    if !plan.plan.delete_files.is_empty() {
        progress.emit(&UpdateEvent::DeletionWarning {
            files: plan.plan.delete_files.clone(),
        });
    }
    diff::enforce_deletion_confirmation(&plan.plan.delete_files, options.deletion.confirm_delete)?;
    disk::enforce_budget(
        plan.plan.free_disk_bytes,
        plan.plan.disk_accounting,
        &options.disk,
    )?;
    if options.history.enabled {
        history::capture_reinstall(&options.history, game_dir)?;
    }

    let game_dir = normalize_game_dir(game_dir)?;
    let name = game_dir
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| {
            ReinstallError::Unsupported(format!(
                "game directory '{}' has no usable folder name",
                game_dir.display()
            ))
        })?
        .to_string();
    let parent = game_dir
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();
    fs::create_dir_all(&parent)?;
    let staging = parent.join(format!(".{name}.gameup-staging-{}", std::process::id()));
    if staging.exists() {
        fs::remove_dir_all(&staging)?;
    }
    fs::create_dir_all(&staging)?;
    let mut guard = StagingGuard {
        path: staging.clone(),
        active: true,
    };

    let mut preserve_files: Vec<PathBuf> = plan.plan.kept_files.clone();
    for rel in &plan.filtered_preserved {
        if !preserve_files.contains(rel) {
            preserve_files.push(rel.clone());
        }
    }

    let mut kept_staging_guard: Option<StagingGuard> = None;
    if options.disk.low_space_mode {
        // Non-atomic low-space mode: preserve kept files in a sibling dir,
        // then remove the old install before extracting.
        if !preserve_files.is_empty() {
            let kept_dir = parent.join(format!(".{name}.gameup-kept-{}", std::process::id()));
            if kept_dir.exists() {
                fs::remove_dir_all(&kept_dir)?;
            }
            fs::create_dir_all(&kept_dir)?;
            kept_staging_guard = Some(StagingGuard {
                path: kept_dir.clone(),
                active: true,
            });
            move_kept_files(&game_dir, &kept_dir, &preserve_files)?;
        }
        remove_existing_target(&game_dir)?;
    }

    progress.emit(&UpdateEvent::ExtractStarted {
        total_entries: plan.total_entries,
        total_bytes: plan.total_uncompressed,
    });

    // --- Extract the whole archive into staging --------------------------
    let out = run_tool(
        &options.tools.seven_zip,
        &[
            arg("x"),
            arg("-y"),
            arg("-bd"),
            arg("-bso0"),
            arg("-bsp0"),
            arg("-spd"),
            arg(format!("-o{}", staging.display())),
            arg("--"),
            archive.as_os_str().to_os_string(),
        ],
    )?;
    if !out.status.success() {
        return Err(ReinstallError::ToolFailed {
            tool: tool_name(&options.tools.seven_zip),
            code: out.status.code(),
            stderr: String::from_utf8_lossy(&out.stderr).trim().to_string(),
        });
    }

    // Locate the extracted content root.
    let prefix = normalized_prefix(options.include_prefix.as_deref());
    let content = match &prefix {
        Some(rel) => {
            let root = staging.join(rel);
            if !root.is_dir() {
                return Err(ReinstallError::UnexpectedOutput(format!(
                    "extracted archive does not contain the folder '{rel}' (required by --prefix)"
                )));
            }
            root
        }
        None => staging.clone(),
    };

    // Filtered-out archive entries were extracted into staging for the tool's
    // convenience; remove them (and now-unused directories) so the swap
    // installs only matching entries while preserving allowed directories.
    for rel in &plan.filtered_out_paths {
        let path = content.join(rel);
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_file() || meta.file_type().is_symlink() => {
                fs::remove_file(&path)?;
            }
            _ => {}
        }
    }
    let mut filtered_dirs: Vec<&PathBuf> = plan
        .filtered_out_paths
        .iter()
        .filter(|rel| {
            matches!(
                fs::symlink_metadata(content.join(rel)),
                Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink()
            )
        })
        .collect();
    filtered_dirs.sort_by_key(|rel| std::cmp::Reverse(rel.components().count()));
    for rel in filtered_dirs {
        let _ = fs::remove_dir(content.join(rel));
    }

    // --- Preserve kept files & swap: delete old install, move new tree ---
    if let Some(ref mut kept_guard) = kept_staging_guard {
        move_kept_files(&kept_guard.path, &content, &preserve_files)?;
    } else if !preserve_files.is_empty() {
        // Default atomic mode copies kept files into the completed staging
        // tree, never removing them from the live install before the swap.
        copy_kept_files(&game_dir, &content, &preserve_files)?;
    }
    remove_existing_target(&game_dir)?;
    if let Err(e) = fs::rename(&content, &game_dir) {
        return Err(ReinstallError::Io(e));
    }
    if let Some(mut kept_guard) = kept_staging_guard {
        let _ = fs::remove_dir_all(&kept_guard.path);
        kept_guard.active = false;
    }
    guard.active = content == staging;
    if content != staging {
        let _ = fs::remove_dir_all(&staging);
    }
    guard.active = false;

    for path in &preserve_files {
        progress.emit(&UpdateEvent::FileKept { path: path.clone() });
    }

    if options.use_manifest {
        let listed = list_archive(archive, &options.tools)?;
        let zip_entries: Vec<ZipEntry> = listed
            .iter()
            .filter(|e| !e.is_dir)
            .map(listed_to_zip_entry)
            .collect();
        let install_manifest = diff::build_install_manifest(
            &zip_entries,
            options.include_prefix.as_deref(),
            &options.filters,
        )?;
        install_manifest.save(&game_dir)?;
    }

    progress.emit(&UpdateEvent::ReinstallComplete {
        extracted_entries: plan.total_entries,
        total_bytes: plan.total_uncompressed,
    });

    Ok(ReinstallReport {
        extracted_entries: plan.total_entries,
        extracted_bytes: plan.total_uncompressed,
        files_kept: preserve_files,
        plan,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_7z_slt_blocks() {
        let text = "\
Path = Sub
Size = 0
Attributes = D drwxr-xr-x
CRC = 

Path = Sub/b.bin
Size = 7
Attributes = A -rw-r--r--
CRC = 30CB1101

Path = a.txt
Size = 5
Attributes = A -rw-r--r--
CRC = 3610A686
";
        let entries = parse_7z_slt(text).unwrap();
        assert_eq!(entries.len(), 3);
        assert!(entries[0].is_dir);
        assert_eq!(entries[0].path, "Sub");
        assert_eq!(entries[1].path, "Sub/b.bin");
        assert_eq!(entries[1].size, 7);
        assert_eq!(entries[1].crc32, Some(0x30CB1101));
        assert!(!entries[1].is_dir);
        assert_eq!(entries[2].crc32, Some(0x3610A686));
    }

    #[test]
    fn detects_archive_formats_from_magic() {
        assert_eq!(
            detect_format_magic(b"PK\x03\x04rest"),
            Some(ArchiveFormat::Zip)
        );
        assert_eq!(
            detect_format_magic(b"7z\xbc\xaf\x27\x1c"),
            Some(ArchiveFormat::SevenZip)
        );
        assert_eq!(
            detect_format_magic(b"Rar!\x1a\x07\x01\x00"),
            Some(ArchiveFormat::Rar)
        );
        assert_eq!(detect_format_magic(b"not an archive"), None);
    }

    #[test]
    fn recognizes_numbered_external_archive_formats_and_rejects_split_zip() {
        let dir = std::env::temp_dir().join(format!(
            "gameup-volume-format-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let seven = dir.join("game.7z.001");
        fs::write(&seven, b"7z\xbc\xaf\x27\x1cdummy").unwrap();
        assert_eq!(detect_format(&seven).unwrap(), ArchiveFormat::SevenZip);

        let rar = dir.join("game.rar.001");
        fs::write(&rar, b"Rar!\x1a\x07\x01\x00dummy").unwrap();
        assert_eq!(detect_format(&rar).unwrap(), ArchiveFormat::Rar);

        let split_zip = dir.join("game.z04");
        fs::write(&split_zip, b"PK\x03\x04dummy").unwrap();
        let err = detect_format(&split_zip).unwrap_err();
        assert!(
            err.to_string().contains("split ZIP is not supported")
                && err.to_string().contains("game.z04"),
            "unexpected error: {err}"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn validates_numbered_7z_volume_sets() {
        let dir = std::env::temp_dir().join(format!(
            "gameup-volume-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let first = dir.join("game.7z.001");
        fs::write(&first, b"volume 1").unwrap();
        fs::write(dir.join("game.7z.002"), b"volume 2").unwrap();

        assert!(validate_volume_set(&first).is_ok());

        fs::remove_file(dir.join("game.7z.002")).unwrap();
        fs::write(dir.join("game.7z.003"), b"volume 3").unwrap();
        let err = validate_volume_set(&first).unwrap_err();
        assert!(
            err.to_string().contains("missing archive volume")
                && err.to_string().contains("game.7z.002"),
            "unexpected error: {err}"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn normalizes_prefix() {
        assert_eq!(normalized_prefix(Some("Game/")), Some("Game".into()));
        assert_eq!(normalized_prefix(Some("/Game")), Some("Game".into()));
        assert_eq!(normalized_prefix(Some("")), None);
        assert_eq!(normalized_prefix(None), None);
    }

    #[test]
    fn reinstall_budget_blocks_below_peak_and_requires_low_space_confirmation() {
        let dir =
            std::env::temp_dir().join(format!("gameup-reinstall-budget-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let archive = dir.join("game.7z");
        fs::write(&archive, b"7z\xbc\xaf\x27\x1cdummy").unwrap();
        let game_dir = dir.join("game");
        fs::create_dir_all(&game_dir).unwrap();
        fs::write(game_dir.join("old.bin"), vec![0u8; 4096]).unwrap();

        let acct = DiskAccounting {
            net_change_bytes: 512,
            temporary_peak_bytes: 4608,
            low_space_peak_bytes: 512,
        };
        let default_opts = DiskBudgetOptions {
            available_space_override: Some(1024),
            ..Default::default()
        };
        assert_eq!(
            disk::enforce_budget(Some(1024), acct, &default_opts),
            Err(DiskBudgetError::Insufficient {
                needed: 4608,
                available: 1024,
            })
        );
        let unconfirmed_low = DiskBudgetOptions {
            low_space_mode: true,
            confirm_low_space_risk: false,
            available_space_override: Some(1024),
        };
        assert_eq!(
            disk::enforce_budget(Some(1024), acct, &unconfirmed_low),
            Err(DiskBudgetError::LowSpaceRiskNotConfirmed)
        );
        let confirmed_low = DiskBudgetOptions {
            low_space_mode: true,
            confirm_low_space_risk: true,
            available_space_override: Some(1024),
        };
        assert_eq!(
            disk::enforce_budget(Some(1024), acct, &confirmed_low),
            Ok(())
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
