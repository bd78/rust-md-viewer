//! Python-Markdown's list indentation, rewritten into a form pulldown-cmark reads the same
//! way: a list item's nested blocks need 4 spaces (a tab), so a marker indented 1 to 3
//! spaces is a sibling item, and a block indented less than 4 spaces after a blank line
//! ends the list. Nested blocks are re-indented to the item's content column. After parsing,
//! each item is made loose or tight on its own (`python_looseness`).

use super::lines::{
    closes_fence, content_column, dedent, ends_html_block, opens_fence, opens_html_block,
    LIST_ITEM, MAX_ADMONITION_DEPTH,
};
use pulldown_cmark::{Event, Tag, TagEnd};
use regex::Regex;
use std::borrow::Cow;
use std::ops::Range;
use std::sync::LazyLock;

/// Python-Markdown decides per item whether its text goes in a `<p>`, where pulldown-cmark
/// decides for a whole list. Python wraps an item's text when a blank line comes before the
/// item (not a list's first), before its next sibling, before one of its later blocks, or
/// before a later item of a list directly inside it (ListIndentProcessor wraps the item it adds
/// that block to). Every other item's first paragraph loses its `<p>`, and a tight item's text
/// that Python wraps gets one. `text` is the source the events were parsed from.
pub(super) fn python_looseness<'a>(
    text: &str,
    parsed: impl Iterator<Item = (Event<'a>, Range<usize>)>,
) -> Vec<Event<'a>> {
    enum Frame {
        Item { index: usize, children: usize },
        List { last: Option<usize> },
        Other,
    }
    let line_starts: Vec<usize> = std::iter::once(0)
        .chain(text.match_indices('\n').map(|(i, _)| i + 1))
        .collect();
    // Whether the line before the one holding `at` is blank, block quote markers aside.
    let blank_before = |at: usize| {
        let line = line_starts.partition_point(|&s| s <= at);
        let previous = line
            .checked_sub(2)
            .and_then(|i| line_starts.get(i..=i + 1))
            .and_then(|s| text.get(s.first().copied()?..s.last().copied()?));
        previous.is_some_and(|l| {
            l.trim_matches(|c: char| c.is_whitespace() || c == '>')
                .is_empty()
        })
    };
    let mut events = Vec::new();
    let mut wrap: Vec<bool> = Vec::new();
    let mut stack: Vec<Frame> = Vec::new();
    for (event, range) in parsed {
        let mut marked = Vec::new();
        if event == Event::Start(Tag::Item) {
            let index = wrap.len();
            wrap.push(false);
            let mut outer = stack.iter_mut().rev();
            if let Some(Frame::List { last }) = outer.next() {
                if let Some(prev) = last.replace(index).filter(|_| blank_before(range.start)) {
                    marked.extend([prev, index]);
                    if let Some(Frame::Item { index, .. }) = outer.next() {
                        marked.push(*index);
                    }
                }
            }
            stack.push(Frame::Item { index, children: 0 });
        } else if let Some(Frame::Item { index, children }) = stack.last_mut() {
            let block = match &event {
                Event::Start(tag) => !is_inline(tag),
                Event::Rule => true,
                _ => false,
            };
            if block && *children > 0 && blank_before(range.start) {
                marked.push(*index);
            }
            if !matches!(event, Event::End(_)) {
                *children += 1;
            }
        }
        for i in marked {
            if let Some(w) = wrap.get_mut(i) {
                *w = true;
            }
        }
        match &event {
            Event::Start(Tag::Item) => {}
            Event::Start(Tag::List(_)) => stack.push(Frame::List { last: None }),
            Event::Start(_) => stack.push(Frame::Other),
            Event::End(_) => {
                stack.pop();
            }
            _ => {}
        }
        events.push(event);
    }
    apply_looseness(events, &wrap)
}

fn is_inline(tag: &Tag) -> bool {
    matches!(
        tag,
        Tag::Emphasis | Tag::Strong | Tag::Strikethrough | Tag::Link { .. } | Tag::Image { .. }
    )
}

