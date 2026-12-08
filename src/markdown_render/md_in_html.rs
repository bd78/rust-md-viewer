//! Python-Markdown's md_in_html, block mode: the content of a block-level raw HTML element
//! with `markdown="1"` (or `"block"`) is Markdown. The opening tag loses the attribute and
//! blank lines are put around the content, so pulldown-cmark reads it as Markdown blocks.
//!
//! The content of an element with `markdown="0"` stays raw HTML, nested elements included.
//!
//! Span mode (`markdown="span"`, or `markdown="1"` on `p`, `li`, `td`…): the content is inline
//! Markdown, rendered here, and the element stays one raw HTML block.
//!
//! Span content is Python's element text: fenced blocks are code, a line that would start a
//! block stays text, block-level tags are read as md_in_html reads them, and an unclosed element
//! runs to the end of the document.

use super::lines::{closes_fence, opens_fence, MAX_ADMONITION_DEPTH};
use pulldown_cmark::{html as cmark_html, Event, Parser, RefDefs, Tag};
use regex::Regex;
use std::borrow::Cow;
use std::cell::OnceCell;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::LazyLock;

/// md_in_html's `block_tags` (Python-Markdown 3.11): block-level tags that take block content
/// with `markdown="1"`; not its span, raw or empty tags.
const BLOCK_TAGS: &[&str] = &[
    "article",
    "aside",
    "blockquote",
    "body",
    "center",
    "colgroup",
    "details",
    "div",
    "dl",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "group",
    "header",
    "hgroup",
    "html",
    "iframe",
    "main",
    "map",
    "menu",
    "nav",
    "noscript",
    "object",
    "ol",
    "output",
    "progress",
    "section",
    "table",
    "tbody",
    "tfoot",
    "thead",
    "tr",
    "ul",
    "video",
];

/// md_in_html's span tags: `markdown="1"` reads their content as inline Markdown. Its `h1`…`h6`
/// are `HEADING_TAGS`.
const SPAN_TAGS: &[&str] = &[
    "address", "dd", "dt", "legend", "li", "p", "summary", "td", "th",
];

/// md_in_html's heading span tags, read in span mode only: `render_markdown` gives them an id
/// and a permalink, as toc.py does. shortcut: `markdown="0"` or `"block"` on a heading is not
/// read; upgrade if documents use them.
const HEADING_TAGS: &[&str] = &["h1", "h2", "h3", "h4", "h5", "h6"];

/// Markers after a span-mode heading's start tag and before its end tag, where `render_markdown`
/// writes its id and permalink; it removes them.
pub(super) const HEADING: &str = "<!--md_in_html:heading--!>";
pub(super) const PERMALINK: &str = "<!--md_in_html:permalink--!>";

/// A span-mode heading, in document order: its toc name and the id written on it, if any.
pub(super) struct SpanHeading {
    pub(super) name: String,
    pub(super) id: Option<String>,
}

/// How an element's content is read.
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Block,
    Span,
    Raw,
}

/// An opening tag at the start of a line: name, attributes, and what follows `>`.
static OPEN: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r#"^ {0,3}<([A-Za-z][A-Za-z0-9]*)((?:\s+[^\s>"'=]+(?:\s*=\s*(?:"[^"]*"|'[^']*'|[^\s>"']+))?)*)\s*>(.*)$"#).ok()
});

/// One attribute of an opening tag: its name and its value with quotes.
static ATTR: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r#"\s+([^\s>"'=]+)(?:\s*=\s*("[^"]*"|'[^']*'|[^\s>"']+))?"#).ok());

/// Comments after a block-mode element's tags, so `merge_lists` finds its content after parsing;
/// it removes them. One written in a document has the same (harmless) effect. They end with
/// `--!>`, not `-->`, so they never close a comment the document left open.
const OPEN_LIST: &str = "<!--md_in_html:list--!>";
const OPEN_BLOCK: &str = "<!--md_in_html:block--!>";
const CLOSE: &str = "<!--md_in_html:end--!>";

/// Comments around a raw element pulldown-cmark would not read as an HTML block: the first opens
/// a comment block, which the second ends. `merge_lists` removes them.
const RAW_OPEN: &str = "<!--md_in_html:raw--!>";
const RAW_CLOSE: &str = "<!--md_in_html:raw-->";

/// Python-Markdown's block-level tags that CommonMark does not list as HTML block starts.
const NOT_COMMONMARK_TAGS: &[&str] = &[
    "canvas", "group", "hgroup", "map", "math", "noscript", "object", "output", "progress", "video",
];

/// Python-Markdown's list processor adds the items of a list straight inside a block-mode
/// `<ul>`/`<ol>` to that element, with no list of their own, and their text is never put in
/// a `<p>` because blank lines separate them. pulldown-cmark nests a new list there, so its
/// start and end, and the first paragraph tags of each item, are dropped here, and so are the
/// `BREAK` lines that make an indented block after an item code (`ItemCode`).
pub(super) fn merge_lists(events: Vec<Event<'_>>) -> Vec<Event<'_>> {
    #[derive(PartialEq)]
    enum Open {
        Dropped,
        Item { fresh: bool },
        Other,
    }
    let mut out = Vec::with_capacity(events.len());
    // The open tags, and the depth of each enclosing block-mode element with whether it is a list.
    let mut stack: Vec<Open> = Vec::new();
    let mut elements: Vec<(usize, bool)> = Vec::new();
    for event in events {
        if let Some(Open::Item { fresh }) = stack.last_mut() {
            if matches!(event, Event::Start(_)) {
                let first = std::mem::take(fresh);
                if first && matches!(event, Event::Start(Tag::Paragraph)) {
                    stack.push(Open::Dropped);
                    continue;
                }
            }
        }
        match event {
            Event::Html(text)
                if [BREAK, RAW_OPEN, RAW_CLOSE]
                    .iter()
                    .any(|m| text.contains(m)) =>
            {
                let rest = [BREAK, RAW_OPEN, RAW_CLOSE]
                    .iter()
                    .fold(text.to_string(), |t, m| t.replace(m, ""));
                if !rest.trim().is_empty() {
                    out.push(Event::Html(rest.into()));
                }
            }
            Event::Html(text) if text.contains("<!--md_in_html:") => {
                let parent = stack.len().saturating_sub(1);
                if text.contains(CLOSE) {
                    elements.pop();
                } else {
                    elements.push((parent, text.contains(OPEN_LIST)));
                }
                let text = [OPEN_LIST, OPEN_BLOCK, CLOSE]
                    .iter()
                    .fold(text.to_string(), |t, m| t.replace(m, ""));
                out.push(Event::Html(text.into()));
            }
            Event::Start(Tag::List(_)) if elements.last() == Some(&(stack.len(), true)) => {
                stack.push(Open::Dropped);
            }
            Event::Start(Tag::Item) if stack.last() == Some(&Open::Dropped) => {
                stack.push(Open::Item { fresh: true });
                out.push(event);
            }
            Event::Start(_) => {
                stack.push(Open::Other);
                out.push(event);
            }
            Event::End(_) => {
                if stack.pop() != Some(Open::Dropped) {
                    out.push(event);
                }
            }
            other => out.push(other),
        }
    }
    out
}

/// Rewrites `text`, putting blank lines around the content of each block-mode element and after
/// the end tag of each top-level raw HTML block, and adds each span-mode heading to `headings`.
pub(super) fn apply<'t>(text: &'t str, headings: &mut Vec<SpanHeading>) -> Cow<'t, str> {
    // Without a tag there is no element, nor a raw HTML block to end.
    if !text.contains('<') {
        return Cow::Borrowed(text);
    }
    let lines: Vec<&str> = text.lines().collect();
    let mut out = String::with_capacity(text.len() + 16);
    // Span content's reference links use the document's definitions, read once if needed.
    let parsed = OnceCell::new();
    let refs = || {
        parsed
            .get_or_init(|| Parser::new_ext(text, super::options()))
            .reference_definitions()
    };
    // Python-Markdown adds two line ends to the document; `lines` lost its last one.
    let trailing = if text.ends_with('\n') {
        "\n\n\n"
    } else {
        "\n\n"
    };
    rewrite(&lines, 0, false, trailing, &refs, headings, &mut out);
    Cow::Owned(out)
}

/// A line that ends a list and renders nothing; `merge_lists` removes it.
const BREAK: &str = "<!--md_in_html:break-->";

/// Python-Markdown's list processor in a block-mode `<ul>`/`<ol>`: a line indented 4 spaces or
/// more after a blank line is a code block after the item, not part of it, because the items
/// have no list of their own for it to continue.
#[derive(Default)]
struct ItemCode {
    /// A list item is open.
    open: bool,
    /// The line before was blank.
    blank: bool,
}

impl ItemCode {
    /// Reads `line`: whether `BREAK` goes before it, to end the list so it reads as code.
    fn breaks_before(&mut self, line: &str) -> bool {
        if line.trim().is_empty() {
            self.blank = true;
            return false;
        }
        let blank = std::mem::take(&mut self.blank);
        let mut indent = 0;
        for c in line.chars() {
            match c {
                ' ' => indent += 1,
                '\t' => indent += 4 - indent % 4,
                _ => break,
            }
        }
        if indent < 4
            && super::lines::LIST_ITEM
                .as_ref()
                .is_some_and(|re| re.is_match(line))
        {
            self.open = true;
        } else if blank && (indent == 0 || indent >= 4) {
            return std::mem::take(&mut self.open) && indent >= 4;
        }
        false
    }
}

/// Bytes of text after end tags read again per line at most, as each split scans the rest of the
/// line again, which keeps a long line of many raw blocks linear.
/// shortcut: past it, later raw blocks on the line stay in the last one; upgrade if documents need it.
const MAX_CARRY_BYTES: usize = 64 * 1024;

