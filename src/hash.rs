//! SHA-256 fingerprints and expected-hash/signature verification (SPEC C20).

use crate::reinstall;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum HashError {
    #[error("cannot read '{path}' for SHA-256 hashing: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("invalid expected SHA-256 {context}: {reason}")]
    InvalidExpected {
        context: &'static str,
        reason: String,
    },
    #[error(
        "SHA-256 mismatch for {subject}: expected {expected}, got {actual}; refusing to continue \
         before extracting or sharing (verify the expected hash/signature file)"
    )]
    Mismatch {
        subject: String,
        expected: String,
        actual: String,
    },
}

/// Normalize a user-supplied SHA-256 hex digest: accepts uppercase, surrounding
/// whitespace, and an optional `sha256:` prefix.
pub fn normalize_sha256(input: &str) -> Result<String, HashError> {
    let trimmed = input.trim();
    let value = trimmed
        .strip_prefix("sha256:")
        .or_else(|| trimmed.strip_prefix("SHA256:"))
        .unwrap_or(trimmed)
        .trim()
        .trim_start_matches('*');
    if value.len() != 64 || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(HashError::InvalidExpected {
            context: "value",
            reason: format!(
                "'{input}' is not 64 hexadecimal characters (got {} characters)",
                value.len()
            ),
        });
    }
    Ok(value.to_ascii_lowercase())
}

/// Read an expected SHA-256 from a detached signature/checksum file. Accepts a
/// bare 64-hex digest, `sha256sum` lines (`<hex>  <name>`), `SHA256 (name) =
/// <hex>`, blank lines, and `#` comments.
pub fn read_signature_file(path: &Path) -> Result<String, HashError> {
    let text = std::fs::read_to_string(path).map_err(|source| HashError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let line = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with('#'))
        .ok_or_else(|| HashError::InvalidExpected {
            context: "signature file",
            reason: format!("'{}' contains no SHA-256 digest", path.display()),
        })?;
    let token = match line.split_once('=') {
        Some((_, right)) => right.trim(),
        None => line.split_whitespace().next().unwrap_or(line),
    };
    normalize_sha256(token).map_err(|err| HashError::InvalidExpected {
        context: "signature file",
        reason: format!("'{}' is invalid: {err}", path.display()),
    })
}

fn sha256_reader(mut reader: impl Read, label: &Path) -> Result<String, HashError> {
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut buf).map_err(|source| HashError::Io {
            path: label.to_path_buf(),
            source,
        })?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex_lower(&hasher.finalize()))
}

fn hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

/// SHA-256 of one file, streamed in 64 KiB chunks.
pub fn sha256_file(path: &Path) -> Result<String, HashError> {
    let file = File::open(path).map_err(|source| HashError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    sha256_reader(file, path)
}

/// SHA-256 over several files concatenated in order (used for split archives).
pub fn sha256_files(paths: &[PathBuf]) -> Result<String, HashError> {
    if paths.len() == 1 {
        return sha256_file(&paths[0]);
    }
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    for path in paths {
        let mut file = File::open(path).map_err(|source| HashError::Io {
            path: path.clone(),
            source,
        })?;
        loop {
            let n = file.read(&mut buf).map_err(|source| HashError::Io {
                path: path.clone(),
                source,
            })?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
    }
    Ok(hex_lower(&hasher.finalize()))
}

/// SHA-256 of a local archive; multi-volume archives hash every volume in
/// numeric order.
pub fn sha256_archive(path: &Path) -> Result<String, HashError> {
    sha256_files(&reinstall::archive_hash_files(path))
}

/// Compare a computed SHA-256 against an optional expected digest.
pub fn verify_sha256(subject: &str, actual: &str, expected: Option<&str>) -> Result<(), HashError> {
    let Some(expected) = expected else {
        return Ok(());
    };
    let expected = normalize_sha256(expected)?;
    if expected != actual {
        return Err(HashError::Mismatch {
            subject: subject.to_string(),
            expected,
            actual: actual.to_string(),
        });
    }
    Ok(())
}

/// Compute and print-ready fingerprint for a local archive, verifying an
/// optional expected SHA-256 before any extraction.
pub fn check_archive_sha256(path: &Path, expected: Option<&str>) -> Result<String, HashError> {
    let actual = sha256_archive(path)?;
    verify_sha256("archive", &actual, expected)?;
    Ok(actual)
}

/// Verify an optional expected SHA-256 against a share code/metadata
/// fingerprint before touching the target or seeding.
pub fn check_share_fingerprint(actual: &str, expected: Option<&str>) -> Result<(), HashError> {
    verify_sha256("share fingerprint", actual, expected)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_uppercase_and_prefixes_and_rejects_bad_values() {
        let hex = "ab".repeat(32);
        assert_eq!(normalize_sha256(&hex).unwrap(), hex);
        assert_eq!(normalize_sha256(&format!("  SHA256:{hex} ")).unwrap(), hex);
        assert_eq!(normalize_sha256(&hex.to_uppercase()).unwrap(), hex);
        assert!(matches!(
            normalize_sha256("deadbeef"),
            Err(HashError::InvalidExpected { .. })
        ));
        assert!(matches!(
            normalize_sha256(&"zz".repeat(32)),
            Err(HashError::InvalidExpected { .. })
        ));
    }

    #[test]
    fn computes_known_empty_and_abc_vectors() {
        let dir = std::env::temp_dir().join(format!("gameup-hash-unit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let empty = dir.join("empty");
        std::fs::write(&empty, b"").unwrap();
        assert_eq!(
            sha256_file(&empty).unwrap(),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        let abc = dir.join("abc");
        std::fs::write(&abc, b"abc").unwrap();
        assert_eq!(
            sha256_file(&abc).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
