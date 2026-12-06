//! Finding, downloading, SHA-256 verification and caching of mermaid.js (mermaid_assets.py).

use sha2::{Digest, Sha256};
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::config::{assets_dir, APP_NAME, MERMAID_CDN, MERMAID_SHA256, MERMAID_VERSION};

/// Maximum expected size for mermaid.min.js (about 3 MB).
const MAX_ASSET_BYTES: u64 = 5 * 1024 * 1024;

/// Where a local mermaid.min.js may be, in mermaid_assets.py's `find_mermaid` order: a copy
/// shipped next to the program wins over the user cache (named by version).
fn mermaid_candidates() -> Vec<PathBuf> {
    let vendored = std::env::current_exe().ok().and_then(|exe| {
        exe.parent()
            .map(|d| d.join("assets").join("mermaid.min.js"))
    });
    vendored.into_iter().chain([cached_path()]).collect()
}

/// The user-cache copy, named by version so an older, unchecked one never counts.
fn cached_path() -> PathBuf {
    assets_dir().join(format!("mermaid-{MERMAID_VERSION}.min.js"))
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

/// How long a whole download may take: cli.py gives `--fetch-assets` 60 s and the launch
/// download 30 s.
pub const FETCH_TIMEOUT: Duration = Duration::from_secs(60);
pub const BACKGROUND_FETCH_TIMEOUT: Duration = Duration::from_secs(30);
/// Redirects followed; jsDelivr answers directly, so a few are plenty.
const MAX_REDIRECTS: u32 = 5;

/// GETs `url` over https only (redirects too), at most MAX_ASSET_BYTES.
fn download(url: &str, timeout: Duration) -> io::Result<Vec<u8>> {
    let agent = ureq::AgentBuilder::new()
        .https_only(true)
        .redirects(MAX_REDIRECTS)
        .timeout(timeout)
        .user_agent(&format!("{APP_NAME}/{}", env!("CARGO_PKG_VERSION")))
        .build();
    let response = agent.get(url).call().map_err(io::Error::other)?;
    read_at_most(response.into_reader(), MAX_ASSET_BYTES)
}

/// All of `reader`, or an error past `max` bytes: a cut file would only fail the hash later.
fn read_at_most(reader: impl Read, max: u64) -> io::Result<Vec<u8>> {
    let mut data = Vec::new();
    reader.take(max.saturating_add(1)).read_to_end(&mut data)?;
    if data.len() as u64 > max {
        return Err(io::Error::other(format!("larger than {max} bytes")));
    }
    Ok(data)
}

/// Checks `data` against `sha256` and puts it at `target` through a temporary file, so
/// `target` is either the old file or the whole new one, never a partial one.
fn store(target: &Path, data: &[u8], sha256: &str) -> io::Result<()> {
    if !sha256_hex(data).eq_ignore_ascii_case(sha256) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("checksum mismatch for mermaid {MERMAID_VERSION}"),
        ));
    }
    if let Some(dir) = target.parent() {
        fs::create_dir_all(dir)?;
    }
    // Per process: two launches downloading at once must not write the same file.
    let tmp = target.with_extension(format!("{}.part", std::process::id()));
    let written = fs::write(&tmp, data).and_then(|()| fs::rename(&tmp, target));
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written
}

/// mermaid_assets.py's `fetch_mermaid` with its inputs given: unless `force`, a verified copy
/// among `candidates` is enough; otherwise `fetch` the bytes and store them at `target`.
/// Progress and errors go to `log` (Python's stderr; nothing when quiet).
fn fetch_to(
    candidates: &[PathBuf],
    target: &Path,
    sha256: &str,
    force: bool,
    log: &mut dyn FnMut(&str),
    fetch: impl FnOnce() -> io::Result<Vec<u8>>,
) -> bool {
    if !force && first_verified(candidates, sha256).is_some() {
        return true;
    }
    log(&format!("Downloading mermaid.js from {MERMAID_CDN} ..."));
    match fetch().and_then(|data| store(target, &data, sha256).map(|()| data.len())) {
        Ok(len) => {
            log(&format!(
                "Saved {} ({:.1} MB)",
                target
                    .file_name()
                    .unwrap_or(target.as_os_str())
                    .to_string_lossy(),
                len as f64 / 1e6
            ));
            true
        }
        Err(e) => {
            log(&format!("Could not download mermaid.js: {e}"));
            false
        }
    }
}