/// Rewrites `lines`; `list` says they are the content of a block-mode `<ul>`/`<ol>`, and `trailing`
/// is the text Python's source has after them, which an unclosed span-mode element takes.
fn rewrite<'r>(
    lines: &[&str],
    depth: usize,
    list: bool,
    trailing: &str,
    refs: &dyn Fn() -> &'r RefDefs<'r>,
    headings: &mut Vec<SpanHeading>,
    out: &mut String,
) {
    let mut item_code = ItemCode::default();
    let mut fence: Option<(char, usize)> = None;
    // The last line with a `-->`: a comment opened on a line can close only on a later one.
    let last_close = lines.iter().rposition(|l| l.contains("-->"));
    let may_close = |index: usize| last_close.is_some_and(|c| c > index);
    // Inside an HTML comment that began on an earlier line, no tag is read.
    let mut in_comment = false;
    // Text after a raw block's end tag, read next as a line of its own (its index stays `i - 1`).
    let mut carry: Option<String> = None;
    // Bytes the current line may still carry.
    let mut budget = MAX_CARRY_BYTES;
    let mut i = 0;
    loop {
        let carried = carry.take();
        let line = match carried.as_deref() {
            Some(text) => text,
            None => match lines.get(i) {
                Some(&line) => {
                    i += 1;
                    budget = MAX_CARRY_BYTES;
                    line
                }
                None => break,
            },
        };
        let joined = split_open_tag(line, lines.get(i..).unwrap_or(&[]));
        let (tag_line, extra) = joined
            .as_ref()
            .map_or((line, 0), |(text, n)| (text.as_str(), *n));
        let fenced = fence.is_some();
        if in_comment {
            // A comment's text is not a fence, nor a tag; after its closer the line is read again.
            in_comment = match line.find("-->") {
                Some(end) => opens_comment_from(line, end + 3, may_close(i - 1)),
                None => true,
            };
            out.push_str(line);
            out.push('\n');
            continue;
        } else if let Some((ch, len)) = fence {
            if closes_fence(line, ch, len) {
                fence = None;
            }
        } else if let Some(open) = opens_fence(line) {
            fence = Some(open);
        } else if let Some((tag, attrs, first, mode)) =
            element_open(tag_line).filter(|_| depth < MAX_ADMONITION_DEPTH)
        {
            i += extra;
            // An element ends the list item it follows.
            item_code = ItemCode::default();
            let line = tag_line;
            let rest = lines.get(i..).unwrap_or(&[]);
            // md_in_html closes a span-mode `p` at a block-level tag starting a later line (the
            // `k`-th candidate); the lines from there are read again. The end tag is looked for
            // before it only, so each `p` reads its own lines.
            let block = (mode == Mode::Span && tag == "p")
                .then(|| block_line(std::iter::once(first).chain(rest.iter().copied())))
                .flatten();
            let scope = block.and_then(|k| rest.get(..k - 1)).unwrap_or(rest);
            let (mut inner, mut end, mut used) =
                element(first, scope, &tag, |n| may_close(i - 1 + n));
            if let Some(k) = block.filter(|_| end.is_none()) {
                inner.push(String::new());
                end = Some(("</p>".to_string(), String::new()));
                used = k;
            }
            let span = match mode {
                Mode::Span => match stash_fences(&inner).and_then(|(mut text, stash)| {
                    // Unclosed, the element takes the rest of Python's source.
                    if end.is_none() {
                        text.push_str(trailing);
                    }
                    Some((span_html(&text, stash, refs())?, text))
                }) {
                    Some(span) => Some(span),
                    // Not read as inline Markdown: the line stays as written.
                    None => {
                        out.push_str(line);
                        out.push('\n');
                        in_comment = opens_comment(line, may_close(i - 1));
                        continue;
                    }
                },
                _ => None,
            };
            i += used - 1;
            let after = end.as_ref().map(|(_, after)| after.as_str());
            if mode != Mode::Block {
                // `markdown="0"`: the element stays raw HTML. Its blank lines become empty
                // comments so pulldown-cmark reads it as one HTML block, and when it starts
                // that block (not inside an enclosing raw one), a blank line after its end tag
                // ends it. Python keeps the attribute at the top level only. A span-mode
                // element is written the same way, its content rendered and the attribute gone.
                let starts_block = out
                    .strip_suffix('\n')
                    .is_none_or(|o| o.rsplit('\n').next().is_none_or(|l| l.trim().is_empty()));
                let open = match depth {
                    0 if span.is_none() => line
                        .get(..line.len().saturating_sub(first.len()))
                        .unwrap_or(line)
                        .to_string(),
                    _ => format!("<{tag}{attrs}>"),
                };
                // Python closes an unclosed span-mode element at the end.
                let closed_by_python = format!("</{tag}>");
                let end_tag = match (&end, &span) {
                    (Some((tag, _)), _) => tag.as_str(),
                    (None, Some(_)) => closed_by_python.as_str(),
                    (None, None) => "",
                };
                let (heading, permalink) = match &span {
                    Some((_, text)) if HEADING_TAGS.contains(&tag.as_str()) => {
                        headings.push(SpanHeading {
                            name: super::toc::inline_name(
                                span_events(text, refs()).unwrap_or_default(),
                            ),
                            id: find_attr(&attrs, "id")
                                .and_then(|(_, id)| id)
                                .map(String::from),
                        });
                        (HEADING, PERMALINK)
                    }
                    _ => ("", ""),
                };
                let spanned = span.is_some();
                let content = span.map_or_else(|| inner.join("\n"), |(html, _)| html);
                let whole = format!("{open}{heading}{content}{permalink}{end_tag}");
                // Rendered span content keeps its blank lines, as Python's does: the element goes
                // in comment markers, which make one HTML block, unless a `-->` would end it early.
                let wrap = spanned
                    && whole.lines().any(|l| l.trim().is_empty())
                    && !whole.lines().rev().skip(1).any(|l| l.contains("-->"));
                for (n, raw_line) in whole.lines().enumerate() {
                    if wrap && n == 0 {
                        // After the indent, so the line stays in the block it is indented into.
                        let text = raw_line.trim_start_matches(' ');
                        out.push_str(raw_line.get(..raw_line.len() - text.len()).unwrap_or(""));
                        out.push_str(RAW_OPEN);
                        out.push_str(text);
                    } else if raw_line.trim().is_empty() && !wrap {
                        out.push_str("<!---->");
                    } else {
                        out.push_str(raw_line);
                    }
                    out.push('\n');
                }
                if wrap {
                    out.pop();
                    out.push_str(RAW_CLOSE);
                    out.push('\n');
                }
                if end.is_some() && starts_block {
                    out.push('\n');
                }
            } else {
                let inner: Vec<&str> = inner.iter().map(String::as_str).collect();
                let open = match tag.to_ascii_lowercase().as_str() {
                    "ul" | "ol" => OPEN_LIST,
                    _ => OPEN_BLOCK,
                };
                out.push_str(&format!("<{tag}{attrs}>{open}\n\n"));
                rewrite(
                    &inner,
                    depth + 1,
                    open == OPEN_LIST,
                    "",
                    refs,
                    headings,
                    out,
                );
                // A blank line ends the raw HTML block, so the Markdown after it is not part of it.
                out.push_str(&format!("\n</{tag}>{CLOSE}\n\n"));
            }
            // Text after the end tag is a block of its own, as in Python.
            if let Some(after) = after.filter(|a| !a.trim().is_empty()) {
                out.push('\n');
                out.push_str(after);
                out.push('\n');
                in_comment = opens_comment(after, may_close(i - 1));
            }
            continue;
        } else if let Some((tag, first)) = plain_block(tag_line).filter(|_| depth == 0) {
            // A block-level element without a `markdown` attribute md_in_html reads is raw HTML
            // up to its end tag, as in Python: a `markdown` attribute inside it is not read.
            // shortcut: inside a block-mode element Python also drops such an attribute, which
            // is read here; upgrade if documents use it.
            let start = i - 1;
            i += extra;
            let (end, used) = match tag.as_str() {
                "hr" => (Some((String::new(), first.to_string())), 1),
                _ => {
                    let (_, end, used) = element(first, lines.get(i..).unwrap_or(&[]), &tag, |n| {
                        may_close(i - 1 + n)
                    });
                    (end, used)
                }
            };
            i += used - 1;
            let closed = end.is_some();
            let after = end.map(|(_, after)| after).unwrap_or_default();
            let tail = !after.trim().is_empty() && after.len() <= budget;
            // `line` may be carried text, so it is written in place of `lines[start]`.
            let raw_lines: Vec<&str> = std::iter::once(line)
                .chain(lines.get(start + 1..i).unwrap_or(&[]).iter().copied())
                .collect();
            // pulldown-cmark starts no HTML block at a tag CommonMark does not list, and ends one
            // at a blank line, so the element goes in comment markers, which make one up to the
            // end tag. A `-->` inside would end it early: such an element is left as it is, and
            // so is one with a fence, which Python-Markdown reads before raw HTML.
            // shortcut: an element with a comment or a fence inside stays as pulldown-cmark
            // reads it; upgrade if documents need it.
            let blank = raw_lines.iter().any(|l| l.trim().is_empty())
                && !raw_lines.iter().any(|l| opens_fence(l).is_some());
            let wrap = closed
                && (blank || NOT_COMMONMARK_TAGS.contains(&tag.as_str()))
                && !raw_lines.iter().any(|l| l.contains("-->"));
            for (n, raw_line) in raw_lines.iter().enumerate() {
                // The end tag's line stops at the end tag when text follows it.
                let raw_line = match tail && start + n + 1 == i {
                    true => raw_line.strip_suffix(after.as_str()).unwrap_or(raw_line),
                    false => raw_line,
                };
                if wrap && n == 0 {
                    // After the indent, so the line stays in the block it is indented into.
                    let text = raw_line.trim_start_matches(' ');
                    out.push_str(raw_line.get(..raw_line.len() - text.len()).unwrap_or(""));
                    out.push_str(RAW_OPEN);
                    out.push_str(text);
                } else {
                    out.push_str(raw_line);
                }
                if wrap && start + n + 1 == i {
                    out.push_str(RAW_CLOSE);
                }
                out.push('\n');
            }
            // Python-Markdown ends the raw block at its end tag, so the next line is Markdown,
            // and text after the end tag on its line starts a new block; pulldown-cmark's HTML
            // block would run on to a blank line.
            if tail {
                out.push('\n');
                budget -= after.len();
                carry = Some(after);
                continue;
            }
            // Text left after the end tag may open a comment that runs on.
            in_comment = opens_comment(&after, may_close(i - 1));
            if closed
                && after.trim().is_empty()
                && lines.get(i).is_some_and(|l| !l.trim().is_empty())
            {
                out.push('\n');
            }
            continue;
        }
        if list && !fenced && item_code.breaks_before(line) {
            out.push_str(BREAK);
            out.push('\n');
        }
        out.push_str(line);
        out.push('\n');
        if fence.is_none() {
            in_comment = opens_comment(line, may_close(i - 1));
        }
    }
}

/// Whether `line` ends inside an HTML comment: a `<!--` with no `-->` after it on the line,
/// when a `-->` occurs later in the text (`may_close`). Tags are skipped whole, so a `<!--`
/// inside a quoted attribute is not one; without a later `-->` the `<!--` is text. A tag that
/// never ends on the line stops the scan, which keeps it linear.
fn opens_comment(line: &str, may_close: bool) -> bool {
    opens_comment_from(line, 0, may_close)
}

/// `opens_comment` for the text of `line` from byte `from` on.
fn opens_comment_from(line: &str, from: usize, may_close: bool) -> bool {
    if !may_close {
        return false;
    }
    let mut code = CodeSpans::new(line);
    code.restart(from);
    let mut pos = from;
    while let Some(found) = line.get(pos..).and_then(|rest| rest.find('<')) {
        let at = pos + found;
        let rest = line.get(at..).unwrap_or("");
        // Inside a code span a `<` is text: a comment opener there, or a tag-like `<a`.
        if code.contains(at) {
            pos = at + 1;
            continue;
        }
        if rest.starts_with("<!--") {
            match rest.get(4..).and_then(|after| after.find("-->")) {
                None => return true,
                Some(end) => {
                    pos = at + 4 + end + 3;
                    code.restart(pos);
                    continue;
                }
            }
        }
        let starts_tag = rest
            .as_bytes()
            .get(1)
            .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'/');
        if !starts_tag {
            pos = at + 1;
            continue;
        }
        match tag_end(line, at) {
            Some(end) => pos = end,
            // A tag that never ends on the line stops the scan.
            None => return false,
        }
    }
    false
}

/// A block or span tag opening at the start of `line`: its lower-case name, its attributes,
/// and the text after `>`.
fn block_tag(line: &str) -> Option<(String, &str, &str)> {
    let caps = OPEN.as_ref()?.captures(line)?;
    let tag = caps.get(1)?.as_str().to_ascii_lowercase();
    if ![BLOCK_TAGS, SPAN_TAGS, HEADING_TAGS]
        .iter()
        .any(|tags| tags.contains(&tag.as_str()))
    {
        return None;
    }
    Some((
        tag,
        caps.get(2).map_or("", |m| m.as_str()),
        caps.get(3).map_or("", |m| m.as_str()),
    ))
}

/// md_in_html's raw tags: block-level, but their content is never Markdown.
const RAW_TAGS: &[&str] = &[
    "canvas", "math", "option", "pre", "script", "style", "textarea",
];

/// A block-level tag (Python-Markdown's `block_level_elements` that have content) opening at
/// the start of `line`: its lower-case name and the text after `>`.
fn plain_block(line: &str) -> Option<(String, &str)> {
    if let Some(after) = empty_block(line) {
        return Some(("hr".to_string(), after));
    }
    let caps = OPEN.as_ref()?.captures(line)?;
    let tag = caps.get(1)?.as_str().to_ascii_lowercase();
    let known = [BLOCK_TAGS, SPAN_TAGS, HEADING_TAGS, RAW_TAGS]
        .iter()
        .any(|tags| tags.contains(&tag.as_str()));
    known.then(|| (tag, caps.get(3).map_or("", |m| m.as_str())))
}

/// Python-Markdown's one empty block tag, `<hr>` (or `<hr/>`), at the start of `line`: the text
/// after it. It has no end tag, so the raw block ends with it.
fn empty_block(line: &str) -> Option<&str> {
    let at = line.find('<').filter(|&at| at <= 3)?;
    let bytes = line.as_bytes();
    let named = bytes.get(..at)?.iter().all(|&b| b == b' ')
        && bytes
            .get(at + 1..at + 3)
            .is_some_and(|n| n.eq_ignore_ascii_case(b"hr"))
        && bytes
            .get(at + 3)
            .is_some_and(|&b| b.is_ascii_whitespace() || b == b'/' || b == b'>');
    named.then(|| tag_end(line, at).and_then(|end| line.get(end..)))?
}

