//! Read-only security policy enforcement for documents.

/// Validates that document content contains no disallowed script execution or dangerous navigation vectors.
pub fn validate_readonly_content(html_content: &str) -> bool {
    let lower = html_content.to_lowercase();
    !lower.contains("<script") && !lower.contains("javascript:")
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
}
