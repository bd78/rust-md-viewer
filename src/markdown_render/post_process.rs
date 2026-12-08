//! The last pass over the rendered HTML: task-list checkboxes, scripts removed, `<meta>` made
//! inert and `name` attributes renamed against DOM clobbering.

use regex::{Captures, Regex};
use std::sync::LazyLock;

fn is_tag_boundary(c: char) -> bool {
    " \t\n\x0C\r/>".contains(c)
}

static RAW_META: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"(?i)<meta").ok());

static NAMED_TAG: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?i)<(img|form|embed|iframe|object)").ok());

static TASK_ITEM: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"<li>(\s*)\[([ xX])\]\s+").ok());

static SCRIPT_TAG: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?si)<script[^>]*>.*?</script>").ok());

/// An opening `<script` left without its end tag would swallow the page's own configuration script.
static SCRIPT_OPEN: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"(?i)<script").ok());

pub(super) fn post_process(html: &str) -> String {
    let html = _task_lists(html);
    let html = SCRIPT_TAG
        .as_ref()
        .map(|re| re.replace_all(&html, "").into_owned())
        .unwrap_or(html);
    let html = SCRIPT_OPEN
        .as_ref()
        .map(|re| re.replace_all(&html, "&lt;script").into_owned())
        .unwrap_or(html);

    // RAW_META lookahead replacement logic
    let mut out = String::new();
    let mut last_pos = 0;
    if let Some(re) = RAW_META.as_ref() {
        for caps in re.captures_iter(&html) {
            if let Some(m) = caps.get(0) {
                out.push_str(&html[last_pos..m.start()]);

                let next_char = html[m.end()..].chars().next().unwrap_or(' ');
                if is_tag_boundary(next_char) {
                    out.push_str("<meta http-equiv=\"\"");
                } else {
                    out.push_str(m.as_str());
                }
                last_pos = m.end();
            }
        }
    }
    out.push_str(&html[last_pos..]);

    _unname_tags(&out)
}

fn _task_lists(html: &str) -> String {
    TASK_ITEM
        .as_ref()
        .map(|re| {
            re.replace_all(html, |caps: &Captures| {
                let checked = if caps.get(2).is_some_and(|m| m.as_str() == " ") {
                    ""
                } else {
                    " checked"
                };
                // The whitespace before `[ ]` is dropped, as in py-md-view.
                format!("<li class=\"task-item\"><input type=\"checkbox\" disabled{checked}> ")
            })
        })
        .unwrap_or(std::borrow::Cow::Borrowed(html))
        .into_owned()
}