/// A tag opening with a `markdown` attribute: its name, the other attributes, the text after
/// `>`, and how its content is read. As md_in_html's `get_state`: `1` is block mode on a block
/// tag and span mode on a span tag, `block` and `span` apply to both, `0` keeps it raw.
fn element_open(line: &str) -> Option<(String, String, &str, Mode)> {
    let (tag, attrs, rest) = block_tag(line)?;
    let (found, value) = find_attr(attrs, "markdown")?;
    // No value means `1`.
    let value = value.unwrap_or("1");
    let heading = HEADING_TAGS.contains(&tag.as_str());
    let mode = match value {
        "1" | "span" if heading => Mode::Span,
        _ if heading => return None,
        "1" if SPAN_TAGS.contains(&tag.as_str()) => Mode::Span,
        "1" | "block" => Mode::Block,
        "span" => Mode::Span,
        "0" => Mode::Raw,
        _ => return None,
    };
    let kept = format!("{}{}", attrs.get(..found.start)?, attrs.get(found.end..)?);
    Some((tag, kept.trim_end().to_string(), rest, mode))
}

/// The first of `candidates` after the first (the text after a start tag) that starts with a
/// block-level tag (not `<hr>`), outside a fence: md_in_html closes a span-mode `p` there.
fn block_line<'a>(candidates: impl Iterator<Item = &'a str>) -> Option<usize> {
    let mut fence = None;
    for (k, line) in candidates.enumerate().skip(1) {
        if let Some((ch, len)) = fence {
            if closes_fence(line, ch, len) {
                fence = None;
            }
        } else if let Some(open) = opens_fence(line) {
            fence = Some(open);
        } else if plain_block(line).is_some_and(|(tag, _)| tag != "hr") {
            return Some(k);
        }
    }
    None
}

/// A span-mode element's content (Python's element text, from `stash_fences`) as HTML. As in
/// md_in_html, a block-level element without a `markdown` attribute that starts a line (or the
/// content) is a raw child: the text around each child gets the line ends md_in_html and
/// Python's prettifier give it and is read as inline Markdown on its own.
/// shortcut: a child is written as in the document, where Python writes its tags again
/// (double quotes, no indent before nested blocks); upgrade if documents need it.
fn span_html(text: &str, mut stash: Vec<String>, refs: &RefDefs) -> Option<String> {
    // An `<hr>` starting a later line goes between line ends, stashed, even inside a child.
    let mut spaced = String::with_capacity(text.len());
    for (j, line) in text.split('\n').enumerate() {
        if j > 0 {
            spaced.push('\n');
        }
        let Some(after) = empty_block(line).filter(|_| j > 0) else {
            spaced.push_str(line);
            continue;
        };
        let indent = line.len() - line.trim_start_matches(' ').len();
        stash.push(line.get(indent..line.len() - after.len())?.to_string());
        spaced.push_str(line.get(..indent)?);
        spaced.push_str(&format!(
            "\n{STASH_START}{}{STASH_END}\n\n",
            stash.len() - 1
        ));
        spaced.push_str(after);
    }
    let (text, stash) = (spaced.as_str(), stash.as_slice());
    let lines: Vec<&str> = text.split('\n').collect();
    let last_close = lines.iter().rposition(|l| l.contains("-->"));
    let mut segments: Vec<String> = Vec::new();
    let mut children: Vec<String> = Vec::new();
    // Where the current segment starts, and where line `j` starts.
    let (mut from, mut offset, mut j) = (0, 0, 0);
    while let Some(&line) = lines.get(j) {
        // Right after the start tag only a tag with no space before it starts the content.
        let child = plain_block(line)
            .filter(|(tag, _)| tag != "hr" && (j > 0 || line.starts_with('<')))
            .filter(|_| element_open(line).is_none());
        let Some((tag, first)) = child else {
            offset += line.len() + 1;
            j += 1;
            continue;
        };
        let rest = lines.get(j + 1..).unwrap_or(&[]);
        let (inner, end, used) =
            element(first, rest, &tag, |n| last_close.is_some_and(|c| c > j + n));
        let indent = line.len() - line.trim_start_matches(' ').len();
        let open = line.get(indent..line.len() - first.len())?;
        // An unclosed child takes the rest, and Python closes it.
        let (end_tag, after) = end.unwrap_or_else(|| (format!("</{tag}>"), String::new()));
        segments.push(text.get(from..offset + indent)?.to_string());
        children.push(format!("{open}{}{end_tag}", inner.join("\n")));
        for line in lines.get(j..j + used).unwrap_or(&[]) {
            offset += line.len() + 1;
        }
        from = (offset - 1).checked_sub(after.len())?;
        j += used;
    }
    if children.is_empty() {
        return span_content(text, stash, refs);
    }
    segments.push(text.get(from..)?.to_string());
    let mut html = String::with_capacity(text.len() + 16);
    for (n, child) in children.iter().enumerate() {
        // md_in_html: two line ends before each child, one before the text after it.
        if let Some(before) = segments.get_mut(n).filter(|s| !s.ends_with("\n\n")) {
            before.truncate(before.trim_end_matches('\n').len());
            before.push_str("\n\n");
        }
        if let Some(after) = segments.get_mut(n + 1).filter(|s| *s != "\n") {
            *after = format!("\n{}", after.trim_end_matches('\n'));
        }
        // The prettifier makes whitespace alone before the first child a line end. A child's
        // tail starts with a placeholder md_in_html leaves there (removed later), so it never
        // looks blank to the prettifier.
        let segment = segments.get(n)?;
        let segment = match n == 0 && segment.trim().is_empty() {
            true => "\n".to_string(),
            false => span_content(segment, stash, refs)?,
        };
        html.push_str(&segment);
        html.push_str(child);
    }
    html.push_str(&span_content(segments.last()?, stash, refs)?);
    Some(html)
}

/// A span-mode element's content (Python's element text, from `stash_fences`) as inline
/// Markdown, all its whitespace kept, as Python-Markdown does.
fn span_content(content: &str, stash: &[String], refs: &RefDefs) -> Option<String> {
    if content.trim().is_empty() {
        return Some(content.to_string());
    }
    let mut html = String::with_capacity(content.len() + 16);
    cmark_html::push_html(&mut html, span_events(content, refs)?.into_iter());
    Some(unstash(&html, stash))
}

/// The placeholder of a stashed code block is its index between these.
const STASH_START: char = '\u{E000}';
const STASH_END: char = '\u{E001}';

/// fenced_code.py's `FENCED_BLOCK_RE` opening line: a fence at the very start of the line, then
/// `{attrs}` or an optional language (and `hl_lines`, ignored).
static PY_FENCE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(
        r#"^(~{3,}|`{3,}) *(?:\{([^\n]*)\}|\.?([\w#.+-]*) *(?:hl_lines=(?:"[^"]*"|'[^']*') *)?)$"#,
    )
    .ok()
});

/// Span content lines as Python's element text: py-md-view's mermaid preprocessor and then
/// Python-Markdown's fenced_code run before md_in_html, so a fenced block (from an opening line
/// to the first line of the same fence and spaces) becomes a placeholder line between blank
/// lines, and its code block's HTML is stashed. `None` when the lines hold a placeholder
/// character.
fn stash_fences(inner: &[String]) -> Option<(String, Vec<String>)> {
    if inner.iter().any(|l| l.contains([STASH_START, STASH_END])) {
        return None;
    }
    let re = PY_FENCE.as_ref()?;
    let mut stash = Vec::new();
    let inner = stash_mermaid(inner, &mut stash);
    let inner = inner.as_slice();
    // The lines that can close a fence, by fence: found once, so unclosed fences stay linear.
    let mut closers: HashMap<&str, Vec<usize>> = HashMap::new();
    for (n, line) in inner.iter().enumerate() {
        let fence = line.trim_end_matches(' ');
        if fence.len() >= 3
            && (fence.bytes().all(|b| b == b'`') || fence.bytes().all(|b| b == b'~'))
        {
            closers.entry(fence).or_default().push(n);
        }
    }
    let mut lines: Vec<String> = Vec::with_capacity(inner.len());
    let mut j = 0;
    while let Some(line) = inner.get(j) {
        // The first line follows the start tag, so it is not at the start of a line.
        let fenced = re.captures(line).filter(|_| j > 0).and_then(|caps| {
            let after = closers.get(caps.get(1)?.as_str())?;
            let close = after.get(after.partition_point(|&n| n <= j))?;
            Some((caps, *close))
        });
        let Some((caps, close)) = fenced else {
            lines.push(line.clone());
            j += 1;
            continue;
        };
        // `{.lang …}` names the language with its first class.
        let lang = match caps.get(2) {
            Some(attrs) => attrs
                .as_str()
                .split_whitespace()
                .find_map(|a| a.strip_prefix('.'))
                .unwrap_or(""),
            None => caps.get(3).map_or("", |m| m.as_str()),
        };
        let code: String = inner
            .get(j + 1..close)
            .unwrap_or(&[])
            .iter()
            .map(|l| format!("{l}\n"))
            .collect();
        // Python's code block HTML ends with a line end.
        stash.push(format!("{}\n", super::code::code_block_html(lang, &code)));
        lines.push(String::new());
        lines.push(format!("{STASH_START}{}{STASH_END}", stash.len() - 1));
        lines.push(String::new());
        j = close + 1;
    }
    Some((lines.join("\n"), stash))
}

/// py-md-view's mermaid preprocessor on span content lines: a mermaid fence (up to 3 spaces in)
/// up to its closing fence or the end becomes one placeholder line, its diagram stashed; other
/// fences are skipped whole. shortcut: a fence inside a raw `<pre>` or a comment is read too,
/// where py-md-view skips it; upgrade if documents need it.
fn stash_mermaid(inner: &[String], stash: &mut Vec<String>) -> Vec<String> {
    let mut out = Vec::with_capacity(inner.len());
    let mut lines = inner.iter().skip(1);
    out.extend(inner.first().cloned());
    while let Some(line) = lines.next() {
        out.push(line.clone());
        let Some((ch, len)) = super::lines::opens_fence(line) else {
            continue;
        };
        let text = line.trim_start_matches(' ');
        let indent = line.len() - text.len();
        let info = text.trim_start_matches(ch).trim_start_matches(' ');
        if !super::code::MERMAID_INFO
            .as_ref()
            .is_some_and(|re| re.is_match(info))
        {
            for line in lines.by_ref() {
                out.push(line.clone());
                if closes_fence(line, ch, len) {
                    break;
                }
            }
            continue;
        }
        out.pop();
        let mut body = Vec::new();
        for line in lines.by_ref() {
            if closes_fence(line, ch, len) {
                break;
            }
            let dedented = line
                .get(..indent)
                .filter(|p| !p.is_empty() && p.chars().all(char::is_whitespace))
                .and_then(|_| line.get(indent..));
            body.push(dedented.unwrap_or(line));
        }
        stash.push(super::code::mermaid_block(&body.join("\n")));
        out.push(format!("{STASH_START}{}{STASH_END}", stash.len() - 1));
    }
    out
}

/// `html` with each stashed block's placeholder replaced by the block, wherever it is, as
/// Python's raw HTML postprocessor does.
fn unstash(html: &str, stash: &[String]) -> String {
    if stash.is_empty() {
        return html.to_string();
    }
    let mut out = String::with_capacity(html.len() + stash.iter().map(String::len).sum::<usize>());
    let mut parts = html.split(STASH_START);
    out.push_str(parts.next().unwrap_or(""));
    for part in parts {
        let block = part
            .split_once(STASH_END)
            .and_then(|(index, after)| Some((stash.get(index.parse::<usize>().ok()?)?, after)));
        match block {
            Some((block, after)) => {
                out.push_str(block);
                out.push_str(after);
            }
            None => {
                out.push(STASH_START);
                out.push_str(part);
            }
        }
    }
    out
}

/// Line ends in span content while pulldown-cmark reads it: Unicode spaces that end no line, so
/// it reads the content as one paragraph, as Python-Markdown's inline pass does: no line starts
/// a block, a blank line ends nothing, and each line keeps its indent. `LINE_BREAK` stands for
/// Python's `<br />`, two spaces and a line end.
const NEWLINE: char = '\u{2028}';
const LINE_BREAK: char = '\u{2029}';