/// Unwraps the first paragraph of each item, or wraps the text it starts with, as `wrap` (in
/// item order) says.
fn apply_looseness<'a>(events: Vec<Event<'a>>, wrap: &[bool]) -> Vec<Event<'a>> {
    let mut out = Vec::with_capacity(events.len());
    let mut items = wrap.iter();
    let mut unwrapping = false;
    let mut wrapping = false;
    let mut iter = events.into_iter().peekable();
    while let Some(event) = iter.next() {
        let inline = match &event {
            Event::Start(tag) => is_inline(tag),
            Event::Rule | Event::End(TagEnd::Item) => false,
            _ => true,
        };
        if wrapping && !inline {
            out.push(Event::End(TagEnd::Paragraph));
            wrapping = false;
        }
        if unwrapping && event == Event::End(TagEnd::Paragraph) {
            unwrapping = false;
            continue;
        }
        let item = event == Event::Start(Tag::Item);
        out.push(event);
        if !item {
            continue;
        }
        let wanted = items.next().copied().unwrap_or(false);
        let text_follows = match iter.peek() {
            Some(Event::Start(tag)) => is_inline(tag),
            Some(Event::End(_) | Event::Rule | Event::Html(_)) | None => false,
            Some(_) => true,
        };
        if wanted && text_follows {
            out.push(Event::Start(Tag::Paragraph));
            wrapping = true;
        } else if !wanted && iter.next_if_eq(&Event::Start(Tag::Paragraph)).is_some() {
            unwrapping = true;
        }
    }
    out
}

/// CommonMark's `1)` ordered marker, which Python-Markdown reads as text.
static PAREN_ITEM: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^ {0,3}[0-9]{1,9}\)(?:[ \t]|$)").ok());

fn is_paren_item(line: &str) -> bool {
    PAREN_ITEM.as_ref().is_some_and(|re| re.is_match(line))
}

pub(super) fn python_indents(text: &str) -> Cow<'_, str> {
    let Some(re) = LIST_ITEM.as_ref() else {
        return Cow::Borrowed(text);
    };
    if !text.lines().any(|l| re.is_match(l) || is_paren_item(l)) {
        return Cow::Borrowed(text);
    }
    let lines: Vec<&str> = text.lines().collect();
    let mut out = String::with_capacity(text.len() + 16);
    rewrite(&lines, 0, false, &mut out);
    Cow::Owned(out)
}

/// A heading cannot continue a list item's paragraph, so it always ends the list.
pub(super) fn is_atx_heading(line: &str) -> bool {
    let hashes = line.bytes().take_while(|&b| b == b'#').count();
    (1..=6).contains(&hashes)
        && line
            .get(hashes..)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
}

