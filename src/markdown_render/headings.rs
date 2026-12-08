//! Python-Markdown's heading rules, rewritten in the source so pulldown-cmark reads `#` and
//! setext headings the same way.

use super::options;
use pulldown_cmark::{Event, Parser, Tag, TagEnd};

/// What to insert, and where, in a line that starts with `#` so CommonMark reads it as
/// Python-Markdown's hashheader does: a space after `#` to `######` when none follows them
/// (`#Heading`, `#!`; more than six, `#######x`, is an `h6` of `#x`), and before the closing
/// hashes. Python-Markdown drops the `#` run that ends the line whatever comes before it
/// (`# Heading#`; a `\#` stays), and keeps it as text when spaces follow it (`# Heading # `),
/// where CommonMark needs a space before the run and allows spaces after it: a space or a `\`
/// makes the two agree.
fn heading_edits(text: &str) -> [Option<(usize, char)>; 2] {
    let line = text.split('\n').next().unwrap_or_default();
    let line = line.strip_suffix('\r').unwrap_or(line);
    let level = line.bytes().take_while(|&b| b == b'#').count().min(6);
    if level == 0 {
        return [None, None];
    }
    let open = line
        .as_bytes()
        .get(level)
        .filter(|b| !matches!(b, b' ' | b'\t'))
        .map(|_| (level, ' '));
    let body = line.get(level..).unwrap_or_default();
    let trimmed = body.trim_end_matches([' ', '\t']);
    let spaced = trimmed.len() < body.len();
    let mut start = level + trimmed.trim_end_matches('#').len();
    let before = line.get(..start).unwrap_or_default();
    // An odd run of backslashes escapes the first `#`.
    if (before.len() - before.trim_end_matches('\\').len()) % 2 == 1 {
        start += 1;
    }
    let after_space = start == level || before.ends_with([' ', '\t']);
    let close = match (start < level + trimmed.len(), spaced, after_space) {
        (true, false, false) => Some((start, ' ')),
        (true, true, true) => Some((start, '\\')),
        _ => None,
    };
    [open, close]
}

/// Python-Markdown reads a line starting with `#` as a heading with or without a space
/// after the hashes, even inside a paragraph; CommonMark needs the space. It is added to
/// such lines, and the closing hashes are read as Python-Markdown does (`heading_edits`),
/// outside the code blocks, raw HTML blocks and tables pulldown-cmark finds, so those stay
/// as written. Paragraph lines inside block quotes and list items are read too, where
/// Python-Markdown reads them (`container_heading`).
pub(super) fn hash_headings(text: &str) -> std::borrow::Cow<'_, str> {
    // The byte offsets where a character is inserted.
    let mut edits: Vec<(usize, char)> = std::iter::once(0)
        .chain(text.match_indices('\n').map(|(i, _)| i + 1))
        .flat_map(|i| {
            heading_edits(text.get(i..).unwrap_or_default())
                .into_iter()
                .flatten()
                .map(move |(at, c)| (i + at, c))
        })
        .collect();
    let nested = text.lines().any(|line| {
        let inner =
            line.trim_start_matches(|c: char| " \t>-*+.:".contains(c) || c.is_ascii_digit());
        !line.starts_with('#') && (inner.starts_with('#') || inner.starts_with("[^"))
    });
    if edits.is_empty() && !nested {
        return std::borrow::Cow::Borrowed(text);
    }
    // Code, raw HTML and tables (which tables.py reads before hashheader) are kept.
    let mut kept = Vec::new();
    // The open containers, outermost first.
    let mut containers = Vec::new();
    // Where the first line of the paragraph being read starts, whether the last event ended
    // one of its lines, and whether it opened a list item or a definition.
    let mut paragraph = None;
    let mut after_break = false;
    let mut after_item = false;
    for (event, range) in Parser::new_ext(text, options()).into_offset_iter() {
        let at = range.start;
        let inline = match &event {
            Event::Start(tag) => matches!(
                tag,
                Tag::Emphasis
                    | Tag::Strong
                    | Tag::Strikethrough
                    | Tag::Link { .. }
                    | Tag::Image { .. }
            ),
            Event::End(tag) => matches!(
                tag,
                TagEnd::Emphasis
                    | TagEnd::Strong
                    | TagEnd::Strikethrough
                    | TagEnd::Link
                    | TagEnd::Image
            ),
            Event::Rule | Event::Html(_) => false,
            _ => true,
        };
        // pulldown-cmark's headings are read too: their closing hashes, and a setext
        // heading's lines, which Python-Markdown reads for `#` first. A tight item's text
        // has no paragraph around it.
        let opens = matches!(event, Event::Start(Tag::Paragraph | Tag::Heading { .. }))
            || (inline && after_item);
        if !inline {
            paragraph = None;
        }
        if opens || (after_break && paragraph.is_some()) {
            let line = text
                .get(..at)
                .and_then(|before| before.rfind('\n'))
                .map_or(0, |i| i + 1);
            let first = *paragraph.get_or_insert(line);
            if container_heading(text, at, line, &containers, first) {
                let line = heading_edits(text.get(at..).unwrap_or_default());
                edits.extend(line.into_iter().flatten().map(|(i, c)| (at + i, c)));
            }
        }
        after_item = matches!(
            event,
            Event::Start(Tag::Item | Tag::DefinitionListDefinition)
        );
        after_break = paragraph.is_some() && matches!(event, Event::SoftBreak | Event::HardBreak);
        match event {
            Event::Start(Tag::CodeBlock(_) | Tag::HtmlBlock | Tag::Table(_)) => kept.push(range),
            Event::Start(Tag::BlockQuote(_)) => containers.push(Container::Quote),
            Event::Start(Tag::Item) => containers.push(Container::Item(at)),
            Event::Start(Tag::DefinitionListDefinition) => {
                containers.push(Container::Definition(at));
            }
            Event::Start(Tag::FootnoteDefinition(_)) => containers.push(Container::Footnote(at)),
            Event::End(
                TagEnd::BlockQuote(..)
                | TagEnd::Item
                | TagEnd::DefinitionListDefinition
                | TagEnd::FootnoteDefinition,
            ) => {
                containers.pop();
            }
            _ => {}
        }
    }
    edits.sort_by_key(|&(at, _)| at);
    let mut kept = kept.into_iter().peekable();
    let mut out = String::with_capacity(text.len() + 16);
    let mut copied = 0;
    // Both run in document order, and the kept blocks do not overlap.
    for (at, c) in edits {
        while kept.next_if(|r| r.end <= at).is_some() {}
        if kept.peek().is_some_and(|r| r.start < at) {
            continue;
        }
        if let Some(before) = text.get(copied..at) {
            out.push_str(before);
            out.push(c);
            copied = at;
        }
    }
    out.push_str(text.get(copied..).unwrap_or_default());
    std::borrow::Cow::Owned(out)
}