/// Span content as inline events, its line ends put back; `None` when it holds one of the
/// characters that stand for them.
fn span_events(content: &str, refs: &RefDefs) -> Option<Vec<Event<'static>>> {
    if content.contains([NEWLINE, LINE_BREAK]) {
        return None;
    }
    // A line end before the first line keeps it from starting a block too; it is removed below.
    let mut joined = String::with_capacity(content.len() + 3);
    joined.push(NEWLINE);
    let mut lines = content.split('\n').peekable();
    while let Some(line) = lines.next() {
        match (lines.peek(), line.strip_suffix("  ")) {
            (None, _) => joined.push_str(line),
            (Some(_), Some(before)) => {
                joined.push_str(before);
                joined.push(LINE_BREAK);
            }
            (Some(_), None) => {
                joined.push_str(line);
                joined.push(NEWLINE);
            }
        }
    }
    let restore = |s: &str| s.replace(LINE_BREAK, "  \n").replace(NEWLINE, "\n");
    let mut events: Vec<Event<'static>> = Vec::new();
    for event in super::inline_events(&joined, refs)? {
        match event {
            Event::Text(text) => {
                for (n, part) in text.split(LINE_BREAK).enumerate() {
                    if n > 0 {
                        events.push(Event::HardBreak);
                    }
                    events.push(Event::Text(part.replace(NEWLINE, "\n").into()));
                }
            }
            // Python strips the whitespace around a code span's text.
            Event::Code(code) => events.push(Event::Code(restore(&code).trim().to_string().into())),
            Event::Html(html) => events.push(Event::Html(restore(&html).into())),
            Event::InlineHtml(html) => events.push(Event::InlineHtml(restore(&html).into())),
            Event::Start(Tag::Link {
                link_type,
                dest_url,
                title,
                id,
            }) => {
                // Python strips a link title and makes each whitespace character a space.
                let title: String = restore(&title)
                    .trim()
                    .chars()
                    .map(|c| if c.is_whitespace() { ' ' } else { c })
                    .collect();
                events.push(Event::Start(Tag::Link {
                    link_type,
                    dest_url: dest_url.into_static(),
                    title: title.into(),
                    id: id.into_static(),
                }));
            }
            other => events.push(other.into_static()),
        }
    }
    if let Some(Event::Text(first)) = events.first_mut() {
        *first = first.strip_prefix('\n').unwrap_or(first).to_string().into();
    }
    // Python's prettifier makes whitespace alone after a `<br />` (up to the next tag) its line
    // end, which the break already writes.
    let mut keep = vec![true; events.len()];
    for (n, event) in events.iter().enumerate() {
        if *event != Event::HardBreak {
            continue;
        }
        let texts = events
            .get(n + 1..)
            .unwrap_or(&[])
            .iter()
            .take_while(|e| matches!(e, Event::Text(_)))
            .count();
        let blank = events
            .get(n + 1..n + 1 + texts)
            .unwrap_or(&[])
            .iter()
            .all(|e| matches!(e, Event::Text(t) if t.trim().is_empty()));
        if blank {
            keep.get_mut(n + 1..n + 1 + texts)
                .unwrap_or(&mut [])
                .fill(false);
        }
    }
    let mut keep = keep.into_iter();
    events.retain(|_| keep.next().unwrap_or(true));
    Some(events)
}

/// The content of the element whose opening tag ends with `first`, read from `first` then
/// `lines` up to the matching end tag or the end of the text: its lines, the end tag and the
/// text after it (when closed), and how many candidates (`first` included) were read.
/// `may_close(n)` says a `-->` occurs after the `n`-th candidate's line.
fn element(
    first: &str,
    lines: &[&str],
    tag: &str,
    may_close: impl Fn(usize) -> bool,
) -> (Vec<String>, Option<(String, String)>, usize) {
    let mut inner: Vec<String> = Vec::new();
    let mut nesting = 1usize;
    let mut in_element_comment = false;
    let mut inner_fence: Option<(char, usize)> = None;
    let candidates = std::iter::once(first).chain(lines.iter().copied());
    let mut used = 0;
    for candidate in candidates {
        used += 1;
        // Fences are not read inside a comment that began in the block.
        if !in_element_comment {
            if let Some((ch, len)) = inner_fence {
                if closes_fence(candidate, ch, len) {
                    inner_fence = None;
                }
                inner.push(candidate.to_string());
                continue;
            }
            if let Some(open) = opens_fence(candidate) {
                inner_fence = Some(open);
                inner.push(candidate.to_string());
                continue;
            }
        }
        if let Some((before, rest)) = end_of(
            candidate,
            tag,
            &mut nesting,
            &mut in_element_comment,
            may_close(used - 1),
        ) {
            let end_tag = candidate
                .get(before.len()..candidate.len().saturating_sub(rest.len()))
                .unwrap_or("");
            inner.push(before.to_string());
            return (inner, Some((end_tag.to_string(), rest.to_string())), used);
        }
        inner.push(candidate.to_string());
    }
    (inner, None, used)
}

/// The attribute `name`'s range and value (quotes removed; `None` when it has none). Only an
/// attribute name counts, so the text of another attribute's value never does.
fn find_attr<'a>(attrs: &'a str, name: &str) -> Option<(Range<usize>, Option<&'a str>)> {
    let re = ATTR.as_ref()?;
    for caps in re.captures_iter(attrs) {
        if !caps[1].eq_ignore_ascii_case(name) {
            continue;
        }
        let value = caps
            .get(2)
            .map(|v| v.as_str().trim_matches(|c| c == '"' || c == '\''));
        return caps.get(0).map(|m| (m.range(), value));
    }
    None
}

/// Counts `<tag` and `</tag>` in `line` from `nesting`; at the end tag that closes the
/// element, the text before and after it. Other tags are skipped whole, so text inside their
/// quoted attributes is never read as a tag, and comments are skipped too (`in_comment` carries
/// one that runs past the line). A `<!--` in a code span is text, though end tags there still
/// count, as in py-md-view's md_in_html. `may_close` says a `-->` occurs on a later line.
fn end_of<'a>(
    line: &'a str,
    tag: &str,
    nesting: &mut usize,
    in_comment: &mut bool,
    may_close: bool,
) -> Option<(&'a str, &'a str)> {
    let lower = line.to_ascii_lowercase();
    let open = format!("<{tag}");
    let close = format!("</{tag}");
    let mut pos = 0;
    if *in_comment {
        let end = lower.find("-->")?;
        pos = end + 3;
        *in_comment = false;
    }
    // Code spans are found from `pos` on, so a backtick in a comment that just closed is not
    // a span start.
    let mut code = CodeSpans::new(line);
    code.restart(pos);
    // Once a `<!--` has no `-->` after it, no later one has: the search is not repeated.
    let mut unclosed = false;
    // `tag_end` for each start byte, built the first time a tag is skipped.
    let mut ends: Option<Vec<Option<usize>>> = None;
    while let Some(found) = lower.get(pos..).and_then(|rest| rest.find('<')) {
        let at = pos + found;
        let rest = lower.get(at..).unwrap_or("");
        if rest.starts_with("<!--") {
            if code.contains(at) {
                pos = at + 1;
                continue;
            }
            let closer = lower
                .get(at + 4..)
                .filter(|_| !unclosed)
                .and_then(|r| r.find("-->"));
            let Some(end) = closer else {
                unclosed = true;
                if may_close {
                    *in_comment = true;
                    return None;
                }
                // Never closed, so the `<!--` is text.
                pos = at + 1;
                continue;
            };
            pos = at + 4 + end + 3;
            code.restart(pos);
            continue;
        }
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
        let mut tag_end = || {
            ends.get_or_insert_with(|| tag_ends(line.as_bytes()))
                .get(at + 1)
                .copied()
                .flatten()
        };
        pos = match starts_tag.then(&mut tag_end).flatten() {
            Some(end) => end,
            None => at + 1,
        };
    }
    None
}

/// The code spans of a line, found left to right as later bytes are asked about: a backtick run
/// and the next run of the same length. Each run is read about once, so a line of many comments
/// stays linear. shortcut: a span that closes on a later line is not found; upgrade if documents
/// need it.
struct CodeSpans<'a> {
    bytes: &'a [u8],
    /// The backtick runs as (start, length), in order.
    runs: Vec<(usize, usize)>,
    /// Each run's next run of the same length.
    next_same: Vec<Option<usize>>,
    /// The next run to read.
    next: usize,
    /// The last span read.
    span: Option<Range<usize>>,
}

impl<'a> CodeSpans<'a> {
    fn new(line: &'a str) -> Self {
        let bytes = line.as_bytes();
        let mut runs: Vec<(usize, usize)> = Vec::new();
        let mut at = 0;
        while let Some(found) = bytes
            .get(at..)
            .and_then(|b| b.iter().position(|&c| c == b'`'))
        {
            let start = at + found;
            let len = bytes
                .get(start..)
                .map_or(0, |b| b.iter().take_while(|&&c| c == b'`').count());
            runs.push((start, len));
            at = start + len;
        }
        // Found from the end of the line.
        let mut next_same: Vec<Option<usize>> = vec![None; runs.len()];
        let mut last: HashMap<usize, usize> = HashMap::new();
        for (k, &(_, len)) in runs.iter().enumerate().rev() {
            if let Some(slot) = next_same.get_mut(k) {
                *slot = last.insert(len, k);
            }
        }
        CodeSpans {
            bytes,
            runs,
            next_same,
            next: 0,
            span: None,
        }
    }

    /// Forgets the spans before byte `from`, as finding them afresh from there would. Callers
    /// restart right after a `-->`, so no run or escaping backslash crosses `from`.
    fn restart(&mut self, from: usize) {
        self.next = self.runs.partition_point(|&(start, _)| start < from);
        self.span = None;
    }

    /// Whether byte `at` lies in a span; `at` only grows between restarts.
    fn contains(&mut self, at: usize) -> bool {
        loop {
            if let Some(span) = &self.span {
                if span.end > at {
                    return span.start <= at;
                }
            }
            let Some(&(start, _)) = self.runs.get(self.next) else {
                return false;
            };
            // An escaped backtick cannot open a span, though it can close one.
            if escaped(self.bytes, start) {
                self.next += 1;
                continue;
            }
            let closer = self
                .next_same
                .get(self.next)
                .copied()
                .flatten()
                .and_then(|j| self.runs.get(j).map(|&(s, n)| (j, s + n)));
            match closer {
                Some((j, end)) => {
                    self.span = Some(start..end);
                    self.next = j + 1;
                }
                None => self.next += 1,
            }
        }
    }
}

/// Whether the byte at `at` follows an odd number of backslashes (so it is escaped).
fn escaped(bytes: &[u8], at: usize) -> bool {
    bytes
        .get(..at)
        .is_some_and(|before| before.iter().rev().take_while(|&&c| c == b'\\').count() % 2 == 1)
}

/// The byte after the `>` that closes the tag starting at `at`, skipping `>` inside quotes.
fn tag_end(line: &str, at: usize) -> Option<usize> {
    let from = at + 1;
    let n = closing_gt(line.as_bytes().get(from..)?, &mut None)?;
    Some(from + n + 1)
}

/// The index of the first `>` in `bytes` outside quotes; `quote` is the quote open at the
/// start, and is left as it is at the end when there is no `>`.
fn closing_gt(bytes: &[u8], quote: &mut Option<u8>) -> Option<usize> {
    for (n, &b) in bytes.iter().enumerate() {
        match *quote {
            Some(q) if b == q => *quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => *quote = Some(b),
            None if b == b'>' => return Some(n),
            None => {}
        }
    }
    None
}

