//! SHA-256 fingerprint computation and verification for archives and shares
//! (SPEC C20).

use std::path::Path;

/// Errors raised when computing, parsing, or verifying a SHA-256 fingerprint.
#[derive(Debug, thiserror::Error)]
pub enum FingerprintError {
    #[error("invalid SHA-256 fingerprint '{value}': expected 64 hexadecimal characters")]
    InvalidFormat { value: String },
    #[error("cannot compute SHA-256 for '{path}': {source}")]
    Hash {
        path: String,
        #[source]
        source: crate::lt::LtError,
    },
    #[error("SHA-256 mismatch: expected {expected}, actual {actual}")]
    Mismatch { expected: String, actual: String },
}

/// Normalize a user-supplied SHA-256 hex digest: trims whitespace, accepts an
/// optional `sha256:` prefix (case-insensitive), validates 64 hex chars, and
/// returns lowercase hex.
pub fn normalize_sha256(raw: &str) -> Result<String, FingerprintError> {
    let trimmed = raw.trim();
    let hex = trimmed
        .strip_prefix("sha256:")
        .or_else(|| trimmed.strip_prefix("SHA256:"))
        .unwrap_or(trimmed)
        .trim();
    if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(FingerprintError::InvalidFormat {
            value: raw.to_string(),
        });
    }
    Ok(hex.to_ascii_lowercase())
}

/// Compute the SHA-256 digest of a file as 64 lowercase hexadecimal chars.
pub fn compute_file_sha256(path: &Path) -> Result<String, FingerprintError> {
    crate::lt::sha256_file_hex(path).map_err(|source| FingerprintError::Hash {
        path: path.display().to_string(),
        source,
    })
}

/// Verify that `expected` matches `actual` (both normalized SHA-256 hex).
pub fn verify_sha256_match(expected: &str, actual: &str) -> Result<String, FingerprintError> {
    let expected = normalize_sha256(expected)?;
    let actual = normalize_sha256(actual)?;
    if expected != actual {
        return Err(FingerprintError::Mismatch { expected, actual });
    }
    Ok(actual)
}

/// Compute the SHA-256 digest of `path` and verify it matches `expected`.
/// Returns the verified lowercase hex digest on success.
pub fn verify_file_sha256(path: &Path, expected: &str) -> Result<String, FingerprintError> {
    let expected = normalize_sha256(expected)?;
    let actual = compute_file_sha256(path)?;
    if expected != actual {
        return Err(FingerprintError::Mismatch { expected, actual });
    }
    Ok(actual)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_accepts_uppercase_whitespace_and_prefix() {
        let upper = format!("  sha256:{}  ", "AB".repeat(32));
        assert_eq!(normalize_sha256(&upper).unwrap(), "ab".repeat(32));

        let upper_prefix = format!("SHA256:{}", "0F".repeat(32));
        assert_eq!(normalize_sha256(&upper_prefix).unwrap(), "0f".repeat(32));
    }

    #[test]
    fn normalize_rejects_short_or_non_hex() {
        assert!(matches!(
            normalize_sha256("abcd"),
            Err(FingerprintError::InvalidFormat { .. })
        ));
        assert!(matches!(
            normalize_sha256(&"g".repeat(64)),
            Err(FingerprintError::InvalidFormat { .. })
        ));
    }

    #[test]
    fn verify_match_detects_mismatch() {
        let a = "a".repeat(64);
        let b = "b".repeat(64);
        assert_eq!(verify_sha256_match(&a, &a.to_uppercase()).unwrap(), a);
        assert!(matches!(
            verify_sha256_match(&a, &b),
            Err(FingerprintError::Mismatch { expected, actual })
                if expected == a && actual == b
        ));
    }
}