fn rewrite(lines: &[&str], depth: usize, continues: bool, out: &mut String) {
    let push = |out: &mut String, line: &str| {
        out.push_str(line);
        out.push('\n');
    };
    let mut fence: Option<(char, usize)> = None;
    // The content column of the current list's last item and the list's marker (`-`, `*`,
    // `+`, or `.` for an ordered list), while in a list.
    let mut item: Option<(usize, char)> = None;
    // In a raw HTML block: the end markers of CommonMark's types 1 to 5, or `None` for one
    // that ends at a blank line.
    let mut html: Option<Option<&[&str]>> = None;
    let mut after_blank = true;
    // The last line was paragraph text; in a table, after its delimiter row.
    let mut para = false;
    let mut table = false;
    // `lines` go on an item's first paragraph: a list may start in it, until a blank line.
    let mut continues = continues;
    let mut i = 0;
    while let Some(&line) = lines.get(i) {
        i += 1;
        if let Some((ch, len)) = fence {
            if closes_fence(line, ch, len) {
                fence = None;
            }
            push(out, line);
            continue;
        }
        if let Some(ends) = html {
            // Raw HTML stays as written: a list marker in it is not escaped or rewritten.
            if ends.is_some() || !line.trim().is_empty() {
                if ends.is_some_and(|ends| ends_html_block(line, ends)) {
                    html = None;
                }
                push(out, line);
                continue;
            }
            html = None;
        }
        if line.trim().is_empty() {
            push(out, line);
            after_blank = true;
            (para, table, continues) = (false, false, false);
            continue;
        }
        if let Some(open) = opens_fence(line) {
            fence = Some(open);
            push(out, line);
            after_blank = false;
            para = false;
            continue;
        }
        let indented = dedent(line).is_some();
        if let Some((column, _)) = item.filter(|_| indented && depth < MAX_ADMONITION_DEPTH) {
            // The item's nested blocks: dedented by 4, read again, and set at its column.
            let mut end = i;
            for (j, l) in lines.iter().enumerate().skip(i) {
                if !l.trim().is_empty() && dedent(l).is_none() {
                    break;
                }
                if !l.trim().is_empty() {
                    end = j + 1;
                }
            }
            let inner: Vec<&str> = lines
                .get(i - 1..end)
                .unwrap_or_default()
                .iter()
                .map(|l| dedent(l).unwrap_or(""))
                .collect();
            let mut nested = String::new();
            rewrite(&inner, depth + 1, !after_blank, &mut nested);
            for l in nested.lines() {
                if !l.is_empty() {
                    out.extend(std::iter::repeat_n(' ', column));
                }
                push(out, l);
            }
            i = end;
            after_blank = false;
            para = false;
            continue;
        }
        if !indented && after_blank && starts_html(line) {
            let ends = opens_html_block(line);
            if !ends.is_some_and(|ends| ends_html_block(line, ends)) {
                html = Some(ends);
            }
            item = None;
            push(out, line);
            after_blank = false;
            para = false;
            continue;
        }
        let paren = !indented && is_paren_item(line);
        // Whether this line is paragraph text a list marker on the next line cannot interrupt.
        let mut text = false;
        let line = if indented {
            // Indented: the paragraph's continuation, or code.
            text = para;
            Cow::Borrowed(line)
        } else if let Some(m) = LIST_ITEM
            .as_ref()
            // A rule, or a setext underline (`text` then `-`), is not an item.
            .filter(|_| !is_thematic_break(line) && !line.trim().bytes().all(|b| b == b'-'))
            .and_then(|re| re.find(line))
        {
            // In a list, a marker indented less than 4 spaces is the next item.
            let line = if item.is_some() {
                line.trim_start_matches(' ')
            } else {
                line
            };
            let found = m.as_str().trim_start_matches(' ');
            let column = content_column(found);
            let marker = match found.chars().next() {
                Some(c) if c.is_ascii_digit() => '.',
                c => c.unwrap_or('-'),
            };
            match item {
                // Python-Markdown: a list does not interrupt a paragraph; the marker is text.
                None if para => {
                    text = true;
                    Cow::Owned(escape_marker(line))
                }
                // sane_lists: a marker of the other list type is text in the item's paragraph.
                Some((_, list)) if (list == '.') != (marker == '.') && !after_blank => {
                    Cow::Owned(escape_marker(line))
                }
                // `-`, `*` and `+` are one list type: another bullet is the next item.
                Some((_, list)) if list != '.' && marker != '.' && marker != list => {
                    item = Some((column, list));
                    Cow::Owned(format!("{list}{}", line.get(1..).unwrap_or_default()))
                }
                _ => {
                    item = Some((column, marker));
                    Cow::Borrowed(line)
                }
            }
        } else {
            table |= is_table_delimiter(line);
            text = !continues && !table && is_paragraph_text(line);
            if after_blank && item.is_some() {
                // A paragraph after a blank line, indented less than 4 spaces, ends the list.
                item = None;
                Cow::Borrowed(line.trim_start_matches(' '))
            } else {
                if after_blank || is_atx_heading(line) || is_thematic_break(line) {
                    item = None;
                }
                Cow::Borrowed(line)
            }
        };
        para = text;
        let line = if paren {
            Cow::Owned(escape_marker(&line))
        } else {
            line
        };
        push(out, &line);
        after_blank = false;
    }
}

/// A line that may start a raw HTML block: `<` then a tag name, `/`, `!` or `?`.
fn starts_html(line: &str) -> bool {
    let rest = line.trim_start_matches(' ');
    line.len() - rest.len() <= 3
        && rest
            .strip_prefix('<')
            .and_then(|r| r.chars().next())
            .is_some_and(|c| c.is_ascii_alphabetic() || matches!(c, '/' | '!' | '?'))
}