/// For each byte position of `bytes` (and its end), what `tag_end` gives for a tag starting
/// just before it: the byte after the first `>` outside quotes from there on. Built from the end
/// in one pass, so a line of many unterminated tags is not scanned once per tag.
fn tag_ends(bytes: &[u8]) -> Vec<Option<usize>> {
    let mut ends: Vec<Option<usize>> = vec![None; bytes.len() + 1];
    // The next `"` and `'` after the current position.
    let (mut double, mut single) = (None, None);
    for (p, &b) in bytes.iter().enumerate().rev() {
        let end = match b {
            b'>' => Some(p + 1),
            b'"' | b'\'' => {
                let close: Option<usize> = if b == b'"' { double } else { single };
                close.and_then(|c| ends.get(c + 1).copied().flatten())
            }
            _ => ends.get(p + 1).copied().flatten(),
        };
        if let Some(slot) = ends.get_mut(p) {
            *slot = end;
        }
        match b {
            b'"' => double = Some(p),
            b'\'' => single = Some(p),
            _ => {}
        }
    }
    ends
}

/// Lines an opening tag reads at most when it is split over several lines.
const MAX_TAG_LINES: usize = 64;

/// An opening tag at the start of `line` that ends on a later line of `rest`, before any
/// blank line: the lines joined, and how many lines of `rest` it took. Python's HTML parser
/// reads such a tag whole.
fn split_open_tag(line: &str, rest: &[&str]) -> Option<(String, usize)> {
    let at = line.find('<').filter(|&at| at <= 3)?;
    let bytes = line.as_bytes();
    if !bytes.get(..at)?.iter().all(|&b| b == b' ')
        || !bytes.get(at + 1).is_some_and(u8::is_ascii_alphabetic)
    {
        return None;
    }
    let mut quote = None;
    if closing_gt(bytes.get(at + 1..)?, &mut quote).is_some() {
        return None;
    }
    let mut joined = line.to_string();
    for (n, next) in rest.iter().take(MAX_TAG_LINES).enumerate() {
        if next.trim().is_empty() {
            return None;
        }
        joined.push('\n');
        joined.push_str(next);
        if closing_gt(next.as_bytes(), &mut quote).is_some() {
            return Some((joined, n + 1));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    /// The rewritten text without the markers `merge_lists` removes after parsing.
    fn apply(text: &str) -> String {
        [super::OPEN_LIST, super::OPEN_BLOCK, super::CLOSE]
            .iter()
            .fold(super::apply(text, &mut Vec::new()).into_owned(), |t, m| {
                t.replace(m, "")
            })
    }

    #[test]
    fn a_list_inside_a_block_mode_ul_adds_its_items_to_it_like_python() {
        // Expected values are py-md-view's render_markdown output.
        let render = super::super::render_markdown;
        assert_eq!(
            render("<ul markdown=\"1\">\n- a\n- b\n</ul>\n").trim_end(),
            "<ul>\n<li>a</li>\n<li>b</li>\n</ul>"
        );
        assert_eq!(
            render("<ol markdown=\"1\">\n- a\n</ol>\n").trim_end(),
            "<ol>\n<li>a</li>\n</ol>"
        );
        // Blank lines between the items do not put their text in a `<p>`.
        assert_eq!(
            render("<ul markdown=\"1\">\n- a\n- b\n\n- c\n</ul>\n").trim_end(),
            "<ul>\n<li>a</li>\n<li>b</li>\n<li>c</li>\n</ul>"
        );
        assert_eq!(
            render("<ul markdown=\"1\">\npara\n\n- a\n</ul>\n").trim_end(),
            "<ul>\n<p>para</p>\n<li>a</li>\n</ul>"
        );
        // A list inside another block-mode element is a list of its own.
        assert_eq!(
            render("<div markdown=\"1\">\n<ul markdown=\"1\">\n- a\n</ul>\n</div>\n").trim_end(),
            "<div>\n<ul>\n<li>a</li>\n</ul>\n</div>"
        );
        assert_eq!(
            render("<ul markdown=\"1\">\n<div markdown=\"1\">\n- a\n</div>\n</ul>\n").trim_end(),
            "<ul>\n<div>\n<ul>\n<li>a</li>\n</ul>\n</div>\n</ul>"
        );
    }

    #[test]
    fn an_indented_block_after_an_item_in_a_block_mode_list_is_code_like_python() {
        // Expected values are py-md-view's render_markdown output, whitespace between tags
        // squeezed.
        let code = |text: &str| {
            format!("<div class=\"codehilite\"><pre><span></span><code>{text}</code></pre></div>")
        };
        let cases = [
            (
                "<ul markdown=\"1\">\n- a\n\n    para\n</ul>\n",
                format!("<ul><li>a</li>{}</ul>", code("para\n")),
            ),
            (
                "<ul markdown=\"1\">\n- a\n\n    para\n- b\n</ul>\n",
                format!("<ul><li>a</li>{}<li>b</li></ul>", code("para\n")),
            ),
            (
                "<ul markdown=\"1\">\n- a\n\n    p1\n\n    p2\n</ul>\n",
                format!("<ul><li>a</li>{}</ul>", code("p1\n\np2\n")),
            ),
            (
                "<ul markdown=\"1\">\n- a\n\n    - nested\n</ul>\n",
                format!("<ul><li>a</li>{}</ul>", code("- nested\n")),
            ),
            (
                "<ol markdown=\"1\">\n1. a\n\n    para *x*\n</ol>\n",
                format!("<ol><li>a</li>{}</ol>", code("para *x*\n")),
            ),
            // Not after a list item, or in a fence, nothing changes.
            (
                "<ul markdown=\"1\">\n- a\n\n  para\n</ul>\n",
                "<ul><li>a</li><p>para</p></ul>".to_string(),
            ),
            (
                "<ul markdown=\"1\">\n```\n- a\n\n    x\n```\n</ul>\n",
                format!("<ul>{}</ul>", code("- a\n\n    x\n")),
            ),
        ];
        for (md, want) in cases {
            assert_eq!(squeezed(md), want, "{md}");
        }
    }

    #[test]
    fn a_valueless_markdown_attribute_means_block_markdown() {
        let out = apply("<div markdown>\n**x**\n</div>\n");
        assert!(out.starts_with("<div>\n\n"), "{out}");
        assert!(!out.contains("markdown"), "{out}");
        assert!(apply("<div markdown=\"0\">\n**x**\n</div>\n").contains("markdown=\"0\""));
    }

    #[test]
    fn a_markdown_zero_element_keeps_its_blank_lines_in_one_raw_block() {
        let out = apply("<div markdown=\"0\">\n**x**\n\n<b>y</b>\n</div>\n");
        assert_eq!(
            out,
            "<div markdown=\"0\">\n**x**\n<!---->\n<b>y</b>\n</div>\n\n"
        );
    }

    #[test]
    fn a_markdown_zero_child_of_a_block_element_stays_raw() {
        let text = "<div markdown=\"1\">\n<div markdown=\"0\">\n**raw**\n\n**also raw**\n</div>\n**md**\n</div>\n";
        let out = apply(text);
        assert!(
            out.contains("<div>\n**raw**\n<!---->\n**also raw**\n</div>\n\n**md**\n"),
            "{out}"
        );
        assert!(out.ends_with("\n</div>\n\n"), "{out}");
        // A block-mode element inside a raw one is not rewritten.
        let text = "<div markdown=\"0\">\n<div markdown=\"1\">\n**y**\n</div>\n</div>\n";
        assert_eq!(apply(text), format!("{text}\n"));
    }

    #[test]
    fn a_markdown_zero_child_of_a_plain_raw_block_does_not_end_it() {
        // As in py-md-view: the enclosing `<div>` is raw HTML, so `**y**` stays in it.
        let text = "<div>\n<div markdown=\"0\">\nx\n</div>\n**y**\n</div>\n";
        assert_eq!(apply(text), text);
    }

    #[test]
    fn a_markdown_attribute_inside_a_plain_raw_block_is_not_read_like_python() {
        // Expected values are py-md-view's render_markdown output.
        let render = super::super::render_markdown;
        let cases = [
            (
                "<ul>\n<li markdown=\"1\">*a*</li>\n</ul>\n",
                "<ul>\n<li markdown=\"1\">*a*</li>\n</ul>",
            ),
            (
                "<div>\n<div markdown=\"1\">\n*a*\n</div>\n</div>\n\n*b*\n",
                "<div>\n<div markdown=\"1\">\n*a*\n</div>\n</div>\n<p><em>b</em></p>",
            ),
            (
                "<pre>\n<p markdown=\"1\">*a*</p>\n</pre>\n",
                "<pre>\n<p markdown=\"1\">*a*</p>\n</pre>",
            ),
            // After the raw block's end tag, a `markdown` attribute is read again.
            (
                "<div>\n<p markdown=\"1\">*a*</p>\n</div>\n<p markdown=\"1\">*b*</p>\n",
                "<div>\n<p markdown=\"1\">*a*</p>\n</div>\n<p><em>b</em></p>",
            ),
            (
                "<div>x</div>\n<p markdown=\"1\">*a*</p>\n",
                "<div>x</div>\n<p><em>a</em></p>",
            ),
        ];
        for (md, want) in cases {
            assert_eq!(render(md).trim_end(), want, "{md}");
        }
    }

    #[test]
    fn markdown_straight_after_a_raw_block_end_tag_is_read_like_python() {
        // Expected values are py-md-view's render_markdown output (Python-Markdown 3.11),
        // whitespace between tags squeezed.
        let h = r##"<h1 id="h">h<a class="headerlink" href="#h" title="Permanent link"></a></h1>"##;
        let cases = [
            (
                "<li>x</li>\n- a\n",
                "<li>x</li><ul><li>a</li></ul>".to_string(),
            ),
            (
                "<div>x</div>\n- a\n",
                "<div>x</div><ul><li>a</li></ul>".into(),
            ),
            ("<p>x</p>\n- a\n", "<p>x</p><ul><li>a</li></ul>".into()),
            (
                "<ul><li>x</li></ul>\n- a\n",
                "<ul><li>x</li></ul><ul><li>a</li></ul>".into(),
            ),
            ("<div>x</div>\npara\n", "<div>x</div><p>para</p>".into()),
            ("<li>x</li>\npara\n", "<li>x</li><p>para</p>".into()),
            ("<div>x</div>\n# h\n", format!("<div>x</div>{h}")),
            ("<p>x</p>\n# h\n", format!("<p>x</p>{h}")),
            (
                "<div>\nx\n</div>\n- a\n",
                "<div>\nx\n</div><ul><li>a</li></ul>".into(),
            ),
            (
                "<div><div>x</div>\n</div>\n- a\n",
                "<div><div>x</div></div><ul><li>a</li></ul>".into(),
            ),
            (
                "para\n<div>x</div>\n- a\n",
                "<p>para</p><div>x</div><ul><li>a</li></ul>".into(),
            ),
            (
                "- a\n<div>x</div>\n- b\n",
                "<ul><li>a</li></ul><div>x</div><ul><li>b</li></ul>".into(),
            ),
            (
                "<div>x</div>\n- a\n<div>y</div>\n",
                "<div>x</div><ul><li>a</li></ul><div>y</div>".into(),
            ),
            (
                "<div>x</div>\n<!-- c -->\n- a\n",
                "<div>x</div><!-- c --><ul><li>a</li></ul>".into(),
            ),
            (
                "<div>x</div>\n> q\n",
                "<div>x</div><blockquote><p>q</p></blockquote>".into(),
            ),
            ("<div>x</div>\n---\n", "<div>x</div><hr />".into()),
            // Unchanged: a blank line already ends it, and an unclosed tag runs on.
            (
                "<div>x</div>\n\n- a\n",
                "<div>x</div><ul><li>a</li></ul>".into(),
            ),
            ("<div>x\n- a\n", "<div>x\n- a".into()),
        ];
        for (md, want) in cases {
            assert_eq!(squeezed(md), want, "{md}");
        }
    }

    #[test]
    fn text_after_a_raw_block_end_tag_on_its_line_starts_a_block_like_python() {
        // Expected values are py-md-view's render_markdown output (Python-Markdown 3.11),
        // whitespace between tags squeezed.
        let code = r#"<div class="codehilite"><pre><span></span><code> tail
</code></pre></div>"#;
        let cases = [
            ("<div>x</div> tail\n", "<div>x</div><p>tail</p>".to_string()),
            ("<div>x</div><p>y</p>\n", "<div>x</div><p>y</p>".into()),
            (
                "<div>x</div> tail\nnext\n",
                "<div>x</div><p>tail\nnext</p>".into(),
            ),
            (
                "<div>\nx\n</div> tail\n",
                "<div>\nx\n</div><p>tail</p>".into(),
            ),
            ("<div>x</div> *t*\n", "<div>x</div><p><em>t</em></p>".into()),
            ("<div>x</div>     tail\n", format!("<div>x</div>{code}")),
            (
                "<div>x</div><p>y</p>\n- a\n",
                "<div>x</div><p>y</p><ul><li>a</li></ul>".into(),
            ),
            (
                "<div>x</div> tail\n- a\n",
                "<div>x</div><p>tail\n- a</p>".into(),
            ),
            (
                "<div>x</div> - a\n",
                "<div>x</div><ul><li>a</li></ul>".into(),
            ),
            (
                "<div>x</div><div>\ny\n</div>\n- a\n",
                "<div>x</div><div>\ny\n</div><ul><li>a</li></ul>".into(),
            ),
            (
                "para\n<div>x</div> tail\n",
                "<p>para</p><div>x</div><p>tail</p>".into(),
            ),
            (
                "<div>x</div> <span>s</span>\n",
                "<div>x</div><p><span>s</span></p>".into(),
            ),
        ];
        for (md, want) in cases {
            assert_eq!(squeezed(md), want, "{md}");
        }
    }

    #[test]
    fn an_hr_tag_is_a_raw_block_that_ends_with_it_like_python() {
        // Expected values are py-md-view's render_markdown output (Python-Markdown 3.11),
        // whitespace between tags squeezed.
        let h = r##"<h1 id="h">h<a class="headerlink" href="#h" title="Permanent link"></a></h1>"##;
        let cases = [
            ("<hr>\n- a\n", "<hr><ul><li>a</li></ul>".to_string()),
            ("<hr>\npara\n", "<hr><p>para</p>".into()),
            ("<hr />\npara\n", "<hr /><p>para</p>".into()),
            ("<hr/>\n# h\n", format!("<hr/>{h}")),
            ("<hr>\n#h\n", format!("<hr>{h}")),
            ("<hr> tail\n", "<hr><p>tail</p>".into()),
            ("para\n<hr>\nmore\n", "<p>para</p><hr><p>more</p>".into()),
            (
                "<hr class=\"x\">\n*a*\n",
                "<hr class=\"x\"><p><em>a</em></p>".into(),
            ),
            ("<HR>\npara\n", "<HR><p>para</p>".into()),
            (
                "<hr title=\"a>b\">\npara\n",
                "<hr title=\"a>b\"><p>para</p>".into(),
            ),
            ("<hr><p>y</p>\npara\n", "<hr><p>y</p><p>para</p>".into()),
            ("<hr>", "<hr>".into()),
        ];
        for (md, want) in cases {
            assert_eq!(squeezed(md), want, "{md}");
        }
    }

    #[test]
    fn a_block_tag_commonmark_does_not_list_stays_raw_like_python() {
        // Expected values are py-md-view's render_markdown output (Python-Markdown 3.11),
        // whitespace between tags squeezed.
        let cases = [
            ("<video>x</video>\n", "<video>x</video>"),
            (
                "<video src=\"a.mp4\"></video>\n",
                "<video src=\"a.mp4\"></video>",
            ),
            (
                "<video>x</video>\n- a\n",
                "<video>x</video><ul><li>a</li></ul>",
            ),
            ("<canvas>x</canvas>\n", "<canvas>x</canvas>"),
            ("<math>x</math>\n", "<math>x</math>"),
            ("<hgroup>x</hgroup>\n", "<hgroup>x</hgroup>"),
            ("<noscript>*x*</noscript>\n", "<noscript>*x*</noscript>"),
            ("<object>x</object>\n", "<object>x</object>"),
            ("<progress>x</progress>\n", "<progress>x</progress>"),
            ("<output>x</output>\n", "<output>x</output>"),
            ("<map>x</map>\n", "<map>x</map>"),
            ("<group>x</group>\n", "<group>x</group>"),
            ("para\n<video>x</video>\n", "<p>para</p><video>x</video>"),
            ("<video>x</video> tail\n", "<video>x</video><p>tail</p>"),
            ("<video>x\n\ny</video>\n", "<video>x\n\ny</video>"),
            (
                "<video>x</video><video>y</video>\n",
                "<video>x</video><video>y</video>",
            ),
            // Already raw: an opening tag alone on its line.
            ("<video>\n*x*\n</video>\n", "<video>\n*x*\n</video>"),
        ];
        for (md, want) in cases {
            assert_eq!(squeezed(md), want, "{md}");
        }
    }

    #[test]
    fn a_raw_block_stays_raw_across_its_blank_lines_like_python() {
        // Expected values are py-md-view's render_markdown output (Python-Markdown 3.11).
        let render = super::super::render_markdown;
        let cases = [
            (
                "<details>\n<summary>S</summary>\n\n*x*\n\n</details>\n",
                "<details>\n<summary>S</summary>\n\n*x*\n\n</details>",
            ),
            (
                "<details>\n<summary>S</summary>\n\n- a\n- b\n\n</details>\npara\n",
                "<details>\n<summary>S</summary>\n\n- a\n- b\n\n</details>\n<p>para</p>",
            ),
            (
                "<details>\n<summary>S</summary>\n\n# h\n\n</details>\n",
                "<details>\n<summary>S</summary>\n\n# h\n\n</details>",
            ),
            (
                "<details>\n\n#h\n\n</details>\n",
                "<details>\n\n#h\n\n</details>",
            ),
            (
                "<details>\n<summary>S</summary>\n\n    code\n\n</details>\n",
                "<details>\n<summary>S</summary>\n\n    code\n\n</details>",
            ),
            ("<div>\na\n\n*b*\n</div>\n", "<div>\na\n\n*b*\n</div>"),
            (
                "<table>\n<tr><td>a</td></tr>\n\n<tr><td>b</td></tr>\n</table>\n",
                "<table>\n<tr><td>a</td></tr>\n\n<tr><td>b</td></tr>\n</table>",
            ),
            ("<p>a\n\nb</p>\n", "<p>a\n\nb</p>"),
            (
                "<div>\na\n\n<div>b</div>\n</div>\n- x\n",
                "<div>\na\n\n<div>b</div>\n</div>\n<ul>\n<li>x</li>\n</ul>",
            ),
        ];
        for (md, want) in cases {
            assert_eq!(render(md).trim_end(), want, "{md}");
        }
    }

    #[test]
    fn a_comment_opened_after_an_end_tag_past_the_carry_budget_hides_later_tags() {
        // Past `MAX_CARRY_BYTES` the text after the end tag stays on its line, and a comment
        // it opens still covers the next lines, as before the text was carried.
        let filler = "a".repeat(super::MAX_CARRY_BYTES + 1);
        let text = format!("<div>x</div> {filler} <!--\n<div markdown=\"1\">\n*y*\n</div>\n-->\n");
        assert!(apply(&text).contains("<div markdown=\"1\">"));
    }

    #[test]
    fn an_unclosed_markdown_zero_element_runs_to_the_end() {
        let out = apply("<div markdown=\"0\">\n**x**\n\nno close\n");
        assert_eq!(out, "<div markdown=\"0\">\n**x**\n<!---->\nno close\n");
    }

    #[test]
    fn a_markdown_zero_tag_in_a_fence_is_code() {
        let text = "```\n<div markdown=\"0\">\n\nx\n```\n";
        assert_eq!(apply(text), text);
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

    #[test]
    fn address_with_markdown_block_is_markdown() {
        let out = apply("<address markdown=\"block\">\n**x**\n</address>\n");
        assert!(out.starts_with("<address>\n\n"), "{out}");
    }

    #[test]
    fn address_with_markdown_one_stays_span_mode() {
        // py-md-view output: the `#` line is text, not a heading.
        assert_eq!(
            super::super::render_markdown("<address markdown=\"1\">\n# Contact\n</address>\n"),
            "<address>\n# Contact\n</address>\n"
        );
    }

    // Span mode: each expected value is py-md-view's `render_markdown` output.
    use super::super::render_markdown;

    #[test]
    fn markdown_span_on_p_reads_its_content_as_inline_markdown() {
        assert_eq!(
            render_markdown("<p markdown=\"span\">*a*</p>\n"),
            "<p><em>a</em></p>\n"
        );
        assert_eq!(
            render_markdown("<p class=\"x\" markdown=\"span\">*a* and **b**</p>\nafter\n"),
            "<p class=\"x\"><em>a</em> and <strong>b</strong></p>\n<p>after</p>\n"
        );
        assert_eq!(
            render_markdown("<p markdown=\"span\">[x][r]</p>\n\n[r]: http://e\n"),
            "<p><a href=\"http://e\">x</a></p>\n"
        );
    }

    #[test]
    fn markdown_one_on_a_span_tag_is_span_mode() {
        assert_eq!(
            render_markdown("<p markdown=\"1\">*a*</p>\n"),
            "<p><em>a</em></p>\n"
        );
        assert_eq!(
            render_markdown("<li markdown=\"1\">*a*</li>\n"),
            "<li><em>a</em></li>\n"
        );
        assert_eq!(
            render_markdown("<td markdown>*a*</td>\n"),
            "<td><em>a</em></td>\n"
        );
        assert_eq!(
            render_markdown("<div markdown=\"1\">\n<p markdown=\"1\">*a*</p>\n</div>\n"),
            "<div>\n<p><em>a</em></p>\n</div>\n"
        );
    }

    #[test]
    fn a_span_mode_heading_is_inline_markdown_with_an_id_like_python() {
        let link = |id: &str| {
            format!(r##"<a class="headerlink" href="#{id}" title="Permanent link"></a>"##)
        };
        let cases = [
            ("<h2 markdown=\"1\">*a* b</h2>\n", format!("<h2 id=\"a-b\"><em>a</em> b{}</h2>\n", link("a-b"))),
            ("<h2 markdown=\"span\">*a* b</h2>\n", format!("<h2 id=\"a-b\"><em>a</em> b{}</h2>\n", link("a-b"))),
            ("<h2 markdown=\"1\">\n*a* b\n</h2>\n", format!("<h2 id=\"a-b\">\n<em>a</em> b\n{}</h2>\n", link("a-b"))),
            ("<h2 markdown=\"1\"></h2>\n", format!("<h2 id=\"_1\">{}</h2>\n", link("_1"))),
            (
                "<h2 class=\"c\" markdown=\"1\">`x` [l](http://e) &amp; <b>y</b></h2>\n",
                format!("<h2 class=\"c\" id=\"x-l-y\"><code>x</code> <a href=\"http://e\">l</a> &amp; <b>y</b>{}</h2>\n", link("x-l-y")),
            ),
            (
                "<div markdown=\"1\">\n<h3 markdown=\"1\">*a*</h3>\n</div>\n",
                format!("<div>\n<h3 id=\"a\"><em>a</em>{}</h3>\n</div>\n", link("a")),
            ),
            // Ids are unique across Markdown and span-mode headings, in document order.
            (
                "# A\n\n<h2 markdown=\"1\">*a* b</h2>\n\n## a b\n",
                format!("<h1 id=\"a\">A{}</h1>\n<h2 id=\"a-b\"><em>a</em> b{}</h2>\n<h2 id=\"a-b_1\">a b{}</h2>\n", link("a"), link("a-b"), link("a-b_1")),
            ),
            // A written id is kept, and no generated id takes it.
            (
                "# x\n\n<h2 id=\"x\" markdown=\"1\">*a*</h2>\n",
                format!("<h1 id=\"x_1\">x{}</h1>\n<h2 id=\"x\"><em>a</em>{}</h2>\n", link("x_1"), link("x")),
            ),
            ("<h2 markdown=\"0\">*a*</h2>\n", "<h2 markdown=\"0\">*a*</h2>\n".to_string()),
        ];
        for (md, want) in cases {
            assert_eq!(render_markdown(md), want, "{md}");
        }
        // A written id cannot break out of the permalink's `href`.
        let out = render_markdown("<h2 id='a\"b' markdown=\"1\">*a*</h2>\n");
        assert!(out.contains("href=\"#a&quot;b\""), "{out}");
    }

    #[test]
    fn markdown_span_on_a_block_tag_keeps_its_lines() {
        assert_eq!(
            render_markdown("<div markdown=\"span\">*a*</div>\n"),
            "<div><em>a</em></div>\n"
        );
        assert_eq!(
            render_markdown("<div markdown=\"span\">\n*a*\nline two\n</div>\n"),
            "<div>\n<em>a</em>\nline two\n</div>\n"
        );
    }

    #[test]
    fn span_content_with_a_code_span_or_an_unclosed_tag_is_as_python() {
        assert_eq!(
            render_markdown("<p markdown=\"span\">`*a* <b>`</p>\n"),
            "<p><code>*a* &lt;b&gt;</code></p>\n"
        );
        assert_eq!(
            render_markdown("<p markdown=\"1\">*a* <b>x</p>\n\nnext *b*\n"),
            "<p><em>a</em> <b>x</p>\n<p>next <em>b</em></p>\n"
        );
        // The end tag in the code span ends the element, as in Python.
        assert_eq!(
            render_markdown("<dd markdown=\"1\">*a* `</dd>` b</dd>\n"),
            "<dd><em>a</em> `</dd>\n<p>` b</dd></p>\n"
        );
    }

    /// As the module's `assert_renders_like`: whitespace between tags is ignored.
    fn squeezed(md: &str) -> String {
        regex::Regex::new(r">\s+<")
            .map(|re| {
                re.replace_all(render_markdown(md).trim(), "><")
                    .into_owned()
            })
            .unwrap_or_default()
    }

    #[test]
    fn markdown_attributes_are_read_on_every_block_and_span_tag() {
        // py-md-view output for each.
        assert_eq!(
            render_markdown("<p markdown=\"0\">*a*\n\n*b*</p>\n\nafter *c*\n"),
            "<p markdown=\"0\">*a*\n<!---->\n*b*</p>\n<p>after <em>c</em></p>\n"
        );
        assert_eq!(
            squeezed("<p markdown=\"block\">\n# H\n\n*a*\n</p>\n\nafter\n"),
            "<p><h1 id=\"h\">H<a class=\"headerlink\" href=\"#h\" title=\"Permanent link\"></a></h1><p><em>a</em></p></p><p>after</p>"
        );
        assert_eq!(
            squeezed("<ul markdown=\"1\">\n<li>*a*</li>\n</ul>\n\nafter\n"),
            "<ul><li>*a*</li></ul><p>after</p>"
        );
        assert_eq!(
            squeezed(
                "<table markdown=\"1\">\n<tr markdown=\"1\">\n<td>*z*</td>\n</tr>\n</table>\n"
            ),
            "<table><tr><td>*z*</td></tr></table>"
        );
        assert_eq!(
            squeezed("<ol markdown=\"1\">\nx *y*\n</ol>\n"),
            "<ol><p>x <em>y</em></p></ol>"
        );
        assert_eq!(
            render_markdown("<table markdown=\"0\">\n<tr><td>*a*</td></tr>\n\n<tr><td>*b*</td></tr>\n</table>\n\nafter\n"),
            "<table markdown=\"0\">\n<tr><td>*a*</td></tr>\n<!---->\n<tr><td>*b*</td></tr>\n</table>\n<p>after</p>\n"
        );
    }

    #[test]
    fn an_opening_tag_split_over_several_lines_is_read() {
        // py-md-view output; Python writes the block tag's attributes on one line.
        assert_eq!(
            squeezed("<div\n  class=\"x\"\n  markdown=\"1\">\n**x**\n</div>\n\nafter\n"),
            "<div\n  class=\"x\"><p><strong>x</strong></p></div><p>after</p>"
        );
        assert_eq!(
            render_markdown("<div class=\"x\"\nmarkdown=\"0\">\n**x**\n\n**y**\n</div>\n\nafter *c*\n"),
            "<div class=\"x\"\nmarkdown=\"0\">\n**x**\n<!---->\n**y**\n</div>\n<p>after <em>c</em></p>\n"
        );
        assert_eq!(
            render_markdown("<p\nmarkdown=\"1\">*a*</p>\n\nafter\n"),
            "<p><em>a</em></p>\n<p>after</p>\n"
        );
        // A blank line before the `>` ends the attempt: the tag is not read.
        let text = "<div\n\nmarkdown=\"1\">\n**x**\n</div>\n";
        assert_eq!(apply(text), text);
    }

    #[test]
    fn span_content_keeps_its_blank_lines_like_python() {
        // py-md-view output for each: emphasis runs across a blank line.
        let cases = [
            ("<p markdown=\"1\">*a*\n\nb</p>\n", "<p><em>a</em>\n\nb</p>\n"),
            ("<p markdown=\"1\">*a\n\nb*</p>\n", "<p><em>a\n\nb</em></p>\n"),
            ("<p markdown=\"1\">\na\n\nb\n</p>\n", "<p>\na\n\nb\n</p>\n"),
            ("<p markdown=\"1\">x\n\n\nb</p>\n\nafter\n", "<p>x\n\n\nb</p>\n<p>after</p>\n"),
            (
                "<h2 markdown=\"1\">a\n\nb *c*</h2>\n",
                "<h2 id=\"a-b-c\">a\n\nb <em>c</em><a class=\"headerlink\" href=\"#a-b-c\" title=\"Permanent link\"></a></h2>\n",
            ),
            ("<p markdown=\"1\">a <!-- c\n\nd --> e</p>\n", "<p>a <!-- c\n\nd --> e</p>\n"),
            // An element indented into a list item stays in it.
            (
                "<ul>\n<li>x\n\n    <p markdown=\"1\">a\n\n    b</p>\n</li>\n</ul>\n",
                "<ul>\n<li>x\n\n    <p markdown=\"1\">a\n\n    b</p>\n</li>\n</ul>\n",
            ),
        ];
        for (md, want) in cases {
            assert_eq!(render_markdown(md), want, "{md}");
        }
    }

    #[test]
    fn span_content_code_spans_and_line_breaks_are_python_s() {
        // py-md-view output for each: a code span may hold a block marker or a blank line,
        // keeps its line ends and is stripped; two spaces before a line end are `<br />`.
        let cases = [
            (
                "<p markdown=\"1\">`a\n- b`</p>\n",
                "<p><code>a\n- b</code></p>\n",
            ),
            (
                "<p markdown=\"1\">a `x\n\n- b` c</p>\n",
                "<p>a <code>x\n\n- b</code> c</p>\n",
            ),
            (
                "<p markdown=\"1\">`` a `\nb ``</p>\n",
                "<p><code>a `\nb</code></p>\n",
            ),
            ("<p markdown=\"1\">a  \nb</p>\n", "<p>a<br />\nb</p>\n"),
            (
                "<p markdown=\"1\">a   \nb `c  \nd`</p>\n",
                "<p>a <br />\nb <code>c  \nd</code></p>\n",
            ),
            (
                "<p markdown=\"1\">[a](/u \"t\nu\")</p>\n",
                "<p><a href=\"/u\" title=\"t u\">a</a></p>\n",
            ),
        ];
        for (md, want) in cases {
            assert_eq!(render_markdown(md), want, "{md}");
        }
    }

    #[test]
    fn span_content_tags_tables_and_definitions_are_python_s() {
        // py-md-view output for each: a tag split over lines keeps its lines, and tables,
        // footnote and link definitions are text, as only inline patterns run.
        let cases = [
            (
                "<p markdown=\"1\"><span title=\"a\n- b\">q</span></p>\n",
                "<p><span title=\"a\n- b\">q</span></p>\n",
            ),
            (
                "<p markdown=\"1\">a\n| a | b |\n|---|---|\n| 1 | 2 |\nb</p>\n",
                "<p>a\n| a | b |\n|---|---|\n| 1 | 2 |\nb</p>\n",
            ),
            (
                "<p markdown=\"1\">a\n[^1]: note\n[x]: /u\nb</p>\n",
                "<p>a\n[^1]: note\n[x]: /u\nb</p>\n",
            ),
        ];
        for (md, want) in cases {
            assert_eq!(render_markdown(md), want, "{md}");
        }
    }

    #[test]
    fn a_fence_in_span_content_is_a_code_block_like_python() {
        // py-md-view output for each: fenced_code and the mermaid preprocessor run before
        // md_in_html; emphasis runs across the block, which sits between blank lines.
        let code = |text: &str| {
            format!("<div class=\"codehilite\"><pre><span></span><code>{text}</code></pre></div>")
        };
        let cases = [
            (
                "<p markdown=\"1\">a\n```\nx *y*\n```\nb</p>\n".to_string(),
                format!("<p>a\n\n{}\n\n\nb</p>\n", code("x *y*\n")),
            ),
            (
                "<p markdown=\"1\">*a\n```\nx\n```\nb*</p>\n".to_string(),
                format!("<p><em>a\n\n{}\n\n\nb</em></p>\n", code("x\n")),
            ),
            (
                "<p markdown=\"1\">a\n~~~~\nx\n~~~\n~~~~  \nb</p>\n".to_string(),
                format!("<p>a\n\n{}\n\n\nb</p>\n", code("x\n~~~\n")),
            ),
            // Not fences to Python: indented, a longer closing fence, words after the language.
            (
                "<p markdown=\"1\">a\n  ```\nx\n  ```\nb</p>\n".to_string(),
                "<p>a\n  <code>x</code>\nb</p>\n".to_string(),
            ),
            (
                "<p markdown=\"1\">a\n```\nx\n````\nb</p>\n".to_string(),
                "<p>a\n```\nx\n````\nb</p>\n".to_string(),
            ),
            (
                "<p markdown=\"1\">a\n``` python foo\nx\n```\nb</p>\n".to_string(),
                "<p>a\n<code>python foo\nx</code>\nb</p>\n".to_string(),
            ),
            (
                "<p markdown=\"1\">a\n```mermaid\ngraph TD; A-->B\n```\nb</p>\n".to_string(),
                "<p>a\n<div class=\"mermaid-figure\"><pre class=\"mermaid\" data-src=\"graph TD; A--&gt;B\">graph TD; A--&gt;B</pre></div>\nb</p>\n".to_string(),
            ),
        ];
        for (md, want) in cases {
            assert_eq!(render_markdown(&md), want, "{md}");
        }
    }

    #[test]
    fn an_unclosed_span_element_runs_to_the_end_like_python() {
        // py-md-view output for each: the element takes the rest of the document and the two
        // line ends Python-Markdown adds to it, and is closed there.
        let cases = [
            ("<p markdown=\"1\">a *b*\nc", "<p>a <em>b</em>\nc\n\n</p>\n"),
            ("<p markdown=\"1\">a *b*\nc\n", "<p>a <em>b</em>\nc\n\n\n</p>\n"),
            ("<p markdown=\"1\">a *b*\nc\n\nd *e*\n", "<p>a <em>b</em>\nc\n\nd <em>e</em>\n\n\n</p>\n"),
            ("<li markdown=\"1\">x *y*", "<li>x <em>y</em>\n\n</li>\n"),
            ("<p markdown=\"span\">a\n\n# h\n", "<p>a\n\n# h\n\n\n</p>\n"),
            (
                "<h2 markdown=\"1\">x *y*\n",
                "<h2 id=\"x-y\">x <em>y</em>\n\n\n<a class=\"headerlink\" href=\"#x-y\" title=\"Permanent link\"></a></h2>\n",
            ),
            // Inside a block-mode element it runs to that element's end tag.
            (
                "<div markdown=\"1\">\n<p markdown=\"1\">a *b*\n</div>\n\nafter\n",
                "<div>\n<p>a <em>b</em>\n</p>\n</div>\n<p>after</p>\n",
            ),
        ];
        for (md, want) in cases {
            assert_eq!(render_markdown(md), want, "{md}");
        }
    }

    #[test]
    fn a_block_tag_in_span_content_is_read_like_python() {
        // py-md-view output for each. A span-mode `p` ends at a block-level tag starting a
        // later line, and what follows is read as the document again.
        let cases = [
            (
                "<p markdown=\"1\">a\n<div>x *y*</div>\nb *c*</p>\n\nnext\n",
                "<p>a\n</p>\n<div>x *y*</div>\n<p>b <em>c</em></p></p>\n<p>next</p>\n",
            ),
            (
                "<p markdown=\"1\">a\n<div>x\n\ny</div>\nb</p>\n",
                "<p>a\n</p>\n<div>x\n\ny</div>\n<p>b</p></p>\n",
            ),
            ("<p markdown=\"1\">a\n<div>x</div></p>\n", "<p>a\n</p>\n<div>x</div>\n</p>\n"),
            // Other span tags keep it as a raw child between line ends, the text around it
            // read apart; whitespace alone before it is one line end.
            ("<li markdown=\"1\">a\n<div>x</div>\nb</li>\n", "<li>a\n\n<div>x</div>\n\nb</li>\n"),
            ("<li markdown=\"1\"><div>x</div>\nb</li>\n", "<li>\n<div>x</div>\n\nb</li>\n"),
            ("<li markdown=\"1\">a\n<div>x</div></li>\n", "<li>a\n\n<div>x</div>\n</li>\n"),
            ("<li markdown=\"1\">a\n<div>x\n</li>\n", "<li>a\n\n<div>x\n</div>\n</li>\n"),
            (
                "<dd markdown=\"1\">*a*\n<div>x</div>\n<div>y</div>\n\nb\n</dd>\n",
                "<dd><em>a</em>\n\n<div>x</div>\n\n<div>y</div>\n\n\nb</dd>\n",
            ),
            (
                "<td markdown=\"1\">a\n  <div>x\n\ny</div>\nb *c*</td>\n",
                "<td>a\n<br />\n<div>x\n\ny</div>\n\nb <em>c</em></td>\n",
            ),
            ("<li markdown=\"1\">a\n<hr>\nb</li>\n", "<li>a\n\n<hr>\n\n\nb</li>\n"),
            // A tag in a fence is code.
            (
                "<p markdown=\"1\">a\n```\n<div>x</div>\n```\nb</p>\n",
                "<p>a\n\n<div class=\"codehilite\"><pre><span></span><code>&lt;div&gt;x&lt;/div&gt;\n</code></pre></div>\n\n\nb</p>\n",
            ),
            // Whitespace alone after a `<br />` is its line end.
            ("<p markdown=\"1\">a  \n  *b*\nc  \n  d</p>\n", "<p>a<br />\n<em>b</em>\nc<br />\n  d</p>\n"),
        ];
        for (md, want) in cases {
            assert_eq!(render_markdown(md), want, "{md}");
        }
    }

    #[test]
    fn many_span_paragraphs_closed_by_block_tags_render_in_linear_time() {
        let text = "<p markdown=\"1\">a\n<div>x</div>\n".repeat(5_000);
        let start = std::time::Instant::now();
        let out = render_markdown(&text);
        assert!(
            out.starts_with("<p>a\n</p>\n<div>x</div>\n"),
            "{}",
            out.get(..60).unwrap_or("")
        );
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
    }

    #[test]
    fn many_unclosed_fences_in_span_content_render_in_linear_time() {
        // Each "```x" opens a Python fence no line closes; CommonMark's "````" closes it, so
        // the element still ends at its end tag.
        let text = format!(
            "<p markdown=\"1\">a\n{}b</p>\n",
            "```x\n````\n".repeat(20_000)
        );
        let start = std::time::Instant::now();
        let out = render_markdown(&text);
        assert!(out.starts_with("<p>a\n"), "{}", out.get(..40).unwrap_or(""));
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
    }

    #[test]
    fn span_content_keeps_the_indent_of_its_lines_like_python() {
        // py-md-view output for each.
        assert_eq!(
            render_markdown("<p markdown=\"1\">a\n    b\n  c *d*</p>\n"),
            "<p>a\n    b\n  c <em>d</em></p>\n"
        );
        assert_eq!(
            render_markdown("<td markdown=\"1\">a\n    b\n</td>\n"),
            "<td>a\n    b\n</td>\n"
        );
    }

    #[test]
    fn span_content_lines_that_would_start_a_block_stay_text_like_python() {
        // py-md-view output for each: span content gets inline patterns only.
        let cases = [
            ("<p markdown=\"1\"># not *a* heading</p>\n", "<p># not <em>a</em> heading</p>\n"),
            (
                "<p markdown=\"1\">\na *b*\n# c\n- d\n> e\n1. f\n2) g\n: h\n===\n---\n+ i\n* j\n</p>\n",
                "<p>\na <em>b</em>\n# c\n- d\n&gt; e\n1. f\n2) g\n: h\n===\n---\n+ i\n* j\n</p>\n",
            ),
            ("<td markdown=\"1\">1. one *x*</td>\n", "<td>1. one <em>x</em></td>\n"),
            ("<li markdown=\"1\">- x *y*</li>\n", "<li>- x <em>y</em></li>\n"),
            ("<p markdown=\"1\">***\n___\n</p>\n", "<p>***\n___\n</p>\n"),
            ("<p markdown=\"span\">*a\n- b*</p>\n", "<p><em>a\n- b</em></p>\n"),
            ("<p markdown=\"1\">a\n#b\n-c\n</p>\n", "<p>a\n#b\n-c\n</p>\n"),
            (
                "<h2 markdown=\"1\"># x *y*</h2>\n",
                "<h2 id=\"x-y\"># x <em>y</em><a class=\"headerlink\" href=\"#x-y\" title=\"Permanent link\"></a></h2>\n",
            ),
        ];
        for (md, want) in cases {
            assert_eq!(render_markdown(md), want, "{md}");
        }
    }

    #[test]
    fn a_code_span_with_a_comment_opener_is_not_a_comment() {
        let out = apply("<div markdown=\"1\">\n`<!--`\n</div>\n# Outside\n");
        assert!(out.contains("`<!--`"), "{out}");
        assert!(out.contains("</div>\n\n# Outside"), "{out}");
    }

    #[test]
    fn an_end_tag_in_a_code_span_still_ends_the_block() {
        // As in py-md-view: the end tag counts, so the heading after it is outside.
        let out = apply("<div markdown=\"1\">\n`</div>`\n\n# Outside\n");
        assert!(out.contains("</div>\n\n"), "{out}");
    }

    #[test]
    fn an_end_tag_inside_a_comment_does_not_end_the_block() {
        let text = "<div markdown=\"1\">\n<!-- </div> -->\n**x**\n</div>\n";
        let out = apply(text);
        assert!(out.contains("<!-- </div> -->\n**x**"), "{out}");
        assert!(out.ends_with("\n</div>\n\n"), "{out}");
        let text = "<div markdown=\"1\">\n<!--\n</div>\n-->\n**x**\n</div>\n";
        let out = apply(text);
        assert!(out.contains("<!--\n</div>\n-->\n**x**"), "{out}");
        assert!(out.ends_with("\n</div>\n\n"), "{out}");
    }

    #[test]
    fn a_comment_closed_on_its_line_does_not_make_a_later_opener_close() {
        // The second `<!--` has no closer, so the `</div>` after it still ends the block.
        let out = apply("<div markdown=\"1\">\n<!-- done --> <!-- unfinished\n</div>\n# Outside\n");
        assert!(out.contains("</div>\n\n# Outside"), "{out}");
    }

    #[test]
    fn a_comment_opener_in_a_top_level_code_span_is_text() {
        let out = apply("`<!--`\n\n<div markdown=\"1\">\n**x**\n</div>\n\n-->\n");
        assert!(out.contains("<div>\n\n"), "{out}");
    }

    #[test]
    fn a_backtick_in_a_closed_comment_does_not_hide_a_later_comment_opener() {
        let text = "<div markdown=\"1\">\n<!-- first\n` --> <!-- `\n</div>\n-->\n**inside**\n</div>\n# Outside\n";
        let out = apply(text);
        assert!(out.contains("</div>\n\n# Outside"), "{out}");
    }

    #[test]
    fn a_comment_opened_after_the_closer_on_its_line_is_read_again() {
        // The `<!--` after the closer opens a comment with no closer on its line, so the
        // `<div>` inside it is not a block.
        let text = "<!--\n` --> <!-- `\n<div markdown=\"1\">\nx\n</div>\n-->\n";
        assert_eq!(apply(text), text);
    }

    #[test]
    fn a_comment_opened_after_the_end_tag_is_not_a_block() {
        let text =
            "<div markdown=\"1\">\nx\n</div><!--\n<div markdown=\"1\">\n**y**\n</div>\n-->\n";
        let out = apply(text);
        assert!(out.starts_with("<div>\n\n"), "{out}");
        assert!(
            out.contains("<div markdown=\"1\">\n**y**\n</div>\n-->"),
            "{out}"
        );
    }

    #[test]
    fn an_escaped_backtick_does_not_open_a_code_span_over_a_comment() {
        let out =
            apply("<div markdown=\"1\">\n\\` <!-- ` </div> -->\n**inside**\n</div>\n# Outside\n");
        assert!(out.contains("</div>\n\n# Outside"), "{out}");
    }

    #[test]
    fn a_tag_like_code_span_does_not_stop_the_comment_scan() {
        let text = "`<a` <!--\n<div markdown=\"1\">\n-->\n# Outside\n";
        assert_eq!(apply(text), text);
    }

    #[test]
    fn long_lines_of_tags_or_comments_render_in_linear_time() {
        // Each expected value is what main gave before the scans were made linear (checked
        // there at 3 and 20 000 repeats); each took over a second there at 20 000.
        let n = 50_000;
        let cases = [
            (
                format!("<div markdown=\"1\">\n{}\n</div>\n", "<a ".repeat(n)),
                format!("<div>\n<p>{}</p>\n</div>\n", "&lt;a ".repeat(n).trim_end()),
            ),
            (
                format!("<div markdown=\"1\">\n{}\n</div>\n", "<a \"".repeat(n)),
                format!("<div>\n<p>{}</p>\n</div>\n", "&lt;a \"".repeat(n)),
            ),
            (
                format!("<div markdown=\"1\">\n{}\n</div>\n", "<!---->`".repeat(n)),
                format!("<div>\n{}\n</div>\n", "<!---->`".repeat(n)),
            ),
            (
                format!(
                    "{}\n\n<div markdown=\"1\">\nx\n</div>\n-->\n",
                    "<!---->`".repeat(n)
                ),
                format!(
                    "{}\n<div>\n<p>x</p>\n</div>\n<p>--&gt;</p>\n",
                    "<!---->`".repeat(n)
                ),
            ),
            (
                format!("<div markdown=\"1\">\n{}\n</div>\n", "<!--".repeat(n)),
                format!("<div>\n{}\n\n\n</div>\n\n", "<!--".repeat(n)),
            ),
            // Past `MAX_CARRY_BYTES`, the raw blocks after the first stay in it.
            (
                format!("{}\n", "<div><b>x</b></div>".repeat(n)),
                format!("{}\n", "<div><b>x</b></div>".repeat(n)),
            ),
        ];
        for (text, want) in cases {
            let start = std::time::Instant::now();
            let body = render_markdown(&text);
            let took = start.elapsed();
            assert!(body == want, "{:?}", body.get(..200));
            assert!(took < std::time::Duration::from_secs(2), "{took:?}");
        }
    }

    #[test]
    fn an_unclosed_comment_opener_is_text() {
        let out = apply("<div markdown=\"1\">\nx <!-- unfinished\n</div>\n# Outside\n");
        assert!(out.contains("</div>\n\n# Outside"), "{out}");
    }

    #[test]
    fn a_fence_inside_a_block_comment_is_not_a_fence() {
        let out = apply("<div markdown=\"1\">\n<!--\n```\n-->\n**x**\n</div>\n# Outside\n");
        assert!(out.contains("\n</div>\n\n# Outside"), "{out}");
    }

    #[test]
    fn comment_text_is_not_a_fence_or_a_tag_at_the_top_level() {
        // A fence inside a top-level comment does not open a fence, so the div after it is read.
        let out = apply("<!--\n```\n-->\n```text\n```\n\n<div markdown=\"1\">\n**x**\n</div>\n");
        assert!(out.contains("\n</div>\n\n"), "{out}");
        // Two comment openers on one line: the second one opens a comment that runs on.
        let text = "<!-- a --> <!--\n<div markdown=\"1\">\n-->\n# Visible\n";
        assert_eq!(apply(text), text);
        // A `<!--` inside a quoted attribute is not a comment.
        let out =
            apply("<span title=\"<!--\">x</span>\n\n<div markdown=\"1\">\n**x**\n</div>\n\n-->\n");
        assert!(out.contains("<div>\n\n"), "{out}");
        assert!(out.contains("\n</div>\n\n"), "{out}");
    }
}
