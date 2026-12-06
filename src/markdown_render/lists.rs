//! Python-Markdown's list indentation, rewritten into a form pulldown-cmark reads the same
//! way: a list item's nested blocks need 4 spaces (a tab), so a marker indented 1 to 3
//! spaces is a sibling item, and a block indented less than 4 spaces after a blank line
//! ends the list. Nested blocks are re-indented to the item's content column.

use super::{closes_fence, content_column, dedent, opens_fence, LIST_ITEM, MAX_ADMONITION_DEPTH};
use std::borrow::Cow;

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