/// Whether Python-Markdown reads the paragraph line whose text starts at `at` for a `#`
/// heading: what comes before it on its line must be exactly what Python-Markdown strips for
/// each container pulldown-cmark found around it, outermost first (`containers`, see
/// `hash_headings`). A block quote strips `[ ]{0,3}>[ ]?`, so any of its lines is read, even
/// mid-paragraph. A list item strips its marker and the spaces after it on its first line, and
/// four spaces or a tab on its other lines, but the later lines of a paragraph that starts on
/// the marker line are the item's text (`- a` then `    #b`). A line with spaces left over is
/// not read (`- a`, a blank line, `  #b`, which ends the list there), nor one at column 0,
/// which `hash_headings` reads anyway. A definition (`: `) and a footnote definition (`[^1]:`)
/// strip their marker on their first line and four spaces or a tab on the others, and any of
/// their lines is read, as Python-Markdown parses their whole text as blocks.
/// `line_start` and `paragraph` are where the line and the paragraph's first line start.
fn container_heading(
    text: &str,
    at: usize,
    line_start: usize,
    containers: &[Container],
    paragraph: usize,
) -> bool {
    let mut rest = text.get(line_start..at).unwrap_or_default();
    if rest.is_empty() || containers.is_empty() {
        return false;
    }
    for container in containers {
        let stripped = match *container {
            Container::Quote => {
                let quote = rest.trim_start_matches(' ');
                (rest.len() - quote.len() <= 3)
                    .then_some(quote)
                    .and_then(|quote| quote.strip_prefix('>'))
                    .map(|quote| quote.strip_prefix(' ').unwrap_or(quote))
            }
            Container::Item(marker) if marker >= line_start => list_marker(rest),
            Container::Definition(marker) if marker >= line_start => definition_marker(rest),
            Container::Footnote(marker) if marker >= line_start => footnote_marker(rest),
            // A lazy line at column 0 of a block quote's text (`> - a` then `> #b`) ends the
            // item, as a line at column 0 of the document does.
            Container::Item(_) if rest.is_empty() => return true,
            Container::Item(_) | Container::Definition(_) | Container::Footnote(_) => Some(
                rest.strip_prefix("    ")
                    .or_else(|| rest.strip_prefix('\t'))
                    .unwrap_or(rest),
            ),
        };
        match stripped {
            Some(stripped) => rest = stripped,
            None => return false,
        }
    }
    let item_text =
        matches!(containers.last(), Some(Container::Item(marker)) if *marker >= paragraph);
    rest.is_empty() && (line_start == paragraph || !item_text)
}

