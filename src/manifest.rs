//! Optional opt-in manifest recording GameUP-installed files.
//!
//! Off by default: no manifest file is created unless `use_manifest` is enabled.
//! When enabled, it records the installed relative paths, sizes, and CRC32s so
//! GameUP can identify previously managed files without changing the default
//! deletion warning or keep-selection flow.

use crate::diff;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

pub const MANIFEST_FILENAME: &str = ".gameup-manifest";
const HEADER: &str = "gameup-manifest-v1";

#[derive(Debug, thiserror::Error)]
pub enum ManifestError {
    #[error("manifest I/O error at '{path}': {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid manifest format at '{path}': {message}")]
    Parse { path: PathBuf, message: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestEntry {
    pub path: PathBuf,
    pub size: u64,
    pub crc32: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InstallManifest {
    pub entries: BTreeMap<PathBuf, ManifestEntry>,
}

impl InstallManifest {
    pub fn path(game_dir: &Path) -> PathBuf {
        game_dir.join(MANIFEST_FILENAME)
    }

    pub fn load(game_dir: &Path) -> Result<Option<Self>, ManifestError> {
        let path = Self::path(game_dir);
        let text = match fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(source) => return Err(ManifestError::Io { path, source }),
        };
        let mut lines = text.lines();
        let header = lines.next().ok_or_else(|| ManifestError::Parse {
            path: path.clone(),
            message: "empty manifest".into(),
        })?;
        if header != HEADER {
            return Err(ManifestError::Parse {
                path,
                message: format!("unexpected header '{header}'"),
            });
        }
        let mut entries = BTreeMap::new();
        for (idx, line) in lines.enumerate() {
            if line.is_empty() {
                continue;
            }
            let mut parts = line.splitn(3, '\t');
            let size_str = parts.next().ok_or_else(|| ManifestError::Parse {
                path: path.clone(),
                message: format!("line {}: missing size", idx + 2),
            })?;
            let crc_str = parts.next().ok_or_else(|| ManifestError::Parse {
                path: path.clone(),
                message: format!("line {}: missing crc32", idx + 2),
            })?;
            let raw_rel = parts.next().ok_or_else(|| ManifestError::Parse {
                path: path.clone(),
                message: format!("line {}: missing path", idx + 2),
            })?;
            let size = size_str.parse::<u64>().map_err(|_| ManifestError::Parse {
                path: path.clone(),
                message: format!("line {}: invalid size '{size_str}'", idx + 2),
            })?;
            let crc32 = u32::from_str_radix(crc_str, 16).map_err(|_| ManifestError::Parse {
                path: path.clone(),
                message: format!("line {}: invalid crc32 '{crc_str}'", idx + 2),
            })?;
            let rel = PathBuf::from(unescape_field(raw_rel));
            if !diff::is_safe_relative_path(&rel) {
                return Err(ManifestError::Parse {
                    path,
                    message: format!("line {}: unsafe path '{}'", idx + 2, rel.display()),
                });
            }
            entries.insert(
                rel.clone(),
                ManifestEntry {
                    path: rel,
                    size,
                    crc32,
                },
            );
        }
        Ok(Some(Self { entries }))
    }

    pub fn save(&self, game_dir: &Path) -> Result<(), ManifestError> {
        fs::create_dir_all(game_dir).map_err(|source| ManifestError::Io {
            path: game_dir.to_path_buf(),
            source,
        })?;
        let target = Self::path(game_dir);
        let tmp = game_dir.join(format!("{MANIFEST_FILENAME}.gameup.tmp"));
        let write_result = (|| -> Result<(), std::io::Error> {
            let mut f = File::create(&tmp)?;
            writeln!(f, "{HEADER}")?;
            for entry in self.entries.values() {
                writeln!(
                    f,
                    "{}\t{:08x}\t{}",
                    entry.size,
                    entry.crc32,
                    escape_field(&entry.path.to_string_lossy())
                )?;
            }
            f.sync_all()?;
            fs::rename(&tmp, &target)?;
            Ok(())
        })();
        if let Err(source) = write_result {
            let _ = fs::remove_file(&tmp);
            return Err(ManifestError::Io {
                path: target,
                source,
            });
        }
        Ok(())
    }

    pub fn remove(game_dir: &Path) -> Result<(), ManifestError> {
        let path = Self::path(game_dir);
        match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(source) => Err(ManifestError::Io { path, source }),
        }
    }
}

fn escape_field(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '%' => out.push_str("%25"),
            '\t' => out.push_str("%09"),
            '\n' => out.push_str("%0A"),
            '\r' => out.push_str("%0D"),
            _ => out.push(ch),
        }
    }
    out
}

fn unescape_field(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            match &bytes[i + 1..i + 3] {
                b"25" => {
                    out.push('%');
                    i += 3;
                    continue;
                }
                b"09" => {
                    out.push('\t');
                    i += 3;
                    continue;
                }
                b"0A" => {
                    out.push('\n');
                    i += 3;
                    continue;
                }
                b"0D" => {
                    out.push('\r');
                    i += 3;
                    continue;
                }
                _ => {}
            }
        }
        let ch = s[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "gameup-manifest-test-{}-{}",
            std::process::id(),
            label
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn round_trips_and_removes_manifest() {
        let dir = temp_dir("round-trip");
        assert_eq!(InstallManifest::load(&dir).unwrap(), None);

        let mut m = InstallManifest::default();
        m.entries.insert(
            PathBuf::from("bin/app.exe"),
            ManifestEntry {
                path: PathBuf::from("bin/app.exe"),
                size: 1024,
                crc32: 0xdead_beef,
            },
        );
        m.save(&dir).unwrap();
        let loaded = InstallManifest::load(&dir).unwrap().unwrap();
        assert_eq!(loaded, m);

        InstallManifest::remove(&dir).unwrap();
        assert_eq!(InstallManifest::load(&dir).unwrap(), None);

        let _ = fs::remove_dir_all(&dir);
    }
}
