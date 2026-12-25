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
    #[error("missing archive volume '{0}'")]
    MissingVolume(PathBuf),
    #[error(
        "multi-volume archive '{archive}' is incomplete or a volume is missing: {detail}"
    )]
    IncompleteVolumes { archive: PathBuf, detail: String },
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VolumeKind {
    /// Split archive volumes such as `app.7z.001`, `.002`, ...
    Numbered,
    /// Multi-part RAR volumes such as `app.part1.rar`, `.part2.rar`.
    RarParts,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct VolumeInfo {
    kind: VolumeKind,
    parent: PathBuf,
    /// Base file name without the volume suffix (`app.7z` or `app`).
    base: String,
    width: usize,
    index: u32,
}

impl VolumeInfo {
    fn path(&self, index: u32) -> PathBuf {
        let name = match self.kind {
            VolumeKind::Numbered => format!("{}.{index:0width$}", self.base, width = self.width),
            VolumeKind::RarParts => format!(
                "{}.part{index:0width$}.rar",
                self.base,
                width = self.width
            ),
        };
        self.parent.join(name)
    }

    fn same_set(&self, other: &VolumeInfo) -> bool {
        self.kind == other.kind && self.parent == other.parent && self.base == other.base
    }
}

fn parse_volume_filename(name: &str) -> Option<VolumeInfo> {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".rar") {
        let stem = &name[..name.len() - 4];
        if let Some((base, part)) = stem.rsplit_once('.')
            && part.len() > 4
            && part[..4].eq_ignore_ascii_case("part")
            && part[4..].bytes().all(|b| b.is_ascii_digit())
        {
            let digits = &part[4..];
            let index = digits.parse::<u32>().ok().filter(|i| *i > 0)?;
            return Some(VolumeInfo {
                kind: VolumeKind::RarParts,
                parent: PathBuf::new(),
                base: base.to_string(),
                width: digits.len(),
                index,
            });
        }
    }
    let (base, digits) = name.rsplit_once('.')?;
    if digits.len() < 3 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let base_lower = base.to_ascii_lowercase();
    if !(base_lower.ends_with(".zip")
        || base_lower.ends_with(".7z")
        || base_lower.ends_with(".rar"))
    {
        return None;
    }
    let index = digits.parse::<u32>().ok().filter(|i| *i > 0)?;
    Some(VolumeInfo {
        kind: VolumeKind::Numbered,
        parent: PathBuf::new(),
        base: base.to_string(),
        width: digits.len(),
        index,
    })
}

fn volume_info(path: &Path) -> Option<VolumeInfo> {
    let name = path.file_name()?.to_str()?;
    let mut info = parse_volume_filename(name)?;
    info.parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();
    Some(info)
}

/// Whether a local archive is a plain single-file ZIP eligible for selective
/// updates (split ZIP volumes must go through the reinstall path).
pub fn can_selectively_update_archive(format: &ArchiveFormat, path: &Path) -> bool {
    *format == ArchiveFormat::Zip && !is_multi_volume_path(path)
}

/// Whether this path names one volume of a supported split archive
/// (`.7z.001` / `.zip.001` / `.rar.001` or `.partN.rar`).
pub fn is_multi_volume_path(path: &Path) -> bool {
    volume_info(path).is_some()
}

fn max_volume_index(info: &VolumeInfo) -> u32 {
    let mut max = info.index;
    if let Ok(entries) = fs::read_dir(&info.parent) {
        for entry in entries.flatten() {
            let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            let Some(other) = parse_volume_filename(&name) else {
                continue;
            };
            let mut other = other;
            other.parent = info.parent.clone();
            if info.same_set(&other) {
                max = max.max(other.index);
            }
        }
    }
    max
}

