//! Python-Markdown's md_in_html, block mode: the content of a block-level raw HTML element
//! with `markdown="1"` (or `"block"`) is Markdown. The opening tag loses the attribute and
//! blank lines are put around the content, so pulldown-cmark reads it as Markdown blocks.
//!
//! shortcut: span mode (`markdown="span"`, or `markdown="1"` on `p`, `li`, `td`, headings…)
//! and opening tags split over several lines are left raw; upgrade if documents use them.

use super::{closes_fence, opens_fence, MAX_ADMONITION_DEPTH};
use regex::Regex;
use std::borrow::Cow;
use std::ops::Range;
use std::sync::LazyLock;

/// md_in_html's block-level tags that take block content (not its span or raw tags).
const BLOCK_TAGS: &[&str] = &[
    "article",
    "aside",
    "blockquote",
    "details",
    "div",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "header",
    "hgroup",
    "main",
    "nav",
    "section",
];

/// An opening tag at the start of a line: name, attributes, and what follows `>`.
static OPEN: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r#"^ {0,3}<([A-Za-z][A-Za-z0-9]*)((?:\s+[^\s>"'=]+(?:\s*=\s*(?:"[^"]*"|'[^']*'|[^\s>"']+))?)*)\s*>(.*)$"#).ok()
});

/// One attribute of an opening tag: its name and its value with quotes.
static ATTR: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r#"\s+([^\s>"'=]+)(?:\s*=\s*("[^"]*"|'[^']*'|[^\s>"']+))?"#).ok());

pub(super) fn apply(text: &str) -> Cow<'_, str> {
    if !text.to_ascii_lowercase().contains("markdown") {
        return Cow::Borrowed(text);
    }
    let lines: Vec<&str> = text.lines().collect();
    let mut out = String::with_capacity(text.len() + 16);
    rewrite(&lines, 0, &mut out);
    Cow::Owned(out)
}