/// Rename `name` (and `id` for `<object>`) attributes to `data-mdv-*`
/// on security-sensitive tags, preventing DOM clobbering.
/// Uses byte offsets throughout (O(N)); skips matches inside already-consumed regions.
fn _unname_tags(html_text: &str) -> String {
    let bytes = html_text.as_bytes();
    let len = bytes.len();
    let mut out = String::new();
    // Byte offset up to which input has been consumed.
    let mut pos: usize = 0;

    if let Some(re) = NAMED_TAG.as_ref() {
        for caps in re.captures_iter(html_text) {
            let Some(m) = caps.get(0) else { continue };

            // Skip matches that start inside already-consumed text (nested tags in attributes).
            if m.start() < pos {
                continue;
            }

            let m_end = m.end(); // byte offset just past the tag name

            // Boundary check: the char right after the tag name must be a tag boundary.
            let is_boundary = if m_end < len {
                // Tag names are ASCII so m_end is on a char boundary.
                let next_char = html_text[m_end..].chars().next().unwrap_or(' ');
                is_tag_boundary(next_char)
            } else {
                true
            };
            if !is_boundary {
                continue;
            }

            // Copy text from previous position up to (and including) the tag name.
            out.push_str(&html_text[pos..m_end]);

            let tag_name = caps
                .get(1)
                .map(|v| v.as_str().to_lowercase())
                .unwrap_or_default();
            let renamed: &[&str] = if tag_name == "object" {
                &["name", "id"]
            } else {
                &["name"]
            };

            let mut i = m_end;

            // Walk the attributes until we hit an unquoted `>` or end of input.
            // Quoted attribute values are consumed whole so `>` inside them is skipped.
            while i < len && bytes[i] != b'>' {
                let c = bytes[i];
                if b" \t\n\x0C\r/".contains(&c) {
                    out.push(c as char);
                    i += 1;
                    continue;
                }

                // Attribute name (ASCII).
                let mut j = i + 1;
                while j < len && !b" \t\n\x0C\r/>=\"".contains(&bytes[j]) {
                    j += 1;
                }
                let attr_name = &html_text[i..j];
                if renamed.contains(&attr_name.to_lowercase().as_str()) {
                    out.push_str("data-mdv-");
                }
                out.push_str(attr_name);
                i = j;

                // Optional whitespace then `=`.
                let mut k = i;
                while k < len && b" \t\n\x0C\r".contains(&bytes[k]) {
                    k += 1;
                }
                if k < len && bytes[k] == b'=' {
                    k += 1;
                    // Whitespace after `=`.
                    while k < len && b" \t\n\x0C\r".contains(&bytes[k]) {
                        k += 1;
                    }
                    if k < len && (bytes[k] == b'"' || bytes[k] == b'\'') {
                        let quote = bytes[k];
                        k += 1;
                        while k < len && bytes[k] != quote {
                            k += 1;
                        }
                        if k < len {
                            k += 1; // past closing quote
                        }
                    } else {
                        // Unquoted value.
                        while k < len && !b" \t\n\x0C\r>".contains(&bytes[k]) {
                            k += 1;
                        }
                    }
                    out.push_str(&html_text[i..k]);
                    i = k;
                }
            }
            // `i` is now on `>` or at end of input; leave `>` for the tail copy.
            pos = i;
        }
    }
    out.push_str(&html_text[pos..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_unname_tags() {
        let input = "<img name=\"foo\" src=\"bar.png\"><object id=\"obj\" name=\"objname\">";
        let expected =
            "<img data-mdv-name=\"foo\" src=\"bar.png\"><object data-mdv-id=\"obj\" data-mdv-name=\"objname\">";
        assert_eq!(_unname_tags(input), expected);
    }

    // Finding 4 regression: nested tags in attribute values must not panic or corrupt output.
    #[test]
    fn test_unname_tags_nested() {
        let input = r#"<img alt="<img>" src="x.png">"#;
        let result = _unname_tags(input);
        // The outer <img> is processed; the inner `<img>` inside quotes is data, not a tag.
        assert!(result.contains("src=\"x.png\""));
        // Must not panic and must produce valid output containing the closing `>`.
        assert!(result.ends_with('>'));
    }

    // Finding 1 regression: O(N) instead of O(N^2) -- no explicit timing, but the old code
    // used chars().count() per match; this exercises a long input to verify correctness.
    #[test]
    fn test_unname_tags_many_matches() {
        let input: String = (0..100)
            .map(|i| format!("<img name=\"n{}\" src=\"s{}.png\">", i, i))
            .collect();
        let result = _unname_tags(&input);
        assert_eq!(
            result.matches("data-mdv-name").count(),
            100,
            "all 100 name attrs should be renamed"
        );
    }

    // Finding 3 regression: multiline script tags must be removed.
    #[test]
    fn test_script_tag_multiline() {
        let input =
            "<p>hello</p><script type=\"text/javascript\">\nalert('xss');\n</script><p>world</p>";
        let result = post_process(input);
        assert!(
            !result.contains("<script"),
            "multiline script tag should be removed"
        );
        assert!(result.contains("<p>hello</p>"));
        assert!(result.contains("<p>world</p>"));
    }

    #[test]
    fn test_task_lists() {
        let input = "<li> [ ] task</li><li> [x] done</li>";
        let expected = "<li class=\"task-item\"><input type=\"checkbox\" disabled> task</li><li class=\"task-item\"><input type=\"checkbox\" disabled checked> done</li>";
        assert_eq!(_task_lists(input), expected);
    }
}
