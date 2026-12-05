//! Mermaid script downloading, SHA-256 verification, and caching.

use sha2::{Digest, Sha256};
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use crate::config::{assets_dir, MERMAID_CDN, MERMAID_SHA256, MERMAID_VERSION};

/// Maximum expected size for mermaid.min.js (about 3 MB).
const MAX_ASSET_BYTES: u64 = 5 * 1024 * 1024;

/// Where a local mermaid.min.js may be, in mermaid_assets.py's `find_mermaid` order: a copy
/// shipped next to the program wins over the user cache (named by version).
fn mermaid_candidates() -> Vec<PathBuf> {
    let vendored = std::env::current_exe().ok().and_then(|exe| {
        exe.parent()
            .map(|d| d.join("assets").join("mermaid.min.js"))
    });
    let cached = assets_dir().join(format!("mermaid-{MERMAID_VERSION}.min.js"));
    vendored.into_iter().chain([cached]).collect()
}

/// The bytes of `path` when they hash to `sha256` (hex); `None` when missing, too large or
/// different. Read once and checked, so what is used is what was checked.
fn read_verified(path: &Path, sha256: &str) -> Option<Vec<u8>> {
    // Checked before the open too: opening a FIFO waits for a writer.
    if !fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let file = fs::File::open(path).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut data = Vec::new();
    file.take(MAX_ASSET_BYTES).read_to_end(&mut data).ok()?;
    sha256_hex(&data)
        .eq_ignore_ascii_case(sha256)
        .then_some(data)
}

/// The first candidate whose bytes match `sha256`.
fn first_verified(paths: &[PathBuf], sha256: &str) -> Option<Vec<u8>> {
    paths.iter().find_map(|p| read_verified(p, sha256))
}

/// The pinned mermaid.min.js from a local copy, verified; `None` sends the page to the CDN.
/// Unlike mermaid_assets.py, the copy next to the program is hash-checked too.
// shortcut: Python's adoption of a pre-pinning `mermaid.min.js` cache is not ported; add it if
// that cache layout ever needs supporting.
pub fn mermaid_script() -> Option<Vec<u8>> {
    first_verified(&mermaid_candidates(), MERMAID_SHA256)
}

/// The `integrity` value for the pinned CDN script (page.py: base64 of the SHA-256 bytes).
pub fn mermaid_integrity() -> Option<String> {
    use base64::Engine as _;
    let hex = MERMAID_SHA256.as_bytes();
    let bytes = hex
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
        .collect::<Option<Vec<u8>>>()?;
    Some(format!(
        "sha256-{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    ))
}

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

    #[test]
    fn a_local_copy_is_used_only_when_its_hash_matches() {
        let dir = tempfile::tempdir().unwrap();
        let wrong = dir.path().join("wrong.js");
        let right = dir.path().join("right.js");
        fs::write(&wrong, b"evil()").unwrap();
        fs::write(&right, b"hello").unwrap();
        let hello = sha256_hex(b"hello");
        let missing = dir.path().join("missing.js");
        assert_eq!(first_verified(std::slice::from_ref(&wrong), &hello), None);
        assert_eq!(
            first_verified(&[missing, wrong.clone(), right], &hello),
            Some(b"hello".to_vec())
        );
        // The pinned hash never matches a tampered copy.
        assert_eq!(first_verified(&[wrong], MERMAID_SHA256), None);
    }

    #[test]
    fn integrity_is_the_pinned_hash_in_base64() {
        use base64::Engine as _;
        let value = mermaid_integrity().unwrap();
        let b64 = value.strip_prefix("sha256-").unwrap();
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(b64)
            .unwrap();
        let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hex, MERMAID_SHA256);
    }
}