/// A line a list marker on the next line cannot interrupt in Python-Markdown: not a heading,
/// a setext underline, raw HTML, a block quote or a link definition, after which a list starts.
fn is_paragraph_text(line: &str) -> bool {
    let rest = line.trim_start_matches(' ');
    let underline = rest.trim_end();
    !(is_atx_heading(line)
        || is_thematic_break(line)
        || underline.bytes().all(|b| b == b'=')
        || underline.bytes().all(|b| b == b'-')
        || rest.starts_with(['<', '>'])
        || (rest.starts_with('[') && rest.contains("]:")))
}

/// A table's delimiter row, `|---|:--:|`: the rows after it are not paragraph text.
fn is_table_delimiter(line: &str) -> bool {
    line.contains('|')
        && line.contains('-')
        && line
            .bytes()
            .all(|b| matches!(b, b'|' | b'-' | b':' | b' ' | b'\t'))
}

/// `***`, `- - -`, `___`: a rule, not a list item.
fn is_thematic_break(line: &str) -> bool {
    let rest: Vec<u8> = line
        .bytes()
        .filter(|b| !matches!(b, b' ' | b'\t'))
        .collect();
    rest.len() >= 3
        && rest
            .first()
            .is_some_and(|&c| matches!(c, b'-' | b'*' | b'_') && rest.iter().all(|&b| b == c))
}

/// The line with its list marker escaped (`\- a`, `1\. a`), so it reads as text.
// shortcut: in a code span that runs across lines the backslash shows; rare, fix if seen.
fn escape_marker(line: &str) -> String {
    let start = line.len() - line.trim_start_matches(' ').len();
    let digits = line
        .get(start..)
        .unwrap_or_default()
        .bytes()
        .take_while(u8::is_ascii_digit)
        .count();
    let (head, tail) = line.split_at_checked(start + digits).unwrap_or((line, ""));
    format!("{head}\\{tail}")
}

#[cfg(test)]
mod tests {
    use crate::markdown_render::render_markdown;

    /// Each case's expected HTML is py-md-view's `render_markdown` output; line breaks before
    /// and after tags are not compared (the two break lines differently).
    fn assert_like_python(cases: &[(&str, &str)]) {
        let squeeze = |s: &str| {
            regex::Regex::new(r"\n*(<[^>]*>)\n*")
                .map(|re| re.replace_all(s.trim(), "$1").into_owned())
                .unwrap_or_default()
        };
        for (md, want) in cases {
            assert_eq!(squeeze(&render_markdown(md)), squeeze(want), "{md:?}");
        }
    }

    #[test]
    fn a_bullet_or_type_change_follows_sane_lists() {
        assert_like_python(&[
            ("- a\n* b\n", "<ul>\n<li>a</li>\n<li>b</li>\n</ul>"),
            (
                "- a\n+ b\n* c\n",
                "<ul>\n<li>a</li>\n<li>b</li>\n<li>c</li>\n</ul>",
            ),
            (
                "- a\n\n* b\n",
                "<ul>\n<li>\n<p>a</p>\n</li>\n<li>\n<p>b</p>\n</li>\n</ul>",
            ),
            ("- a\n1. b\n", "<ul>\n<li>a\n1. b</li>\n</ul>"),
            ("1. a\n- b\n", "<ol>\n<li>a\n- b</li>\n</ol>"),
            (
                "- a\n1. b\n- c\n",
                "<ul>\n<li>a\n1. b</li>\n<li>c</li>\n</ul>",
            ),
            (
                "- a\n\n1. b\n- c\n",
                "<ul>\n<li>a</li>\n</ul>\n<ol>\n<li>b\n- c</li>\n</ol>",
            ),
            (
                "- a\n    - b\n    * c\n    1. d\n",
                "<ul>\n<li>a<ul>\n<li>b</li>\n<li>c\n1. d</li>\n</ul>\n</li>\n</ul>",
            ),
            ("- a\n* * *\n", "<ul>\n<li>a</li>\n</ul>\n<hr />"),
            // Raw HTML is kept as written.
            ("<pre>\n- a\n1. b\n</pre>\n", "<pre>\n- a\n1. b\n</pre>"),
            (
                "<div>\n- a\n* b\n1. c\n</div>\n",
                "<div>\n- a\n* b\n1. c\n</div>",
            ),
            (
                "<div markdown=\"1\">\n- a\n* b\n1. c\n</div>\n",
                "<div>\n<ul>\n<li>a</li>\n<li>b\n1. c</li>\n</ul>\n</div>",
            ),
        ]);
    }

