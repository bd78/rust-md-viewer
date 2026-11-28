//! Document find and search matching.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchMatch {
    pub start: usize,
    pub end: usize,
}

/// Find all non-overlapping occurrences of query within text (case-insensitive byte ranges).
pub fn find_matches(text: &str, query: &str) -> Vec<SearchMatch> {
    if query.is_empty() || text.is_empty() {
        return Vec::new();
    }
    let text_lower = text.to_lowercase();
    let query_lower = query.to_lowercase();
    let mut matches = Vec::new();
    let mut byte_offset = 0;

    while let Some(pos) = text_lower[byte_offset..].find(&query_lower) {
        let abs_start = byte_offset + pos;
        let abs_end = abs_start + query_lower.len();
        matches.push(SearchMatch {
            start: abs_start,
            end: abs_end,
        });
        byte_offset = abs_start + query_lower.len().max(1);
    }

    matches
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_find_matches_case_insensitive() {
        let text = "hello world hello";
        let matches = find_matches(text, "hello");
        assert_eq!(matches.len(), 2);
        assert_eq!(matches[0], SearchMatch { start: 0, end: 5 });
        assert_eq!(matches[1], SearchMatch { start: 12, end: 17 });
    }

    #[test]
    fn test_find_matches_empty() {
        assert!(find_matches("", "test").is_empty());
        assert!(find_matches("text", "").is_empty());
        assert!(find_matches("text", "notfound").is_empty());
    }
}