/// Downloads the pinned mermaid.js into the user cache unless a verified copy exists (or
/// `force`). Whether a verified copy is there now. Blocks: never call it on the UI thread.
pub fn fetch_mermaid(force: bool, timeout: Duration, log: &mut dyn FnMut(&str)) -> bool {
    fetch_to(
        &mermaid_candidates(),
        &cached_path(),
        MERMAID_SHA256,
        force,
        log,
        || download(MERMAID_CDN, timeout),
    )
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

    fn quiet() -> impl FnMut(&str) {
        |_: &str| {}
    }

    #[test]
    fn a_download_is_saved_only_when_its_hash_matches_and_never_in_part() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("sub").join("mermaid-x.min.js");
        let hello = sha256_hex(b"hello");
        let mut lines = Vec::new();
        let mut log = |l: &str| lines.push(l.to_string());
        assert!(!fetch_to(&[], &target, &hello, false, &mut log, || Ok(
            b"evil()".to_vec()
        )));
        assert!(
            lines.last().unwrap().contains("checksum mismatch"),
            "{lines:?}"
        );
        // A failed fetch, too, leaves nothing behind: no target, no temporary file.
        assert!(!fetch_to(&[], &target, &hello, false, &mut quiet(), || {
            Err(io::Error::other("offline"))
        }));
        let left = |d: &Path| fs::read_dir(d).map_or(0, |r| r.count());
        assert_eq!(left(&dir.path().join("sub")), 0);

        assert!(fetch_to(&[], &target, &hello, false, &mut quiet(), || Ok(
            b"hello".to_vec()
        )));
        assert_eq!(fs::read(&target).unwrap(), b"hello");
        assert_eq!(left(&dir.path().join("sub")), 1);
    }

    #[test]
    fn a_verified_copy_is_kept_unless_forced() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("mermaid-x.min.js");
        fs::write(&target, b"hello").unwrap();
        let hello = sha256_hex(b"hello");
        let candidates = [target.clone()];
        let mut fetched = false;
        assert!(fetch_to(
            &candidates,
            &target,
            &hello,
            false,
            &mut quiet(),
            || {
                fetched = true;
                Ok(Vec::new())
            }
        ));
        assert!(!fetched, "a cache hit downloads nothing");
        // --force downloads again; a bad download keeps the good copy.
        assert!(!fetch_to(
            &candidates,
            &target,
            &hello,
            true,
            &mut quiet(),
            || { Ok(b"evil()".to_vec()) }
        ));
        assert_eq!(fs::read(&target).unwrap(), b"hello");
        let other = sha256_hex(b"new");
        fs::write(&target, b"tampered").unwrap();
        assert!(fetch_to(
            &candidates,
            &target,
            &other,
            true,
            &mut quiet(),
            || Ok(b"new".to_vec())
        ));
        assert_eq!(fs::read(&target).unwrap(), b"new");
    }

    #[test]
    fn a_download_past_the_cap_is_refused() {
        assert_eq!(read_at_most(&b"12345"[..], 5).unwrap(), b"12345");
        assert!(read_at_most(&b"123456"[..], 5).is_err());
    }

    #[test]
    fn downloads_are_https_only() {
        // A plain-http server on this machine: refused before any connection is made.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/mermaid.min.js", listener.local_addr().unwrap());
        let err = download(&url, Duration::from_secs(2)).unwrap_err();
        assert!(err.to_string().contains("https"), "{err}");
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