    #[test]
    fn a_parenthesis_after_a_number_is_not_a_list_marker() {
        assert_like_python(&[
            ("1) a\n2) b\n", "<p>1) a\n2) b</p>"),
            ("1)\n", "<p>1)</p>"),
            ("1. a\n2) b\n", "<ol>\n<li>a\n2) b</li>\n</ol>"),
            ("1. a\n\n1) b\n", "<ol>\n<li>a</li>\n</ol>\n<p>1) b</p>"),
            (
                "- a\n\n    1) b\n    2) c\n",
                "<ul>\n<li>\n<p>a</p>\n<p>1) b\n2) c</p>\n</li>\n</ul>",
            ),
            (
                "```\n1) a\n```\n",
                "<div class=\"codehilite\"><pre><span></span><code>1) a\n</code></pre></div>",
            ),
        ]);
    }

    #[test]
    fn a_list_does_not_interrupt_a_paragraph() {
        let h2 = "<h2 id=\"text\">text<a class=\"headerlink\" href=\"#text\" title=\"Permanent link\"></a></h2>";
        assert_like_python(&[
            ("text\n- a\n- b\n", "<p>text\n- a\n- b</p>"),
            ("text\n1. a\n", "<p>text\n1. a</p>"),
            (
                "text\n1. a\n2. b\n\n- c\n",
                "<p>text\n1. a\n2. b</p>\n<ul>\n<li>c</li>\n</ul>",
            ),
            ("text\n- a\n\n- b\n", "<p>text\n- a</p>\n<ul>\n<li>b</li>\n</ul>"),
            ("- a\n\npara\n- b\n", "<ul>\n<li>a</li>\n</ul>\n<p>para\n- b</p>"),
            (
                "- a\n\n    text\n    - b\n",
                "<ul>\n<li>\n<p>a</p>\n<p>text\n- b</p>\n</li>\n</ul>",
            ),
            (
                "!!! note\n    text\n    - a\n",
                "<div class=\"admonition note\">\n<p class=\"admonition-title\">Note</p>\n<p>text\n- a</p>\n</div>",
            ),
            ("a | b\n- c\n", "<p>a | b\n- c</p>"),
            // A list may start after these.
            ("text\n-\n", h2),
            ("text\n- \n", h2),
            ("text\n* * *\n", "<p>text</p>\n<hr />"),
            (
                "# h\n- a\n",
                "<h1 id=\"h\">h<a class=\"headerlink\" href=\"#h\" title=\"Permanent link\"></a></h1>\n<ul>\n<li>a</li>\n</ul>",
            ),
            (
                "text\n===\n- a\n",
                "<h1 id=\"text\">text<a class=\"headerlink\" href=\"#text\" title=\"Permanent link\"></a></h1>\n<ul>\n<li>a</li>\n</ul>",
            ),
            ("[x]: http://e.com\n- a\n", "<ul>\n<li>a</li>\n</ul>"),
            (
                "```\ncode\n```\n- a\n",
                "<div class=\"codehilite\"><pre><span></span><code>code\n</code></pre></div>\n<ul>\n<li>a</li>\n</ul>",
            ),
            ("text\n<div>\n- a\n", "<p>text</p>\n<div>\n- a"),
        ]);
        // In an item's first paragraph a nested list may start (Python keeps the 4 spaces
        // before `text`, which pulldown-cmark drops).
        let body = render_markdown("- a\n    text\n    - b\n");
        assert!(body.contains("text\n<ul>\n<li>b</li>"), "{body}");
    }
}
