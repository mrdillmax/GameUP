//! Share code encoding, decoding, and identity verification.

use super::*;


#[derive(Debug, Default, Serialize, Deserialize)]
pub(super) struct SharePayload {
    #[serde(default)]
    name: String,
    #[serde(default)]
    info_hash: String,
    #[serde(default)]
    peer: String,
    #[serde(default)]
    sha256: String,
}

pub(super) fn field_error(field: &'static str, reason: impl Into<String>) -> ShareError {
    ShareError::InvalidField {
        field,
        reason: reason.into(),
    }
}

pub(super) fn normalize_hex(field: &'static str, value: &str, len: usize) -> Result<String, ShareError> {
    if value.len() != len || !value.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(field_error(field, format!("expected {len} hex characters")));
    }
    Ok(value.to_ascii_lowercase())
}

impl ShareCode {
    pub fn new(name: &str, info_hash: &str, peer: &str, sha256: &str) -> Result<Self, ShareError> {
        if name.trim().is_empty() {
            return Err(field_error("name", "must not be empty"));
        }
        let info_hash = normalize_hex("info_hash", info_hash, 40)?;
        let sha256 = normalize_hex("sha256", sha256, 64)?;
        let parsed: SocketAddr = peer
            .parse()
            .map_err(|e| field_error("peer", format!("expected IP:port ({e})")))?;
        Ok(Self {
            name: name.to_string(),
            info_hash,
            peer: parsed.to_string(),
            sha256,
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn info_hash(&self) -> &str {
        &self.info_hash
    }

    pub fn peer(&self) -> &str {
        &self.peer
    }

    pub fn sha256(&self) -> &str {
        &self.sha256
    }

    pub fn encode(&self) -> String {
        let payload = SharePayload {
            name: self.name.clone(),
            info_hash: self.info_hash.clone(),
            peer: self.peer.clone(),
            sha256: self.sha256.clone(),
        };
        let json = serde_json::to_vec(&payload).expect("share payload serializes");
        format!(
            "{SHARE_PREFIX}{SHARE_VERSION}/{}",
            URL_SAFE_NO_PAD.encode(json)
        )
    }

    pub fn decode(text: &str) -> Result<Self, ShareError> {
        let rest = text
            .trim()
            .strip_prefix(SHARE_PREFIX)
            .ok_or(ShareError::InvalidPrefix)?;
        let (version_text, payload_b64) = rest.split_once('/').ok_or(ShareError::InvalidPrefix)?;
        let version: u8 = version_text
            .parse()
            .map_err(|_| ShareError::InvalidPrefix)?;
        if version != SHARE_VERSION {
            return Err(ShareError::UnsupportedVersion(version));
        }
        let bytes = URL_SAFE_NO_PAD
            .decode(payload_b64)
            .map_err(|e| ShareError::Payload(e.to_string()))?;
        let payload: SharePayload =
            serde_json::from_slice(&bytes).map_err(|e| ShareError::Payload(e.to_string()))?;
        Self::new(
            &payload.name,
            &payload.info_hash,
            &payload.peer,
            &payload.sha256,
        )
    }

    /// Magnet URI for obtaining the torrent metadata from `peer`.
    pub fn magnet(&self) -> String {
        format!(
            "magnet:?xt=urn:btih:{}&dn={}&x.pe={}",
            self.info_hash,
            percent_encode(&self.name),
            self.peer
        )
    }

    /// Check fetched metadata against the share code's identity before any
    /// target directory is touched.
    pub fn verify_metadata(&self, meta: &TorrentMeta) -> Result<(), ShareError> {
        if self.info_hash != meta.info_hash {
            return Err(ShareError::InfoHashMismatch {
                expected: self.info_hash.clone(),
                actual: meta.info_hash.clone(),
            });
        }
        if self.sha256 != meta.sha256 {
            return Err(ShareError::FingerprintMismatch {
                expected: self.sha256.clone(),
                actual: meta.sha256.clone(),
            });
        }
        Ok(())
    }
}

pub(super) fn percent_encode(value: &str) -> String {
    let mut out = String::new();
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

