//! 7-Zip archive listing and `-slt` parsing.

use super::format::{arg, run_tool, tool_name, validate_volume_set};
use super::*;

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

pub(super) fn parse_7z_slt(text: &str) -> Result<Vec<ListedEntry>, ReinstallError> {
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

pub(super) fn listed_to_zip_entry(entry: &ListedEntry) -> ZipEntry {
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

pub(super) fn normalized_prefix(prefix: Option<&str>) -> Option<String> {
    let p = prefix?.replace('\\', "/");
    let p = p.trim_matches('/');
    if p.is_empty() {
        None
    } else {
        Some(p.to_string())
    }
}
