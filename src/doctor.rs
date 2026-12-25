//! Diagnostics and opt-in readable operation log (SPEC C19).
//!
//! `run_doctor` checks the environment (7-Zip and RAR support, permissions,
//! free space, TCP listen port, archive readability) and reports pass/fail
//! checks with actionable messages. `OperationLog` writes a plain-text log
//! only when the user passes `--log FILE`; no logs are created by default.

use crate::disk;
use crate::format::human;
use crate::reinstall::{self, ArchiveFormat, ToolConfig};
use crate::settings;
use crate::ziparch::ZipArchive;
use std::fs;
use std::io::{self, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

/// Recommended minimum free space reported by `doctor` (64 MiB).
pub const MIN_FREE_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum DoctorError {
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckStatus {
    Pass,
    Fail,
}

impl CheckStatus {
    pub fn label(self) -> &'static str {
        match self {
            CheckStatus::Pass => "PASS",
            CheckStatus::Fail => "FAIL",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub name: String,
    pub status: CheckStatus,
    pub message: String,
}

impl Check {
    fn pass(name: &str, message: impl Into<String>) -> Self {
        Self {
            name: name.to_string(),
            status: CheckStatus::Pass,
            message: message.into(),
        }
    }

    fn fail(name: &str, message: impl Into<String>) -> Self {
        Self {
            name: name.to_string(),
            status: CheckStatus::Fail,
            message: message.into(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DoctorReport {
    pub checks: Vec<Check>,
}

impl DoctorReport {
    pub fn is_ok(&self) -> bool {
        self.checks.iter().all(|c| c.status == CheckStatus::Pass)
    }

    pub fn failure_count(&self) -> usize {
        self.checks
            .iter()
            .filter(|c| c.status == CheckStatus::Fail)
            .count()
    }
}

#[derive(Debug, Clone, Default)]
pub struct DoctorOptions {
    /// Override the `7z` executable (defaults to `GAMEUP_7Z` or `7z`).
    pub seven_zip: Option<PathBuf>,
    /// Directory whose permissions and free space matter for an update.
    pub target_dir: Option<PathBuf>,
    /// Optional archive to check for readability.
    pub archive: Option<PathBuf>,
    /// TCP port to test-bind (`0`/`None` = ephemeral local port).
    pub port: Option<u16>,
    /// Override config directory (tests); defaults to [`settings::config_dir`].
    pub config_dir: Option<PathBuf>,
    /// Override cache directory (tests); defaults to [`crate::lifecycle::cache_dir`].
    pub cache_dir: Option<PathBuf>,
}

/// Run all environment diagnostics without modifying the target or writing
/// any files.
pub fn run_doctor(options: &DoctorOptions) -> DoctorReport {
    let tools = match &options.seven_zip {
        Some(path) => ToolConfig {
            seven_zip: path.clone(),
        },
        None => ToolConfig::default(),
    };
    let mut checks = Vec::new();
    let (tool_check, rar_check, tool_output) = check_archive_tools(&tools);
    checks.push(tool_check);
    checks.push(rar_check);

    let config_dir = options
        .config_dir
        .clone()
        .unwrap_or_else(settings::config_dir);
    let cache_dir = options
        .cache_dir
        .clone()
        .unwrap_or_else(crate::lifecycle::cache_dir);
    checks.push(check_permissions(
        options.target_dir.as_deref(),
        &config_dir,
        &cache_dir,
    ));
    checks.push(check_free_space(
        options.target_dir.as_deref(),
        &cache_dir,
        MIN_FREE_BYTES,
    ));
    checks.push(check_network_port(options.port.unwrap_or(0)));
    if options.archive.is_some() {
        checks.push(check_archive_readability(
            options.archive.as_deref(),
            &tools,
            tool_output.as_deref(),
        ));
    }
    DoctorReport { checks }
}

fn check_archive_tools(tools: &ToolConfig) -> (Check, Check, Option<String>) {
    let tool_name = tools.seven_zip.display().to_string();
    let out = match Command::new(&tools.seven_zip).arg("i").output() {
        Ok(out) => out,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            let tool_check = Check::fail(
                "7z availability",
                format!(
                    "required archive tool '{tool_name}' was not found; install 7-Zip or set \
                     GAMEUP_7Z to its path"
                ),
            );
            let rar_check = Check::fail(
                "RAR support",
                "cannot verify RAR support because the required 7z archive tool is unavailable; \
                 install 7-Zip (or set GAMEUP_7Z) and rerun `gameup doctor`",
            );
            return (tool_check, rar_check, None);
        }
        Err(err) => {
            let tool_check = Check::fail(
                "7z availability",
                format!(
                    "cannot run archive tool '{tool_name}': {err}; check GAMEUP_7Z or reinstall \
                     7-Zip"
                ),
            );
            let rar_check = Check::fail(
                "RAR support",
                format!("cannot verify RAR support because '{tool_name}' failed to start: {err}"),
            );
            return (tool_check, rar_check, None);
        }
    };
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    let combined = format!("{stdout}\n{stderr}");
    if !out.status.success() {
        let detail = first_line(&combined).unwrap_or("no error output");
        let tool_check = Check::fail(
            "7z availability",
            format!(
                "'{tool_name} i' failed (exit code {:?}): {detail}; reinstall 7-Zip or set \
                 GAMEUP_7Z to a working executable",
                out.status.code()
            ),
        );
        let rar_check = Check::fail(
            "RAR support",
            format!("cannot verify RAR support because '{tool_name} i' failed: {detail}"),
        );
        return (tool_check, rar_check, Some(combined));
    }

    let version = first_line(&combined).unwrap_or("version unknown");
    let tool_check = Check::pass(
        "7z availability",
        format!("'{tool_name}' is available ({version})"),
    );
    let rar_check = if combined.to_ascii_lowercase().contains("rar") {
        Check::pass(
            "RAR support",
            format!("'{tool_name}' lists RAR/RAR5 support for reading RAR archives"),
        )
    } else {
        Check::fail(
            "RAR support",
            format!(
                "'{tool_name}' does not report RAR support; install a full 7-Zip build (or set \
                 GAMEUP_7Z to one) to extract RAR archives"
            ),
        )
    };
    (tool_check, rar_check, Some(combined))
}

fn first_line(text: &str) -> Option<&str> {
    text.lines().map(str::trim).find(|line| !line.is_empty())
}

fn nearest_existing(path: &Path) -> Option<PathBuf> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().ok()?.join(path)
    };
    absolute
        .ancestors()
        .find(|ancestor| ancestor.exists())
        .map(Path::to_path_buf)
}

fn is_writable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let Ok(c_path) = CString::new(path.as_os_str().as_bytes()) else {
            return false;
        };
        // SAFETY: c_path is a valid NUL-terminated C string for the duration.
        unsafe { libc::access(c_path.as_ptr(), libc::W_OK) == 0 }
    }
    #[cfg(not(unix))]
    {
        fs::metadata(path)
            .map(|meta| !meta.permissions().readonly())
            .unwrap_or(false)
    }
}

fn check_directory_writable(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if !meta.is_dir() || meta.file_type().is_symlink() {
                return Err(format!("'{}' exists but is not a directory", path.display()));
            }
            if !is_writable(path) {
                return Err(format!("'{}' is not writable", path.display()));
            }
            Ok(())
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            let Some(existing) = nearest_existing(path) else {
                return Err(format!(
                    "cannot find an existing parent directory for '{}'",
                    path.display()
                ));
            };
            if !existing.is_dir() {
                return Err(format!(
                    "cannot create '{}': parent '{}' is not a directory",
                    path.display(),
                    existing.display()
                ));
            }
            if !is_writable(&existing) {
                return Err(format!(
                    "cannot create '{}': '{}' is not writable",
                    path.display(),
                    existing.display()
                ));
            }
            Ok(())
        }
        Err(err) => Err(format!("cannot inspect '{}': {err}", path.display())),
    }
}

