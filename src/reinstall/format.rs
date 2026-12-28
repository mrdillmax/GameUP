//! Archive format detection, numbered volumes, and external 7-Zip invocation.

use super::*;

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

pub(super) fn validate_volume_set(path: &Path) -> Result<(), ReinstallError> {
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

pub(super) fn tool_name(tool: &Path) -> String {
    tool.display().to_string()
}

pub(super) fn run_tool(tool: &Path, args: &[OsString]) -> Result<std::process::Output, ReinstallError> {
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

pub(super) fn arg(s: impl AsRef<std::ffi::OsStr>) -> OsString {
    s.as_ref().to_os_string()
}

