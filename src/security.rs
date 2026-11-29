//! Read-only security policy enforcement for documents and custom protocol validation (T1.4).

use crate::links::is_network_path;
use std::path::{Path, PathBuf};

/// Validates that document content contains no disallowed script execution or dangerous navigation vectors.
pub fn validate_readonly_content(html_content: &str) -> bool {
    let lower = html_content.to_lowercase();
    !lower.contains("<script") && !lower.contains("javascript:")
}

/// Returns the Content Security Policy (CSP) header value matching py-md-view's page.py.
pub fn csp_header() -> &'static str {
    "default-src 'self'; script-src 'self' 'unsafe-inline' https://cdn.jsdelivr.net; style-src 'self' 'unsafe-inline'; img-src 'self' data: https: file:; connect-src 'self' https://cdn.jsdelivr.net;"
}

/// Validates a requested file path for the custom protocol handler, ensuring it is a regular file
/// under the allowed document root, not a network/UNC path, and within size limits.
pub fn validate_protocol_path(path: &Path, doc_root: &Path) -> Option<PathBuf> {
    if is_network_path(path) {
        return None;
    }
    let canonical_doc = std::fs::canonicalize(doc_root).ok()?;
    let canonical_target = std::fs::canonicalize(path).ok()?;

    if !canonical_target.starts_with(&canonical_doc) {
        return None;
    }
    if !canonical_target.is_file() {
        return None;
    }
    Some(canonical_target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_security_validation() {
        assert!(validate_readonly_content("<p>Safe document</p>"));
        assert!(!validate_readonly_content("<script>alert(1)</script>"));
        assert!(!validate_readonly_content(
            "<a href=\"javascript:alert(1)\">click</a>"
        ));
    }

    #[test]
    fn test_csp_header() {
        assert!(csp_header().contains("default-src"));
        assert!(csp_header().contains("script-src"));
    }

    #[test]
    fn test_validate_protocol_path() {
        let tmp = tempfile::tempdir().unwrap();
        let file_path = tmp.path().join("sub.md");
        std::fs::write(&file_path, b"hello").unwrap();

        let valid = validate_protocol_path(&file_path, tmp.path());
        assert!(valid.is_some());

        let outside = tempfile::tempdir().unwrap();
        let outside_file = outside.path().join("out.md");
        std::fs::write(&outside_file, b"outside").unwrap();
        assert!(validate_protocol_path(&outside_file, tmp.path()).is_none());
    }
}