fn check_permissions(target: Option<&Path>, config_dir: &Path, cache_dir: &Path) -> Check {
    let mut failures = Vec::new();
    let mut checked = Vec::new();
    for path in [Some(config_dir), Some(cache_dir), target]
        .into_iter()
        .flatten()
    {
        checked.push(path.display().to_string());
        if let Err(err) = check_directory_writable(path) {
            failures.push(err);
        }
    }
    if failures.is_empty() {
        Check::pass(
            "permissions",
            format!("writable paths: {}", checked.join(", ")),
        )
    } else {
        Check::fail(
            "permissions",
            format!(
                "{}; fix directory permissions or pass a writable --target-dir",
                failures.join("; ")
            ),
        )
    }
}

fn check_free_space(target: Option<&Path>, cache_dir: &Path, min_bytes: u64) -> Check {
    let path = target.unwrap_or(cache_dir);
    let probe = match path.exists() {
        true => path.to_path_buf(),
        false => match nearest_existing(path) {
            Some(existing) => existing,
            None => {
                return Check::fail(
                    "free disk space",
                    format!(
                        "cannot find an existing location to check free space for '{}'",
                        path.display()
                    ),
                );
            }
        },
    };
    let Some(space) = disk::disk_space_for_path(&probe) else {
        return Check::fail(
            "free disk space",
            format!(
                "cannot determine free space for '{}'; check that the filesystem is mounted and \
                 readable",
                probe.display()
            ),
        );
    };
    if space.available < min_bytes {
        Check::fail(
            "free disk space",
            format!(
                "only {} free of {} on '{}'; free at least {} before updating",
                human(space.available),
                human(space.total),
                probe.display(),
                human(min_bytes)
            ),
        )
    } else {
        Check::pass(
            "free disk space",
            format!(
                "{} free of {} on '{}'",
                human(space.available),
                human(space.total),
                probe.display()
            ),
        )
    }
}