fn rewrite(lines: &[&str], depth: usize, out: &mut String) {
    let mut fence: Option<(char, usize)> = None;
    let mut i = 0;
    while let Some(&line) = lines.get(i) {
        i += 1;
        if let Some((ch, len)) = fence {
            if closes_fence(line, ch, len) {
                fence = None;
            }
        } else if let Some(open) = opens_fence(line) {
            fence = Some(open);
        } else if let Some((tag, attrs, first)) =
            block_open(line).filter(|_| depth < MAX_ADMONITION_DEPTH)
        {
            // The content runs to the matching end tag, or to the end of the text.
            let mut inner: Vec<String> = Vec::new();
            let mut after: Option<String> = None;
            let mut nesting = 1usize;
            let mut inner_fence: Option<(char, usize)> = None;
            let mut candidates = std::iter::once(first.to_string())
                .chain(lines.iter().skip(i).map(|l| l.to_string()));
            let mut used = 0;
            for candidate in candidates.by_ref() {
                used += 1;
                if let Some((ch, len)) = inner_fence {
                    if closes_fence(&candidate, ch, len) {
                        inner_fence = None;
                    }
                    inner.push(candidate);
                    continue;
                }
                if let Some(open) = opens_fence(&candidate) {
                    inner_fence = Some(open);
                    inner.push(candidate);
                    continue;
                }
                match end_of(&candidate, &tag, &mut nesting) {
                    Some((before, rest)) => {
                        inner.push(before.to_string());
                        after = Some(rest.to_string());
                        break;
                    }
                    None => inner.push(candidate),
                }
            }
            i += used - 1;
            let inner: Vec<&str> = inner.iter().map(String::as_str).collect();
            out.push_str(&format!("<{tag}{attrs}>\n\n"));
            rewrite(&inner, depth + 1, out);
            // A blank line ends the raw HTML block, so the Markdown after it is not part of it.
            out.push_str(&format!("\n</{tag}>\n\n"));
            // Text after the end tag is a block of its own, as in Python.
            if let Some(after) = after.filter(|a| !a.trim().is_empty()) {
                out.push('\n');
                out.push_str(&after);
                out.push('\n');
            }
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
}

/// A block tag opening with `markdown="1"`: its lower-case name, the other attributes, and
/// the text after `>`.
fn block_open(line: &str) -> Option<(String, String, &str)> {
    let caps = OPEN.as_ref()?.captures(line)?;
    let tag = caps.get(1)?.as_str().to_ascii_lowercase();
    if !BLOCK_TAGS.contains(&tag.as_str()) {
        return None;
    }
    let attrs = caps.get(2).map_or("", |m| m.as_str());
    let found = markdown_attr(attrs)?;
    let kept = format!("{}{}", attrs.get(..found.start)?, attrs.get(found.end..)?);
    Some((
        tag,
        kept.trim_end().to_string(),
        caps.get(3).map_or("", |m| m.as_str()),
    ))
}

/// The `markdown` attribute when it asks for block content (`1`, `block`, or no value).
/// Only an attribute name counts, so the text of another attribute's value never does.
fn markdown_attr(attrs: &str) -> Option<Range<usize>> {
    let re = ATTR.as_ref()?;
    for caps in re.captures_iter(attrs) {
        if !caps[1].eq_ignore_ascii_case("markdown") {
            continue;
        }
        let value = caps
            .get(2)
            .map_or("1", |v| v.as_str().trim_matches(|c| c == '"' || c == '\''));
        return matches!(value, "1" | "block")
            .then(|| caps.get(0).map(|m| m.range()))
            .flatten();
    }
    None
}

/// Counts `<tag` and `</tag>` in `line` from `nesting`; at the end tag that closes the
/// element, the text before and after it. Other tags are skipped whole, so text inside their
/// quoted attributes is never read as a tag.
fn end_of<'a>(line: &'a str, tag: &str, nesting: &mut usize) -> Option<(&'a str, &'a str)> {
    let lower = line.to_ascii_lowercase();
    let open = format!("<{tag}");
    let close = format!("</{tag}");
    let mut pos = 0;
    while let Some(found) = lower.get(pos..).and_then(|rest| rest.find('<')) {
        let at = pos + found;
        let rest = lower.get(at..).unwrap_or("");
        let boundary = |n: usize| {
            rest.get(n..)
                .and_then(|r| r.chars().next())
                .is_none_or(|c| c.is_whitespace() || c == '>' || c == '/')
        };
        if rest.starts_with(&close) && boundary(close.len()) {
            *nesting = nesting.saturating_sub(1);
            if *nesting == 0 {
                let end = rest.find('>').map_or(line.len(), |gt| at + gt + 1);
                return Some((line.get(..at)?, line.get(end..)?));
            }
        } else if rest.starts_with(&open) && boundary(open.len()) {
            *nesting += 1;
        }
        let starts_tag = rest
            .as_bytes()
            .get(1)
            .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'/' || *b == b'!');
        pos = match (starts_tag, tag_end(line, at)) {
            (true, Some(end)) => end,
            _ => at + 1,
        };
    }
    None
}

/// The byte after the `>` that closes the tag starting at `at`, skipping `>` inside quotes.
fn tag_end(line: &str, at: usize) -> Option<usize> {
    let mut quote = None;
    for (n, &b) in line.as_bytes().iter().enumerate().skip(at + 1) {
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'>' => return Some(n + 1),
            None => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::apply;

    #[test]
    fn a_valueless_markdown_attribute_means_block_markdown() {
        let out = apply("<div markdown>\n**x**\n</div>\n");
        assert!(out.starts_with("<div>\n\n"), "{out}");
        assert!(!out.contains("markdown"), "{out}");
        assert!(apply("<div markdown=\"0\">\n**x**\n</div>\n").contains("markdown=\"0\""));
    }

    #[test]
    fn markdown_inside_another_attributes_value_is_not_the_attribute() {
        let text = "<div title='show markdown=\"1\" here'>\n**x**\n</div>\n";
        assert_eq!(apply(text), text);
    }

    #[test]
    fn a_closing_tag_inside_a_quoted_attribute_does_not_end_the_block() {
        let out = apply("<div markdown=\"1\">\n<span title=\"</div>\">x</span>\n</div>\n");
        assert!(out.contains("<span title=\"</div>\">x</span>"), "{out}");
        assert!(out.ends_with("\n</div>\n\n"), "{out}");
    }

    #[test]
    fn a_heading_after_the_end_tag_is_not_raw_html() {
        let out = apply("<div markdown=\"1\">\nx\n</div>\n# Outside\n");
        assert!(out.contains("</div>\n\n# Outside"), "{out}");
    }
}
