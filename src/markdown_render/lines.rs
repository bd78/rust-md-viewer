//! Recognisers for single source lines: list items, indented bodies, block quotes, code
//! fences and raw HTML blocks.

use regex::Regex;
use std::sync::LazyLock;

/// A list item's marker and the space after it. Python-Markdown has no `1)` marker.
pub(super) static LIST_ITEM: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^ {0,3}(?:[-*+]|[0-9]{1,9}\.)(?:[ \t]+|$)").ok());

/// Admonitions, block quotes and list items nested deeper than this stay text.
pub(super) const MAX_ADMONITION_DEPTH: usize = 16;

/// Where a list item's content starts, given its `LIST_ITEM` match. CommonMark: 1 to 4
/// spaces after the marker, else the content starts one space after it.
pub(super) fn content_column(item: &str) -> usize {
    let marker = item.trim_end().len();
    let gap = item.len() - marker;
    if (1..=4).contains(&gap) && !item.contains('\t') {
        item.len()
    } else {
        marker + 1
    }
}

/// The removed indent of an admonition body line: 4 columns, a tab counting to the next stop.
pub(super) fn dedent(line: &str) -> Option<&str> {
    let mut col = 0;
    for (i, c) in line.char_indices() {
        if col >= 4 {
            return line.get(i..);
        }
        match c {
            ' ' => col += 1,
            '\t' => col = (col / 4 + 1) * 4,
            _ => return None,
        }
    }
    (col >= 4).then_some("")
}

/// A block quote line without its `>` and the one space after it.
pub(super) fn quote_content(line: &str) -> Option<&str> {
    let rest = line.trim_start_matches(' ');
    let rest = rest
        .strip_prefix('>')
        .filter(|_| line.len() - rest.len() <= 3)?;
    Some(rest.strip_prefix(' ').unwrap_or(rest))
}

/// A CommonMark code fence opening: up to 3 spaces, then 3+ backticks or tildes.
pub(super) fn opens_fence(line: &str) -> Option<(char, usize)> {
    let rest = line.strip_prefix("   ").or_else(|| line.strip_prefix("  "));
    let rest = rest.or_else(|| line.strip_prefix(' ')).unwrap_or(line);
    let ch = rest.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let len = rest.chars().take_while(|&c| c == ch).count();
    let info = rest.get(len..).unwrap_or("");
    (len >= 3 && !(ch == '`' && info.contains('`'))).then_some((ch, len))
}

pub(super) fn closes_fence(line: &str, ch: char, len: usize) -> bool {
    let rest = line.trim_start_matches(' ');
    line.len() - rest.len() <= 3
        && rest.chars().take_while(|&c| c == ch).count() >= len
        // Only spaces and tabs may follow (CommonMark), not other Unicode spaces.
        && rest.trim_start_matches(ch).trim_matches([' ', '\t']).is_empty()
}

/// The end markers of the CommonMark raw HTML block (types 1 to 5) that `line` starts, if
/// any. Its lines are raw HTML, as Python-Markdown's stash keeps them: nothing is rewritten.
pub(super) fn opens_html_block(line: &str) -> Option<&'static [&'static str]> {
    let rest = line.trim_start_matches(' ');
    if line.len() - rest.len() > 3 {
        return None;
    }
    let head: Vec<u8> = rest
        .bytes()
        .take(10)
        .map(|b| b.to_ascii_lowercase())
        .collect();
    let after_tag = |tag: &str| {
        let after = head.strip_prefix(b"<")?.strip_prefix(tag.as_bytes())?;
        matches!(after.first(), None | Some(b' ' | b'\t' | b'>')).then_some(())
    };
    if ["pre", "script", "style", "textarea"]
        .iter()
        .any(|t| after_tag(t).is_some())
    {
        Some(&["</pre>", "</script>", "</style>", "</textarea>"])
    } else if head.starts_with(b"<!--") {
        Some(&["-->"])
    } else if head.starts_with(b"<?") {
        Some(&["?>"])
    } else if rest.starts_with("<![CDATA[") {
        // Upper case only, unlike the tag names above (CommonMark).
        Some(&["]]>"])
    } else if head.get(..2) == Some(b"<!") && head.get(2).is_some_and(u8::is_ascii_alphabetic) {
        Some(&[">"])
    } else {
        None
    }
}

pub(super) fn ends_html_block(line: &str, ends: &[&str]) -> bool {
    let line = line.to_ascii_lowercase();
    ends.iter().any(|end| line.contains(end))
}