fn check_network_port(port: u16) -> Check {
    match TcpListener::bind(("127.0.0.1", port)) {
        Ok(listener) => {
            let bound = listener.local_addr().map(|a| a.port()).unwrap_or(port);
            if port == 0 {
                Check::pass(
                    "network/port",
                    format!(
                        "can bind a local TCP port (tested ephemeral port {bound}); configure a \
                         fixed --listen-port or --port for incoming peers"
                    ),
                )
            } else {
                Check::pass(
                    "network/port",
                    format!("local TCP port {port} is available to bind for torrent sessions"),
                )
            }
        }
        Err(err) => Check::fail(
            "network/port",
            format!(
                "cannot bind TCP 127.0.0.1:{port}: {err}; the port may be in use, so stop the \
                 other process or choose another --listen-port/--port"
            ),
        ),
    }
}

fn check_archive_readability(
    archive: Option<&Path>,
    tools: &ToolConfig,
    tool_output: Option<&str>,
) -> Check {
    let Some(archive) = archive else {
        return Check::pass(
            "archive readability",
            "no archive specified; pass --archive PATH to check an archive",
        );
    };
    let meta = match fs::metadata(archive) {
        Ok(meta) => meta,
        Err(err) => {
            return Check::fail(
                "archive readability",
                format!(
                    "cannot read archive '{}': {err}; check the path and that it is a readable file",
                    archive.display()
                ),
            );
        }
    };
    if !meta.is_file() {
        return Check::fail(
            "archive readability",
            format!("'{}' is not a regular file", archive.display()),
        );
    }
    let format = match reinstall::detect_format(archive) {
        Ok(format) => format,
        Err(err) => {
            return Check::fail(
                "archive readability",
                format!(
                    "cannot read archive '{}': {err}; check the path, archive format, and that \
                     all split volumes are present",
                    archive.display()
                ),
            );
        }
    };
    let entries = if format == ArchiveFormat::Zip && !reinstall::is_multi_volume_path(archive) {
        match ZipArchive::open(archive) {
            Ok(parsed) => parsed.entries.len(),
            Err(err) => {
                return Check::fail(
                    "archive readability",
                    format!(
                        "'{}' is not a valid zip archive: {err}; re-download the archive or \
                         choose another source",
                        archive.display()
                    ),
                );
            }
        }
    } else {
        if reinstall::is_multi_volume_path(archive) && tool_output.is_none() {
            return Check::fail(
                "archive readability",
                format!(
                    "cannot list multi-volume archive '{}' because the 7z tool is unavailable; \
                     install 7-Zip (or set GAMEUP_7Z) and rerun",
                    archive.display()
                ),
            );
        }
        match reinstall::list_archive(archive, tools) {
            Ok(listed) => listed.len(),
            Err(err) => {
                return Check::fail(
                    "archive readability",
                    format!(
                        "cannot read archive '{}': {err}; check the archive and that all split \
                         volumes are present",
                        archive.display()
                    ),
                );
            }
        }
    };
    Check::pass(
        "archive readability",
        format!(
            "'{}' is readable ({}, {entries} entries)",
            archive.display(),
            format.label()
        ),
    )
}