/// Fail with a clear missing-volume error when a split archive has a gap in
/// its numbering. A missing final volume cannot be inferred from names alone;
/// that case is reported by the archive tool and mapped to
/// [`ReinstallError::IncompleteVolumes`].
pub fn validate_volumes(path: &Path) -> Result<(), ReinstallError> {
    let Some(info) = volume_info(path) else {
        return Ok(());
    };
    let max = max_volume_index(&info);
    for index in 1..=max {
        let expected = info.path(index);
        if !expected.is_file() {
            return Err(ReinstallError::MissingVolume(expected));
        }
    }
    Ok(())
}

/// Files that make up an archive in hash/extraction order: all volumes for a
/// split archive, or the single archive itself.
pub fn archive_hash_files(path: &Path) -> Vec<PathBuf> {
    if let Some(info) = volume_info(path) {
        let max = max_volume_index(&info);
        return (1..=max).map(|index| info.path(index)).collect();
    }
    vec![path.to_path_buf()]
}

fn archive_total_size(path: &Path) -> Result<u64, ReinstallError> {
    if let Some(info) = volume_info(path) {
        let max = max_volume_index(&info);
        let mut total = 0u64;
        for index in 1..=max {
            let volume = info.path(index);
            match fs::metadata(&volume) {
                Ok(meta) => total = total.saturating_add(meta.len()),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                    return Err(ReinstallError::MissingVolume(volume));
                }
                Err(err) => return Err(ReinstallError::Io(err)),
            }
        }
        return Ok(total);
    }
    Ok(fs::metadata(path)?.len())
}

fn volume_tool_error(
    archive: &Path,
    tool: &str,
    code: Option<i32>,
    stderr: String,
    stdout: String,
) -> ReinstallError {
    let combined = format!("{stderr}\n{stdout}");
    let combined_lower = combined.to_ascii_lowercase();
    let known_reason = combined.contains("Unexpected end of archive")
        || combined_lower.contains("missing volume")
        || combined_lower.contains("cannot open the file as");
    // 7-Zip's split-ZIP listing can exit 2 with only a partial listing on
    // stdout and no error text when the final volume is missing.
    let silent_partial_listing = stderr.trim().is_empty() && !stdout.trim().is_empty();
    if is_multi_volume_path(archive) && (known_reason || silent_partial_listing) {
        let detail = if known_reason {
            combined
                .lines()
                .map(str::trim)
                .find(|line| {
                    let lower = line.to_ascii_lowercase();
                    lower.contains("unexpected end")
                        || lower.contains("missing volume")
                        || lower.contains("cannot open the file as")
                })
                .or_else(|| combined.lines().map(str::trim).find(|l| !l.is_empty()))
                .unwrap_or("archive tool could not read all volumes")
                .to_string()
        } else {
            format!(
                "archive tool exited with code {} while listing/extracting and stopped before \
                 reading all volumes; the archive is truncated or a volume is missing",
                code.map(|c| c.to_string()).unwrap_or_else(|| "?".into())
            )
        };
        return ReinstallError::IncompleteVolumes {
            archive: archive.to_path_buf(),
            detail,
        };
    }
    ReinstallError::ToolFailed {
        tool: tool.to_string(),
        code,
        stderr,
    }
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
pub fn detect_format(path: &Path) -> Result<ArchiveFormat, ReinstallError> {
    let mut file = File::open(path)?;
    let mut magic = [0u8; 6];
    let n = file.read(&mut magic)?;
    let format = if let Some(format) = detect_format_magic(&magic[..n]) {
        format
    } else {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase());
        match ext.as_deref() {
            Some("zip") => ArchiveFormat::Zip,
            Some("7z") => ArchiveFormat::SevenZip,
            Some("rar") => ArchiveFormat::Rar,
            _ => path
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(format_from_name)
                .ok_or_else(|| {
                    ReinstallError::Unsupported(format!(
                        "'{}' is not a recognized archive (expected ZIP, 7z or RAR)",
                        path.display()
                    ))
                })?,
        }
    };
    validate_volumes(path)?;
    Ok(format)
}

