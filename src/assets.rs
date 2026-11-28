//! Mermaid script downloading, SHA-256 verification, and caching.

use sha2::{Digest, Sha256};
use std::fs;
use std::io::{self, Read};
use std::path::Path;

use crate::config::{MERMAID_CDN, MERMAID_SHA256};

/// Maximum expected size for mermaid.min.js (about 2 MB).
const MAX_ASSET_BYTES: u64 = 5 * 1024 * 1024;

/// Computes the SHA-256 hex digest of data.
pub fn sha256_hex(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    format!("{:x}", hasher.finalize())
}

/// Checks whether the file at `path` exists and matches the pinned MERMAID_SHA256.
pub fn verify_mermaid_script(path: &Path) -> bool {
    if let Ok(data) = fs::read(path) {
        sha256_hex(&data).eq_ignore_ascii_case(MERMAID_SHA256)
    } else {
        false
    }
}

/// Fetches the pinned Mermaid script from CDN with a size limit.
pub fn fetch_mermaid_script() -> io::Result<Vec<u8>> {
    let response = ureq::get(MERMAID_CDN)
        .call()
        .map_err(|e| io::Error::other(e.to_string()))?;

    let mut reader = response.into_reader().take(MAX_ASSET_BYTES);
    let mut data = Vec::new();
    reader.read_to_end(&mut data)?;

    if !sha256_hex(&data).eq_ignore_ascii_case(MERMAID_SHA256) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Downloaded mermaid script does not match pinned SHA-256 hash",
        ));
    }
    Ok(data)
}

/// Ensures the mermaid script exists at `path`, fetching it if missing or invalid.
pub fn ensure_mermaid_script(path: &Path) -> io::Result<()> {
    if verify_mermaid_script(path) {
        return Ok(());
    }
    let data = fetch_mermaid_script()?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, data)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sha256_hex() {
        let digest = sha256_hex(b"hello");
        assert_eq!(
            digest,
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
        );
    }

    #[test]
    fn test_verify_mermaid_script_missing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mermaid.min.js");
        assert!(!verify_mermaid_script(&path));
    }

    #[test]
    fn test_ensure_mermaid_script_invalid_cache() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mermaid.min.js");
        fs::write(&path, b"bad content").unwrap();
        assert!(!verify_mermaid_script(&path));
    }
}