fn unix_timestamp() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn redact_secrets(text: &str) -> String {
    let mut out = text.to_string();
    for prefix in ["gameup://", "magnet:", "http://", "https://"] {
        while let Some(start) = out.find(prefix) {
            let rest = &out[start + prefix.len()..];
            let end = rest
                .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ')' | ']' | '>'))
                .map(|offset| start + prefix.len() + offset)
                .unwrap_or(out.len());
            out.replace_range(start..end, "<redacted-uri>");
        }
    }
    out
}

fn single_line(text: &str) -> String {
    redact_secrets(
        text.replace("\r\n", " ")
            .replace(['\r', '\n'], " ")
            .trim(),
    )
}

/// Opt-in plain-text operation log appending readable phases to a file.
pub struct OperationLog {
    file: fs::File,
    path: PathBuf,
}

impl OperationLog {
    pub fn create(path: &Path) -> Result<Self, DoctorError> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)?;
        writeln!(
            file,
            "[{}] GameUP operation log started (pid {})",
            unix_timestamp(),
            std::process::id()
        )?;
        Ok(Self {
            file,
            path: path.to_path_buf(),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn phase(&mut self, phase: &str) -> io::Result<()> {
        writeln!(
            self.file,
            "[{}] PHASE {}",
            unix_timestamp(),
            single_line(phase)
        )
    }

    pub fn line(&mut self, kind: &str, message: &str) -> io::Result<()> {
        writeln!(
            self.file,
            "[{}] {} {}",
            unix_timestamp(),
            single_line(kind).to_uppercase(),
            single_line(message)
        )
    }

    pub fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn operation_log_writes_sanitized_plain_text_lines() {
        let dir = std::env::temp_dir().join(format!(
            "gameup-doctor-log-unit-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("operation.log");
        let mut log = OperationLog::create(&path).unwrap();
        log.phase("plan\nphase two").unwrap();
        log.line("error", "line one\r\nline two").unwrap();
        log.flush().unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("PHASE plan phase two"), "{text}");
        assert!(text.contains("ERROR line one line two"), "{text}");
        assert_eq!(text.lines().filter(|l| l.contains("line one")).count(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn log_lines_redact_source_uris_and_secrets() {
        let text = single_line(
            "cannot open magnet:?xt=urn:btih:secret&password=hunter2 or \
             gameup://share/1/secret_code\nnext line",
        );
        assert!(!text.contains("secret"), "{text}");
        assert!(!text.contains("hunter2"), "{text}");
        assert!(!text.contains("magnet:"), "{text}");
        assert!(!text.contains("gameup://"), "{text}");
        assert!(text.contains("<redacted-uri>"), "{text}");
        assert_eq!(text.lines().count(), 1);
    }

    #[test]
    fn free_space_check_fails_when_below_threshold() {
        let dir = std::env::temp_dir().join(format!(
            "gameup-doctor-space-unit-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let check = check_free_space(Some(&dir), &dir, u64::MAX);
        assert_eq!(check.status, CheckStatus::Fail, "{check:?}");
        assert!(check.message.contains("free at least"), "{}", check.message);
        let ok = check_free_space(Some(&dir), &dir, 0);
        assert_eq!(ok.status, CheckStatus::Pass, "{ok:?}");
        let _ = fs::remove_dir_all(&dir);
    }
}