/// Guess the archive format from a filename (including split-volume names
/// such as `.7z.001` or `.part1.rar`). Used to avoid fetching content pieces
/// just to probe the leading magic bytes of a torrent archive.
pub fn format_from_name(name: &str) -> Option<ArchiveFormat> {
    if let Some(info) = parse_volume_filename(name) {
        let lower = info.base.to_ascii_lowercase();
        if lower.ends_with(".zip") {
            return Some(ArchiveFormat::Zip);
        }
        if lower.ends_with(".7z") {
            return Some(ArchiveFormat::SevenZip);
        }
        if lower.ends_with(".rar") || info.kind == VolumeKind::RarParts {
            return Some(ArchiveFormat::Rar);
        }
        return None;
    }
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".zip") {
        Some(ArchiveFormat::Zip)
    } else if lower.ends_with(".7z") {
        Some(ArchiveFormat::SevenZip)
    } else if lower.ends_with(".rar") {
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
    validate_volumes(archive)?;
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
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
        return Err(volume_tool_error(
            archive,
            &tool_name(&tools.seven_zip),
            out.status.code(),
            stderr,
            stdout,
        ));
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
    let archive_size = archive_total_size(archive)?;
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
    validate_volumes(archive)?;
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
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
        return Err(volume_tool_error(
            archive,
            &tool_name(&options.tools.seven_zip),
            out.status.code(),
            stderr,
            stdout,
        ));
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
    fn recognizes_split_volume_names_and_formats() {
        assert!(is_multi_volume_path(Path::new("/tmp/app.7z.001")));
        assert!(is_multi_volume_path(Path::new("/tmp/app.zip.002")));
        assert!(is_multi_volume_path(Path::new("/tmp/app.rar.003")));
        assert!(is_multi_volume_path(Path::new("/tmp/app.part1.rar")));
        assert!(is_multi_volume_path(Path::new("/tmp/app.part02.rar")));
        assert!(!is_multi_volume_path(Path::new("/tmp/app.7z")));
        assert!(!is_multi_volume_path(Path::new("/tmp/app.7z.01")));
        assert!(!is_multi_volume_path(Path::new("/tmp/app.txt.001")));

        assert_eq!(format_from_name("app.7z.001"), Some(ArchiveFormat::SevenZip));
        assert_eq!(format_from_name("app.zip.002"), Some(ArchiveFormat::Zip));
        assert_eq!(format_from_name("app.rar.001"), Some(ArchiveFormat::Rar));
        assert_eq!(format_from_name("app.part1.rar"), Some(ArchiveFormat::Rar));
        assert_eq!(format_from_name("app.part02.rar"), Some(ArchiveFormat::Rar));
        assert_eq!(format_from_name("app.7z"), Some(ArchiveFormat::SevenZip));
    }

    #[test]
    fn missing_middle_volume_is_reported_explicitly() {
        let dir = std::env::temp_dir().join(format!(
            "gameup-volumes-unit-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let first = dir.join("app.7z.001");
        let third = dir.join("app.7z.003");
        fs::write(&first, b"first").unwrap();
        fs::write(&third, b"third").unwrap();
        let err = validate_volumes(&first).unwrap_err();
        assert!(
            matches!(err, ReinstallError::MissingVolume(ref path) if path == &dir.join("app.7z.002")),
            "got {err:?}"
        );
        fs::write(dir.join("app.7z.002"), b"second").unwrap();
        assert!(validate_volumes(&first).is_ok());
        assert_eq!(
            archive_total_size(&first).unwrap(),
            fs::metadata(&first).unwrap().len()
                + fs::metadata(dir.join("app.7z.002")).unwrap().len()
                + fs::metadata(&third).unwrap().len()
        );
        fs::remove_file(dir.join("app.7z.002")).unwrap();
        assert!(matches!(
            archive_total_size(&first),
            Err(ReinstallError::MissingVolume(ref path)) if path == &dir.join("app.7z.002")
        ));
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
