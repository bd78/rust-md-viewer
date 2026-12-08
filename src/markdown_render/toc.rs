//! toc.py's heading names and ids.

use pulldown_cmark::{Event, Tag, TagEnd};
use std::collections::{HashMap, HashSet};

/// toc.py's name for a heading whose content is the inline events `inner`.
pub(super) fn inline_name(inner: Vec<Event>) -> String {
    let level = pulldown_cmark::HeadingLevel::H1;
    let start = Tag::Heading {
        level,
        id: None,
        classes: Vec::new(),
        attrs: Vec::new(),
    };
    let events: Vec<Event> = std::iter::once(Event::Start(start))
        .chain(inner)
        .chain(std::iter::once(Event::End(TagEnd::Heading(level))))
        .collect();
    heading_names(&events, &events).concat()
}

/// The plain text of each heading, in order, as toc.py reads it: text and code, not tags,
/// footnote references or image alt text. `events` are after attr_list, which removes the
/// attribute lists and turns a code span with attributes into HTML; `before` is the same
/// stream before it ran, which still has that code text.
pub(super) fn heading_names(events: &[Event], before: &[Event]) -> Vec<String> {
    let mut names = Vec::new();
    let mut current: Option<String> = None;
    let mut image_depth = 0u32;
    for (event, original) in events.iter().zip(before) {
        match event {
            Event::Start(Tag::Heading { .. }) => {
                current = Some(String::new());
                image_depth = 0;
            }
            Event::End(TagEnd::Heading(_)) => names.extend(current.take()),
            _ => {
                let Some(name) = current.as_mut() else {
                    continue;
                };
                match (event, original) {
                    (Event::Text(t), _) if image_depth == 0 => name.push_str(t),
                    (Event::Code(t), _) | (Event::InlineHtml(_), Event::Code(t))
                        if image_depth == 0 =>
                    {
                        name.push_str(t);
                    }
                    (Event::SoftBreak | Event::HardBreak, _) => name.push(' '),
                    (Event::Start(Tag::Image { .. }), _) => {
                        image_depth = image_depth.saturating_add(1);
                    }
                    (Event::End(TagEnd::Image), _) => {
                        image_depth = image_depth.saturating_sub(1);
                    }
                    _ => {}
                }
            }
        }
    }
    names
}

/// Python's `str.isspace` for the characters that matter here (it adds U+001C..U+001F).
fn is_py_space(c: char) -> bool {
    c.is_whitespace() || ('\x1c'..='\x1f').contains(&c)
}

/// toc.py's `strip_tags` ends with `' '.join(text.split())`.
pub(super) fn collapse_whitespace(text: &str) -> String {
    text.split(is_py_space)
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Python-Markdown's `toc.slugify(value, "-")` (unicode off): NFKD, drop non-ASCII, keep
/// `[\w\s-]`, strip, lower-case, then each run of `-` and whitespace becomes one `-`.
pub(super) fn slugify(value: &str) -> String {
    let nfkd = icu_normalizer::DecomposingNormalizerBorrowed::new_nfkd();
    let kept: String = nfkd
        .normalize_iter(value.chars())
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-') || is_py_space(*c))
        .collect();
    let mut slug = String::with_capacity(kept.len());
    let mut in_run = false;
    for c in kept.trim_matches(is_py_space).chars() {
        if c == '-' || is_py_space(c) {
            if !in_run {
                slug.push('-');
            }
            in_run = true;
        } else {
            slug.push(c.to_ascii_lowercase());
            in_run = false;
        }
    }
    slug
}

/// Python-Markdown's `toc.unique`: a taken or empty id gets `_1`, `_2`…, and an id that
/// already ends in `_N` counts on from N. `counters` remembers, per base, the highest N
/// known taken, so many equal headings stay linear, exactly as Python's cache does.
pub(super) fn unique_id(
    id: String,
    ids: &mut HashSet<String>,
    counters: &mut HashMap<String, u64>,
) -> String {
    if !id.is_empty() && !ids.contains(&id) {
        ids.insert(id.clone());
        return id;
    }
    // `^(.*)_([0-9]+)$`. shortcut: a suffix past u64::MAX / 2 counts as no suffix (Python's
    // ints are unbounded), only hit by absurd headings; upgrade if one ever matters.
    let (base, mut count) = match id.rsplit_once('_') {
        Some((base, digits))
            if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) =>
        {
            match digits.parse::<u64>() {
                Ok(n) if n < u64::MAX / 2 => (base.to_string(), n),
                _ => (id.clone(), 0),
            }
        }
        _ => (id.clone(), 0),
    };
    let known = counters.get(&base).copied().unwrap_or(0);
    let skip = count <= known || id == format!("{base}_{}", known.saturating_add(1));
    if skip {
        count = count.max(known);
    }
    count = count.saturating_add(1);
    while ids.contains(&format!("{base}_{count}")) {
        count = count.saturating_add(1);
    }
    let id = format!("{base}_{count}");
    if skip {
        counters.insert(base, count);
    }
    ids.insert(id.clone());
    id
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugify_handles_python_whitespace_and_control_characters() {
        assert_eq!(slugify("\x1cA\tB\x1f"), "a-b");
        assert_eq!(slugify(""), "");
        assert_eq!(collapse_whitespace(" a \n b "), "a b");
    }

    #[test]
    fn unique_id_survives_huge_suffixes() {
        let mut ids = HashSet::from(["x_99999999999999999999999".to_string()]);
        let id = unique_id(
            "x_99999999999999999999999".into(),
            &mut ids,
            &mut HashMap::new(),
        );
        assert_eq!(id, "x_99999999999999999999999_1");
    }
}