/// A container `hash_headings` tracks, with the offset where pulldown-cmark starts it.
#[derive(Clone, Copy)]
enum Container {
    Quote,
    Item(usize),
    Definition(usize),
    Footnote(usize),
}

/// What is left of `line` after a definition marker Python-Markdown's def_list reads (up to
/// three spaces, `:`, then one to three spaces or a tab), or `None` when it does not start with one.
fn definition_marker(line: &str) -> Option<&str> {
    let marker = line.trim_start_matches(' ');
    let after = marker
        .strip_prefix(':')
        .filter(|_| line.len() - marker.len() <= 3)?;
    if let Some(rest) = after.strip_prefix('\t') {
        return Some(rest);
    }
    let rest = after.trim_start_matches(' ');
    (1..=3)
        .contains(&(after.len() - rest.len()))
        .then_some(rest)
}

/// What is left of `line` after a footnote definition's label (up to three spaces, `[^label]:`,
/// then any spaces or tabs), or `None` when it does not start with one.
fn footnote_marker(line: &str) -> Option<&str> {
    let label = line.trim_start_matches(' ');
    let after = label
        .strip_prefix("[^")
        .filter(|_| line.len() - label.len() <= 3)?;
    let (_, after) = after.split_once(']')?;
    Some(after.strip_prefix(':')?.trim_start_matches([' ', '\t']))
}

/// What is left of `line` after a list marker Python-Markdown reads (`-`, `*`, `+` or `1.`, up
/// to three spaces before it) and the spaces after it, or `None` when it does not start with one.
fn list_marker(line: &str) -> Option<&str> {
    let marker = line.trim_start_matches(' ');
    if line.len() - marker.len() > 3 {
        return None;
    }
    let digits = marker.len()
        - marker
            .trim_start_matches(|c: char| c.is_ascii_digit())
            .len();
    let after = match digits {
        0 => marker.strip_prefix(['-', '*', '+'])?,
        1..=9 => marker.get(digits..)?.strip_prefix('.')?,
        _ => return None,
    };
    let rest = after.trim_start_matches([' ', '\t']);
    (rest.len() < after.len()).then_some(rest)
}

/// Python-Markdown's setext heading is one line of text and its underline; under a paragraph of
/// several lines, `---` (three or more) is a thematic break after it and any other underline is
/// text in it. pulldown-cmark makes a heading of the whole paragraph, so such an underline is
/// rewritten: `***` for the break, which may end a paragraph, else escaped as `\===`.
pub(super) fn setext_paragraphs(text: &str) -> std::borrow::Cow<'_, str> {
    let underline = |line: &str| {
        let rest = line.trim_start_matches([' ', '\t', '>']).trim_end();
        !rest.is_empty() && (rest.bytes().all(|b| b == b'=') || rest.bytes().all(|b| b == b'-'))
    };
    if !text.lines().any(underline) {
        return std::borrow::Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len() + 16);
    let mut copied = 0;
    for (event, range) in Parser::new_ext(text, options()).into_offset_iter() {
        let Event::Start(Tag::Heading { .. }) = event else {
            continue;
        };
        let Some(block) = text.get(range.clone()) else {
            continue;
        };
        let block = block.trim_end_matches(['\r', '\n']);
        // An ATX heading or a one-line setext heading has at most one line break.
        let Some((head, line)) = block.rsplit_once('\n').filter(|(h, _)| h.contains('\n')) else {
            continue;
        };
        let at = range.start + head.len() + 1 + line.len()
            - line.trim_start_matches([' ', '\t', '>']).len();
        let run = text.get(at..).unwrap_or_default();
        let dashes = run.bytes().take_while(|&b| b == b'-').count();
        let (Some(before), true) = (text.get(copied..at), underline(line)) else {
            continue;
        };
        out.push_str(before);
        if dashes >= 3 {
            out.extend(std::iter::repeat_n('*', dashes));
            copied = at + dashes;
        } else {
            out.push('\\');
            copied = at;
        }
    }
    out.push_str(text.get(copied..).unwrap_or_default());
    std::borrow::Cow::Owned(out)
}
