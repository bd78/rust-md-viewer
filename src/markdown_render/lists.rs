//! Python-Markdown's list indentation, rewritten into a form pulldown-cmark reads the same
//! way: a list item's nested blocks need 4 spaces (a tab), so a marker indented 1 to 3
//! spaces is a sibling item, and a block indented less than 4 spaces after a blank line
//! ends the list. Nested blocks are re-indented to the item's content column. After parsing,
//! each item is made loose or tight on its own (`python_looseness`).

use super::{closes_fence, content_column, dedent, opens_fence, LIST_ITEM, MAX_ADMONITION_DEPTH};
use pulldown_cmark::{Event, Tag, TagEnd};
use std::borrow::Cow;
use std::ops::Range;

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

pub(super) fn python_indents(text: &str) -> Cow<'_, str> {
    let Some(re) = LIST_ITEM.as_ref() else {
        return Cow::Borrowed(text);
    };
    if !text.lines().any(|l| re.is_match(l)) {
        return Cow::Borrowed(text);
    }
    let lines: Vec<&str> = text.lines().collect();
    let mut out = String::with_capacity(text.len() + 16);
    rewrite(&lines, 0, &mut out);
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

fn rewrite(lines: &[&str], depth: usize, out: &mut String) {
    let push = |out: &mut String, line: &str| {
        out.push_str(line);
        out.push('\n');
    };
    let mut fence: Option<(char, usize)> = None;
    // The content column of the current list's last item, while in a list.
    let mut item: Option<usize> = None;
    let mut after_blank = true;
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
        if line.trim().is_empty() {
            push(out, line);
            after_blank = true;
            continue;
        }
        if let Some(open) = opens_fence(line) {
            fence = Some(open);
            push(out, line);
            after_blank = false;
            continue;
        }
        let indented = dedent(line).is_some();
        if let Some(column) = item.filter(|_| indented && depth < MAX_ADMONITION_DEPTH) {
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
            rewrite(&inner, depth + 1, &mut nested);
            for l in nested.lines() {
                if !l.is_empty() {
                    out.extend(std::iter::repeat_n(' ', column));
                }
                push(out, l);
            }
            i = end;
            after_blank = false;
            continue;
        }
        let line = if indented {
            line
        } else if LIST_ITEM.as_ref().is_some_and(|re| re.is_match(line)) {
            // In a list, a marker indented less than 4 spaces is the next item.
            let line = if item.is_some() {
                line.trim_start_matches(' ')
            } else {
                line
            };
            item = LIST_ITEM
                .as_ref()
                .and_then(|re| re.find(line))
                .map(|m| content_column(m.as_str()));
            line
        } else if after_blank && item.is_some() {
            // A paragraph after a blank line, indented less than 4 spaces, ends the list.
            item = None;
            line.trim_start_matches(' ')
        } else {
            if after_blank || is_atx_heading(line) {
                item = None;
            }
            line
        };
        push(out, line);
        after_blank = false;
    }
}
